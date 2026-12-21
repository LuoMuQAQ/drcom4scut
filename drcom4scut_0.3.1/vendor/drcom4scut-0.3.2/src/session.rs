//! Session ownership. The GUI can request cancellation and observe completion
//! without joining any worker on its message thread.
use pnet_base::MacAddr;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::device::AdapterChoice;
use crate::util::{ChannelData, State};
use crate::{device, eap, eap_relay::EapRelay, logger, settings::Settings, socket, udp};

pub struct SessionConfig {
    pub username: String,
    pub password: String,
    pub mac: Option<String>,
    pub adapter_id: Option<String>,
    pub config_file: PathBuf,
    pub data_root: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStatus {
    Starting,
    Authenticating,
    Authenticated,
    Healthy,
    Recovering,
    ScheduledWait,
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOutcome {
    Stopped,
    StartupFailed,
    ConfigurationError(&'static str),
    Rejected(Rejection),
    ThreadFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    AccountMissing,
    InvalidCredentials,
    AccountSuspended,
    AccountExpired,
    RadiusForbidden,
    TimeExhausted,
    AddressRestricted,
}

impl Rejection {
    pub fn message(self) -> &'static str {
        match self {
            Self::AccountMissing => "账号不存在",
            Self::InvalidCredentials => "学号或密码错误",
            Self::AccountSuspended => "账号已停用",
            Self::AccountExpired => "账号可能已到期",
            Self::RadiusForbidden => "账号不允许进行 RADIUS 认证",
            Self::TimeExhausted => "账号可用上网时长已用尽",
            Self::AddressRestricted => "当前 IP 或 MAC 地址不允许认证",
        }
    }
}

/// Coalesced state retains the times needed by health monitoring, even when
/// the UI is busy. No data from the protocol or credentials crosses this API.
#[derive(Clone, Debug)]
pub struct SessionSnapshot {
    pub id: u64,
    pub sequence: u64,
    pub status: SessionStatus,
    pub last_activity: Option<Instant>,
    pub last_health: Option<Instant>,
    pub healthy_since: Option<Instant>,
    pub recovery_since: Instant,
    pub authenticated: bool,
    pub outcome: Option<SessionOutcome>,
}

impl SessionSnapshot {
    /// Apply a protocol observation at its monotonic source time. Kept pure
    /// so long-running health regressions can share this reducer with workers.
    pub fn record(&mut self, status: SessionStatus, now: Instant) {
        // The final UDP response may race EAP's sleep notification. Only
        // the EAP owner starting a new login ends the scheduled wait.
        if self.status == SessionStatus::ScheduledWait
            && !matches!(
                status,
                SessionStatus::Authenticating | SessionStatus::Stopping
            )
        {
            return;
        }
        if status == SessionStatus::Healthy && !self.authenticated {
            return;
        }
        self.last_activity = Some(now);
        match status {
            SessionStatus::Authenticated => {
                self.authenticated = true;
            }
            SessionStatus::Healthy => {
                if self
                    .last_health
                    .is_none_or(|last| now.duration_since(last) > Duration::from_secs(180))
                {
                    self.healthy_since = None;
                }
                self.last_health = Some(now);
                self.healthy_since.get_or_insert(now);
                self.recovery_since = now;
                self.status = status;
            }
            SessionStatus::Recovering => {
                self.healthy_since = None;
                self.status = status;
            }
            SessionStatus::ScheduledWait => {
                self.clear_authentication();
                self.status = status;
            }
            SessionStatus::Authenticating => {
                self.clear_authentication();
                if self.status == SessionStatus::ScheduledWait {
                    self.recovery_since = now;
                    self.status = SessionStatus::Recovering;
                } else if self.status != SessionStatus::Recovering {
                    self.status = status;
                }
            }
            SessionStatus::Stopping => {
                self.clear_authentication();
                self.status = status;
            }
            _ => {
                self.status = status;
            }
        }
    }

    fn clear_authentication(&mut self) {
        self.authenticated = false;
        self.healthy_since = None;
        self.last_health = None;
    }
}

struct Shared {
    snapshot: Mutex<SessionSnapshot>,
    changed: Condvar,
    cancelled: AtomicBool,
    failed: AtomicBool,
    auth_generation: AtomicU64,
    #[cfg(feature = "offline-tests")]
    spawn_budget: std::sync::atomic::AtomicUsize,
    scheduled_until: Mutex<Option<chrono::NaiveDateTime>>,
    notify: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub(crate) struct Context(Arc<Shared>, Arc<AtomicBool>);

thread_local! { static PROTOCOL_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if PROTOCOL_THREAD.with(|flag| flag.get()) {
                eprintln!("Authentication worker panicked; stopping session.");
            } else {
                previous(info);
            }
        }));
    });
}

