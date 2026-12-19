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

use crate::util::{ChannelData, State};
use crate::{device, eap, eap_relay::EapRelay, logger, settings::Settings, socket, udp};

pub struct SessionConfig {
    pub username: String,
    pub password: String,
    pub mac: Option<String>,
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
    ThreadFailed,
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
                self.authenticated = true;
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
                self.healthy_since = None;
                self.status = status;
            }
            SessionStatus::Authenticating => {
                if self.status == SessionStatus::ScheduledWait {
                    self.recovery_since = now;
                    self.status = SessionStatus::Recovering;
                } else if self.status == SessionStatus::Starting {
                    self.status = status;
                }
            }
            _ => {
                self.status = status;
            }
        }
    }
}

struct Shared {
    snapshot: Mutex<SessionSnapshot>,
    changed: Condvar,
    cancelled: AtomicBool,
    failed: AtomicBool,
    #[cfg(feature = "offline-tests")]
    spawn_budget: std::sync::atomic::AtomicUsize,
    scheduled_until: Mutex<Option<chrono::NaiveDateTime>>,
    notify: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub(crate) struct Context(Arc<Shared>);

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
        Self(Arc::new(Shared {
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
            #[cfg(feature = "offline-tests")]
            spawn_budget: std::sync::atomic::AtomicUsize::new(usize::MAX),
            scheduled_until: Mutex::new(None),
            notify: Box::new(notify),
        }))
    }

    pub(crate) fn detached() -> Self {
        Self::new(0, || {})
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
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
            s.record(status, Instant::now());
        });
    }

    pub(crate) fn stop(&self) {
        if self.cancelled() {
            return;
        }
        self.update(|s| {
            if s.outcome.is_some() {
                return;
            }
            self.0.cancelled.store(true, Ordering::Release);
            s.status = SessionStatus::Stopping;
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
        self.start_with_backend(config, notify, Arc::new(RealBackend))
    }

    pub(crate) fn start_with_backend(
        &mut self,
        config: SessionConfig,
        notify: impl Fn() + Send + Sync + 'static,
        backend: Arc<dyn Backend>,
    ) -> io::Result<u64> {
        self.start_work(notify, move |ctx| {
            if config.username.trim().is_empty() || config.password.trim().is_empty() {
                return SessionOutcome::ConfigurationError("请填写学号和密码");
            }
            let mut overrides = HashMap::from([
                ("username".into(), config.username),
                ("password".into(), config.password),
            ]);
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
                    run_with_backend(settings, false, ctx, backend)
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
                owner.update(|s| s.outcome = Some(result));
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
    fn device(&self, mac: Option<MacAddr>, ip: Option<IpAddr>) -> io::Result<device::Device>;
    fn resolve(&self, settings: &Settings, ctx: &Context) -> Option<(IpAddr, SocketAddr)>;
    fn socket(&self, ip: IpAddr, ctx: &Context) -> Option<Arc<dyn socket::Datagram>>;
    #[cfg(feature = "offline-tests")]
    fn spawn_budget(&self) -> usize {
        usize::MAX
    }
}

struct RealBackend;
impl Backend for RealBackend {
    fn device(&self, mac: Option<MacAddr>, ip: Option<IpAddr>) -> io::Result<device::Device> {
        device::get_device(mac, ip)
    }
    fn resolve(&self, settings: &Settings, ctx: &Context) -> Option<(IpAddr, SocketAddr)> {
        socket::resolve_dns(settings, ctx)
    }
    fn socket(&self, ip: IpAddr, ctx: &Context) -> Option<Arc<dyn socket::Datagram>> {
        socket::socket_bind(ip, ctx)
            .and_then(|s| socket::Socket::new(s).ok())
            .map(|s| Arc::new(s) as _)
    }
}

#[cfg(feature = "cli")]
fn run(settings: Settings, debug: bool, ctx: Context) -> SessionOutcome {
    run_with_backend(settings, debug, ctx, Arc::new(RealBackend))
}

pub(crate) fn run_with_backend(
    settings: Settings,
    debug: bool,
    ctx: Context,
    backend: Arc<dyn Backend>,
) -> SessionOutcome {
    #[cfg(feature = "offline-tests")]
    ctx.0
        .spawn_budget
        .store(backend.spawn_budget(), Ordering::Release);
    let _logs = logger::init(&settings, debug);
    if ctx.cancelled() {
        return SessionOutcome::Stopped;
    }
    let device = match backend.device(settings.mac, settings.ip) {
        Ok(device) => Arc::new(device),
        Err(_) => return SessionOutcome::StartupFailed,
    };
    // A cancelled, blocked adapter open must not start workers or send a
    // Logoff for a login that never began.
    if ctx.cancelled() {
        return SessionOutcome::Stopped;
    }
    let mac = device.mac;
    let ip = device.ip_net.ip();
    let relay = Arc::new(EapRelay::default());
    let last_device = Arc::new(Mutex::new(Some(device.clone())));
    let settings = Arc::new(settings);
    let eap_worker = {
        let (ctx2, settings, last_device) = (ctx.clone(), settings.clone(), last_device.clone());
        let backend = backend.clone();
        let relay = relay.clone();
        ctx.spawn("EAP-Owner", move || {
            let mut device = Some(device);
            while !ctx2.cancelled() {
                ctx2.event(SessionStatus::Authenticating);
                let Some(current) = device.as_ref() else {
                    break;
                };
                let mut process = eap::Process::new(&settings, current.clone(), relay.clone());
                process.set_context(ctx2.clone());
                let state = process.start();
                relay.publish(ChannelData {
                    state: state.clone(),
                    data: Vec::new(),
                });
                drop(process);
                if ctx2.cancelled() {
                    break;
                }
                if matches!(state, State::Sleep) {
                    scheduled_wait(&ctx2);
                    ctx2.event(SessionStatus::Authenticating);
                } else {
                    ctx2.event(SessionStatus::Recovering);
                    if ctx2.wait(Duration::from_secs(settings.reconnect)) {
                        break;
                    }
                }
                if matches!(state, State::Quit) {
                    // Retire the failed capture channel before opening a fresh
                    // handle for the same adapter. No old receiver can survive.
                    last_device.lock().unwrap_or_else(|e| e.into_inner()).take();
                    device.take();
                    let mut delay = 1;
                    while !ctx2.cancelled() {
                        match backend.device(Some(mac), Some(ip)) {
                            Ok(new_device) => {
                                let new_device = Arc::new(new_device);
                                *last_device.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(new_device.clone());
                                device = Some(new_device);
                                break;
                            }
                            Err(_) => {
                                ctx2.event(SessionStatus::Recovering);
                                ctx2.wait(Duration::from_secs(delay));
                                delay = (delay * 2).min(settings.reconnect);
                            }
                        }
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
        ctx.spawn("UDP-Owner", move || {
            while !ctx2.cancelled() {
                let transport = backend.resolve(&settings, &ctx2).and_then(|(remote, dns)| {
                    backend.socket(remote, &ctx2).map(|sock| (sock, dns))
                });
                let Some((sock, dns)) = transport else {
                    if !ctx2.cancelled() {
                        ctx2.event(SessionStatus::Recovering);
                        ctx2.wait(Duration::from_secs(settings.reconnect));
                    }
                    continue;
                };
                while !ctx2.cancelled() {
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
        ctx.wait(Duration::from_secs(60));
    }
    ctx.stop();
    let _ = eap_worker.join();
    if let Ok(worker) = udp_worker {
        let _ = worker.join();
    }
    // All ordinary senders are joined. This is the only end-session logoff.
    if let Some(device) = last_device.lock().unwrap_or_else(|e| e.into_inner()).take() {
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
        ctx.event(SessionStatus::Healthy);
        ctx.event(SessionStatus::ScheduledWait);
        let last_health = ctx.0.snapshot.lock().unwrap().last_health;
        ctx.event(SessionStatus::Healthy);
        ctx.event(SessionStatus::Recovering);
        let snapshot = ctx.0.snapshot.lock().unwrap().clone();
        assert_eq!(snapshot.status, SessionStatus::ScheduledWait);
        assert_eq!(snapshot.last_health, last_health);
        assert!(snapshot.healthy_since.is_none());
        ctx.event(SessionStatus::Authenticating);
        ctx.event(SessionStatus::Healthy);
        assert_eq!(
            ctx.0.snapshot.lock().unwrap().status,
            SessionStatus::Healthy
        );
    }
}