impl Context {
    fn new(id: u64, notify: impl Fn() + Send + Sync + 'static) -> Self {
        Self(
            Arc::new(Shared {
                snapshot: Mutex::new(SessionSnapshot {
                    id,
                    sequence: 0,
                    status: SessionStatus::Starting,
                    last_activity: None,
                    last_health: None,
                    healthy_since: None,
                    recovery_since: Instant::now(),
                    authenticated: false,
                    outcome: None,
                }),
                changed: Condvar::new(),
                cancelled: AtomicBool::new(false),
                failed: AtomicBool::new(false),
                auth_generation: AtomicU64::new(0),
                #[cfg(feature = "offline-tests")]
                spawn_budget: std::sync::atomic::AtomicUsize::new(usize::MAX),
                scheduled_until: Mutex::new(None),
                notify: Box::new(notify),
            }),
            Arc::new(AtomicBool::new(false)),
        )
    }

    pub(crate) fn detached() -> Self {
        Self::new(0, || {})
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire) || self.1.load(Ordering::Acquire)
    }

    fn device_generation(&self) -> Self {
        Self(self.0.clone(), Arc::new(AtomicBool::new(false)))
    }

    fn retire_device(&self) {
        self.update(|s| {
            self.0.auth_generation.fetch_add(1, Ordering::Relaxed);
            s.clear_authentication();
            if !self.cancelled() {
                s.record(SessionStatus::Recovering, Instant::now());
            }
            self.1.store(true, Ordering::Release);
            self.0.changed.notify_all();
        });
    }

    pub(crate) fn wait(&self, duration: Duration) -> bool {
        let guard = self.0.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self
            .0
            .changed
            .wait_timeout_while(guard, duration, |_| !self.cancelled());
        self.cancelled()
    }

    pub(crate) fn wait_worker(&self, quit: &AtomicBool, duration: Duration) -> bool {
        let guard = self.0.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.0.changed.wait_timeout_while(guard, duration, |_| {
            !self.cancelled() && !quit.load(Ordering::Acquire)
        });
        self.cancelled() || quit.load(Ordering::Acquire)
    }

    pub(crate) fn wake_workers(&self) {
        let _guard = self.0.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        self.0.changed.notify_all();
    }

    pub(crate) fn schedule(&self, time: chrono::NaiveTime) {
        let now = chrono::Local::now().naive_local();
        let mut until = now.date().and_time(time);
        if until < now {
            until += chrono::Duration::days(1);
        }
        *self
            .0
            .scheduled_until
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(until);
        self.event(SessionStatus::ScheduledWait);
    }

    fn update(&self, change: impl FnOnce(&mut SessionSnapshot)) {
        {
            let mut snapshot = self.0.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut snapshot);
            snapshot.sequence += 1;
        }
        // A notification is advisory; the authoritative snapshot remains
        // available even if the receiver has disappeared.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.0.notify)()));
    }

    pub(crate) fn event(&self, status: SessionStatus) {
        self.update(|s| {
            if self.cancelled() {
                return;
            }
            if matches!(
                status,
                SessionStatus::Authenticating | SessionStatus::ScheduledWait
            ) {
                self.0.auth_generation.fetch_add(1, Ordering::Relaxed);
            }
            s.record(status, Instant::now());
        });
    }

    pub(crate) fn invalidate_authentication(&self) {
        self.update(|s| {
            self.0.auth_generation.fetch_add(1, Ordering::Relaxed);
            s.clear_authentication();
            if !self.cancelled() {
                s.record(SessionStatus::Recovering, Instant::now());
            }
        });
    }

    pub(crate) fn authenticated(&self) -> u64 {
        let mut generation = 0;
        self.update(|s| {
            if !self.cancelled() {
                generation = self.0.auth_generation.load(Ordering::Relaxed);
                s.record(SessionStatus::Authenticated, Instant::now());
            }
        });
        generation
    }

    pub(crate) fn identity_heartbeat(&self) {
        self.update(|s| {
            if !self.cancelled() && s.authenticated {
                s.last_activity = Some(Instant::now());
            }
        });
    }

    pub(crate) fn heartbeat(&self, generation: u64) {
        self.update(|s| {
            if !self.cancelled() && generation == self.0.auth_generation.load(Ordering::Relaxed) {
                s.record(SessionStatus::Healthy, Instant::now());
            }
        });
    }

    pub(crate) fn reject(&self, reason: Rejection) {
        self.update(|s| {
            if !self.cancelled() {
                s.outcome = Some(SessionOutcome::Rejected(reason));
                s.record(SessionStatus::Stopping, Instant::now());
                self.0.cancelled.store(true, Ordering::Release);
                self.0.changed.notify_all();
            }
        });
    }

    pub(crate) fn stop(&self) {
        if self.0.cancelled.load(Ordering::Acquire) {
            return;
        }
        self.update(|s| {
            if s.outcome.is_some() {
                return;
            }
            self.0.cancelled.store(true, Ordering::Release);
            s.record(SessionStatus::Stopping, Instant::now());
            self.0.changed.notify_all();
        });
    }

    pub(crate) fn fail(&self) {
        self.0.failed.store(true, Ordering::Release);
        self.stop();
    }

    /// Every background worker uses this boundary. A panic cancels the whole
    /// session; the owning process still joins the worker before completion.
    pub(crate) fn spawn(
        &self,
        name: &str,
        work: impl FnOnce() + Send + 'static,
    ) -> io::Result<JoinHandle<()>> {
        #[cfg(feature = "offline-tests")]
        if self
            .0
            .spawn_budget
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_err()
        {
            return Err(io::Error::other("offline thread creation failure"));
        }
        let ctx = self.clone();
        thread::Builder::new().name(name.into()).spawn(move || {
            PROTOCOL_THREAD.with(|flag| flag.set(true));
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                ctx.fail();
            }
        })
    }
}

pub struct SessionHandle {
    ctx: Context,
    worker: Option<JoinHandle<()>>,
}

impl SessionHandle {
    pub fn request_stop(&self) {
        self.ctx.stop();
    }
    pub fn snapshot(&self) -> SessionSnapshot {
        self.ctx
            .0
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(|w| w.is_finished())
    }
    /// Called only after is_finished, or by a non-UI owner prepared to wait.
    pub fn join(mut self) -> SessionOutcome {
        self.request_stop();
        if self.worker.take().is_some_and(|w| w.join().is_err()) {
            return SessionOutcome::ThreadFailed;
        }
        self.snapshot()
            .outcome
            .unwrap_or(SessionOutcome::ThreadFailed)
    }
}
impl Drop for SessionHandle {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.ctx.stop();
            // Normal UI teardown always reaps in advance. For an abandoned
            // library owner, hand the join to a background cleanup owner.
            // The process-wide lease remains held by the session itself.
            let _ = thread::Builder::new()
                .name("Drcom-Join".into())
                .spawn(move || {
                    let _ = worker.join();
                });
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);
struct Lease;
impl Drop for Lease {
    fn drop(&mut self) {
        SESSION_ACTIVE.store(false, Ordering::Release);
    }
}

/// Only one active lifetime can be acquired from a manager, including while
/// initializing and stopping. The manager retains ownership until reaped.
#[derive(Default)]
pub struct SessionManager {
    active: Option<SessionHandle>,
}

impl SessionManager {
    pub fn active(&self) -> Option<&SessionHandle> {
        self.active.as_ref()
    }

    pub fn start(
        &mut self,
        config: SessionConfig,
        notify: impl Fn() + Send + Sync + 'static,
    ) -> io::Result<u64> {
        self.start_with_backend(
            config,
            notify,
            Arc::new(RealBackend {
                check_identity: true,
            }),
        )
    }

    pub(crate) fn start_with_backend(
        &mut self,
        config: SessionConfig,
        notify: impl Fn() + Send + Sync + 'static,
        backend: Arc<dyn Backend>,
    ) -> io::Result<u64> {
        self.start_work(notify, move |ctx| {
            if let Err(detail) =
                crate::settings::validate_credentials(&config.username, &config.password)
            {
                return SessionOutcome::ConfigurationError(detail);
            }
            let mut overrides = HashMap::from([
                ("username".into(), config.username),
                ("password".into(), config.password),
            ]);
            let choice = match config.adapter_id {
                Some(id) => AdapterChoice::Selected(id),
                None if config.mac.is_some() => AdapterChoice::UniqueMac,
                None => AdapterChoice::Configured,
            };
            if let Some(mac) = config.mac {
                overrides.insert("mac".into(), mac);
            }
            match Settings::read_config(&config.config_file, &overrides) {
                Ok(settings) => {
                    #[cfg(feature = "log4rs")]
                    let settings = {
                        let mut settings = settings;
                        settings.log.file_directory = config
                            .data_root
                            .join(&settings.log.file_directory)
                            .to_string_lossy()
                            .into_owned();
                        settings
                    };
                    run_with_backend(settings, false, ctx, backend, choice)
                }
                Err(e) => SessionOutcome::ConfigurationError(e),
            }
        })
    }

    #[cfg(feature = "cli")]
    pub fn start_cli(&mut self, settings: Settings, debug: bool) -> io::Result<u64> {
        self.start_work(|| {}, move |ctx| run(settings, debug, ctx))
    }

    pub(crate) fn start_work(
        &mut self,
        notify: impl Fn() + Send + Sync + 'static,
        work: impl FnOnce(Context) -> SessionOutcome + Send + 'static,
    ) -> io::Result<u64> {
        if self.active.is_some() {
            return Err(io::Error::other("已有认证会话尚未回收"));
        }
        install_panic_hook();
        if SESSION_ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(io::Error::other("已有认证会话尚未结束"));
        }
        let lease = Lease;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let ctx = Context::new(id, notify);
        let owner = ctx.clone();
        let worker = thread::Builder::new()
            .name("Drcom-Session".into())
            .spawn(move || {
                let _lease = lease;
                PROTOCOL_THREAD.with(|flag| flag.set(true));
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(owner.clone())))
                        .unwrap_or(SessionOutcome::ThreadFailed);
                let result = if owner.0.failed.load(Ordering::Acquire) {
                    SessionOutcome::ThreadFailed
                } else {
                    result
                };
                owner.update(|s| {
                    if s.outcome.is_none() {
                        s.outcome = Some(result);
                    }
                    s.clear_authentication();
                });
            })?;
        self.active = Some(SessionHandle {
            ctx,
            worker: Some(worker),
        });
        Ok(id)
    }

    pub fn reap(&mut self) -> Option<SessionOutcome> {
        if !self.active.as_ref()?.is_finished() {
            return None;
        }
        Some(self.active.take().unwrap().join())
    }
}

pub(crate) trait Backend: Send + Sync {
    fn device(
        &self,
        mac: Option<MacAddr>,
        ip: Option<IpAddr>,
        choice: &AdapterChoice,
    ) -> io::Result<device::Device>;
    fn resolve(
        &self,
        settings: &Settings,
        binding: Option<device::TransportBinding>,
        ctx: &Context,
    ) -> Option<(IpAddr, SocketAddr)>;
    fn socket(
        &self,
        ip: IpAddr,
        binding: Option<device::TransportBinding>,
        ctx: &Context,
    ) -> Option<Arc<dyn socket::Datagram>>;
    fn device_current(&self, _device: &device::Device) -> bool {
        true
    }
    #[cfg(feature = "offline-tests")]
    fn spawn_budget(&self) -> usize {
        usize::MAX
    }
}

struct RealBackend {
    check_identity: bool,
}
impl Backend for RealBackend {
    fn device(
        &self,
        mac: Option<MacAddr>,
        ip: Option<IpAddr>,
        choice: &AdapterChoice,
    ) -> io::Result<device::Device> {
        match choice {
            AdapterChoice::Configured => device::get_device(mac, ip),
            _ => device::selected_interface(device::get_all_interfaces(), choice, mac)
                .and_then(|adapter| device::Device::from_selected_interface(adapter, ip)),
        }
    }
    fn resolve(
        &self,
        settings: &Settings,
        binding: Option<device::TransportBinding>,
        ctx: &Context,
    ) -> Option<(IpAddr, SocketAddr)> {
        socket::resolve_dns(settings, binding, ctx)
    }
    fn socket(
        &self,
        ip: IpAddr,
        binding: Option<device::TransportBinding>,
        ctx: &Context,
    ) -> Option<Arc<dyn socket::Datagram>> {
        socket::socket_bind(ip, binding, ctx)
            .and_then(|s| socket::Socket::new(s).ok())
            .map(|s| Arc::new(s) as _)
    }
    fn device_current(&self, device: &device::Device) -> bool {
        device::get_all_interfaces().iter().any(|adapter| {
            if self.check_identity { return device.matches_interface(adapter); }
            // Keep the independent CLI's pre-existing MAC/address behavior.
            #[cfg(windows)]
            let up = adapter.is_up;
            #[cfg(not(windows))]
            let up = adapter.is_up();
            up && adapter.mac == Some(device.mac) && adapter.ips.contains(&device.ip_net)
        })
    }
}

#[cfg(feature = "cli")]
fn run(settings: Settings, debug: bool, ctx: Context) -> SessionOutcome {
    run_with_backend(
        settings,
        debug,
        ctx,
        Arc::new(RealBackend {
            check_identity: false,
        }),
        AdapterChoice::Configured,
    )
}

pub(crate) fn run_with_backend(
    settings: Settings,
    debug: bool,
    ctx: Context,
    backend: Arc<dyn Backend>,
    choice: AdapterChoice,
) -> SessionOutcome {
    #[cfg(feature = "offline-tests")]
    ctx.0
        .spawn_budget
        .store(backend.spawn_budget(), Ordering::Release);
    if let Err(detail) =
        crate::settings::validate_credentials(&settings.username, &settings.password)
    {
        return SessionOutcome::ConfigurationError(detail);
    }
    let _logs = logger::init(&settings, debug);
    if ctx.cancelled() {
        return SessionOutcome::Stopped;
    }
    let device = match backend.device(settings.mac, settings.ip, &choice) {
        Ok(device) => Arc::new(device),
        Err(_) => return SessionOutcome::StartupFailed,
    };
    // A cancelled, blocked adapter open must not start workers or send a
    // Logoff for a login that never began.
    if ctx.cancelled() {
        return SessionOutcome::Stopped;
    }
    let settings = Arc::new(settings);
    let mut current = device;
    while !ctx.cancelled() {
        let result = run_generation(
            settings.clone(),
            ctx.device_generation(),
            backend.clone(),
            current,
            &choice,
        );
        if result == SessionOutcome::ThreadFailed {
            return result;
        }
        if ctx.cancelled() {
            break;
        }
        let mut delay = 1;
        let max_device_wait = settings.reconnect.clamp(1, 3);
        loop {
            ctx.event(SessionStatus::Recovering);
            if ctx.wait(Duration::from_secs(delay)) {
                return SessionOutcome::Stopped;
            }
            match backend.device(settings.mac, settings.ip, &choice) {
                Ok(device) => {
                    current = Arc::new(device);
                    break;
                }
                Err(_) => delay = (delay * 2).min(max_device_wait),
            }
        }
    }
    SessionOutcome::Stopped
}

fn run_generation(
    settings: Arc<Settings>,
    ctx: Context,
    backend: Arc<dyn Backend>,
    device: Arc<device::Device>,
    choice: &AdapterChoice,
) -> SessionOutcome {
    let binding = match device.transport_binding(choice) {
        Ok(binding) => binding,
        Err(_) => return SessionOutcome::StartupFailed,
    };
    let mac = device.mac;
    let ip = device.ip_net.ip();
    let relay = Arc::new(EapRelay::default());
    let eap_worker = {
        let (ctx2, settings, device) = (ctx.clone(), settings.clone(), device.clone());
        let backend = backend.clone();
        let relay = relay.clone();
        ctx.spawn("EAP-Owner", move || {
            while !ctx2.cancelled() {
                ctx2.event(SessionStatus::Authenticating);
                let mut process = eap::Process::new(&settings, device.clone(), relay.clone());
                process.set_context(ctx2.clone());
                let state = process.start();
                if !matches!(state, State::Sleep) {
                    ctx2.invalidate_authentication();
                }
                relay.publish(ChannelData {
                    state: state.clone(),
                    data: Vec::new(),
                    generation: 0,
                });
                drop(process);
                if ctx2.cancelled() {
                    break;
                }
                if matches!(state, State::Quit) {
                    ctx2.retire_device();
                    break;
                }
                if matches!(state, State::Sleep) {
                    scheduled_wait(&ctx2);
                    if !ctx2.cancelled() && !backend.device_current(&device) {
                        ctx2.retire_device();
                        break;
                    }
                    ctx2.event(SessionStatus::Authenticating);
                } else {
                    ctx2.event(SessionStatus::Recovering);
                    if ctx2.wait(Duration::from_secs(settings.reconnect)) {
                        break;
                    }
                }
            }
        })
    };
    let eap_worker = match eap_worker {
        Ok(w) => w,
        Err(_) => return SessionOutcome::ThreadFailed,
    };
    let udp_worker = {
        let (ctx2, relay) = (ctx.clone(), relay.clone());
        let backend = backend.clone();
        let device = device.clone();
        ctx.spawn("UDP-Owner", move || {
            while !ctx2.cancelled() {
                let current = || !ctx2.cancelled() && (binding.is_none() || backend.device_current(&device));
                if !current() { ctx2.retire_device(); break; }
                let transport = backend.resolve(&settings, binding, &ctx2).and_then(|(remote, dns)| {
                    if !current() { return None; }
                    backend.socket(remote, binding, &ctx2).map(|sock| (sock, dns))
                });
                if !current() { ctx2.retire_device(); break; }
                let Some((sock, dns)) = transport else {
                    if !ctx2.cancelled() {
                        ctx2.event(SessionStatus::Recovering);
                        ctx2.wait(Duration::from_secs(settings.reconnect));
                    }
                    continue;
                };
                while !ctx2.cancelled() {
                    if !current() { ctx2.retire_device(); break; }
                    // STOP/SLEEP keep the transport, as in the previous
                    // protocol retry loop. Each login owns fresh workers and
                    // checksum state. QUIT retires the socket and DNS result.
                    let mut process =
                        udp::Process::new(&settings, sock.clone(), relay.subscribe(), mac, ip, dns);
                    process.set_context(ctx2.clone());
                    let state = process.start();
                    drop(process);
                    if ctx2.cancelled() {
                        break;
                    }
                    if matches!(state, State::Sleep) {
                        scheduled_wait(&ctx2);
                    } else {
                        ctx2.event(SessionStatus::Recovering);
                        ctx2.wait(Duration::from_secs(settings.reconnect));
                    }
                    if matches!(state, State::Quit) {
                        break;
                    }
                }
            }
        })
    };
    if udp_worker.is_err() {
        ctx.fail();
    }
    while !ctx.cancelled() {
        if ctx.wait(Duration::from_secs(3)) {
            break;
        }
        let waiting = ctx
            .0
            .snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
            == SessionStatus::ScheduledWait;
        if !waiting && !backend.device_current(&device) {
            ctx.retire_device();
        }
    }
    let _ = eap_worker.join();
    if let Ok(worker) = udp_worker {
        let _ = worker.join();
    }
    // All ordinary senders are joined. This is the only end-session logoff.
    {
        let started = Instant::now();
        let result = device.send(eap::logoff_frame(device.mac));
        if result.is_err() || started.elapsed() > Duration::from_secs(1) {
            log::warn!("End-session Logoff failed or exceeded the one-second target");
        }
    }
    SessionOutcome::Stopped
}

fn scheduled_wait(ctx: &Context) {
    // Both protocol owners observe the same absolute deadline, including a
    // UDP generation subscribing just after the planned resumption time.
    let Some(until) = *ctx
        .0
        .scheduled_until
        .lock()
        .unwrap_or_else(|e| e.into_inner())
    else {
        return;
    };
    while !ctx.cancelled() && chrono::Local::now().naive_local() < until {
        ctx.wait(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_udp_completion_cannot_cancel_scheduled_wait() {
        let ctx = Context::detached();
        let old_generation = ctx.authenticated();
        ctx.heartbeat(old_generation);
        ctx.event(SessionStatus::ScheduledWait);
        let last_health = ctx.0.snapshot.lock().unwrap().last_health;
        ctx.event(SessionStatus::Healthy);
        ctx.event(SessionStatus::Recovering);
        let snapshot = ctx.0.snapshot.lock().unwrap().clone();
        assert_eq!(snapshot.status, SessionStatus::ScheduledWait);
        assert_eq!(snapshot.last_health, last_health);
        assert!(snapshot.healthy_since.is_none());
        ctx.event(SessionStatus::Authenticating);
        let generation = ctx.authenticated();
        ctx.heartbeat(old_generation);
        assert_ne!(
            ctx.0.snapshot.lock().unwrap().status,
            SessionStatus::Healthy
        );
        ctx.heartbeat(generation);
        assert_eq!(
            ctx.0.snapshot.lock().unwrap().status,
            SessionStatus::Healthy
        );
    }

    #[test]
    fn failure_invalidates_old_udp_even_after_next_success() {
        let ctx = Context::detached();
        ctx.event(SessionStatus::Authenticating);
        let first = ctx.authenticated();
        ctx.heartbeat(first);
        ctx.invalidate_authentication();
        ctx.heartbeat(first);
        assert!(!ctx.0.snapshot.lock().unwrap().authenticated);
        let second = ctx.authenticated();
        ctx.heartbeat(first);
        assert!(ctx.0.snapshot.lock().unwrap().last_health.is_none());
        ctx.heartbeat(second);
        assert_eq!(
            ctx.0.snapshot.lock().unwrap().status,
            SessionStatus::Healthy
        );
        ctx.stop();
        ctx.heartbeat(second);
        assert!(!ctx.0.snapshot.lock().unwrap().authenticated);
    }
}
