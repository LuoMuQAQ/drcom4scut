//! Compile-time-only offline protocol peer. Does not open Npcap, a network
//! socket, or a production data directory. All frames go through the actual
//! EAP/UDP worker, decoder, relay and session manager.
use crate::Settings;
use crate::device::{
    AdapterChoice, DataLinkReceiver, DataLinkSender, Device, NetworkInterface, selected_interface,
};
use crate::session::{
    Backend, Context, SessionConfig, SessionManager, SessionOutcome, SessionStatus,
};
use crate::socket::Datagram;
use crossbeam_channel::{Receiver, Sender, unbounded};
use md5::Digest;
use pnet_base::MacAddr;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Counts {
    #[cfg(test)]
    defer_dns: AtomicBool,
    endpoints: AtomicUsize,
    logoffs: AtomicUsize,
    starts: AtomicUsize,
    identities: AtomicUsize,
    challenges: AtomicUsize,
    heartbeats: AtomicUsize,
    device_opens: AtomicUsize,
    address_changed: AtomicBool,
    info_address: std::sync::Mutex<Option<[u8; 4]>>,
    opened_names: std::sync::Mutex<Vec<String>>,
    logoff_names: std::sync::Mutex<Vec<String>>,
    dns_bindings: std::sync::Mutex<Vec<Option<crate::device::TransportBinding>>>,
    udp_bindings: std::sync::Mutex<Vec<Option<crate::device::TransportBinding>>>,
}

struct Endpoint(Arc<Counts>);
impl Endpoint {
    fn new(counts: &Arc<Counts>) -> Self {
        counts.endpoints.fetch_add(1, Ordering::SeqCst);
        Self(counts.clone())
    }
}
impl Drop for Endpoint {
    fn drop(&mut self) {
        self.0.endpoints.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    ManagerPanic,
    WorkerPanic,
    DnsWait,
    BlockedOpen,
    NoRoute,
    NoEap,
    RepeatedIdentity,
    Rejected,
    AddressChange,
    Night,
    MissingDevice,
    PartialSpawn,
    LogDisabled,
    LogUnwritable,
}

struct Peer {
    counts: Arc<Counts>,
    mac: MacAddr,
    username: String,
    password: String,
    fault: Fault,
    release: Arc<AtomicBool>,
    inbox: std::sync::Mutex<Option<Sender<Vec<u8>>>>,
    interfaces: Option<std::sync::Mutex<Vec<NetworkInterface>>>,
}

fn frame(mac: MacAddr, code: u8, id: u8, body: &[u8]) -> Vec<u8> {
    let mut data = vec![
        mac.0, mac.1, mac.2, mac.3, mac.4, mac.5, 1, 2, 3, 4, 5, 6, 0x88, 0x8e, 1, 0,
    ];
    let length = (body.len() + 4) as u16;
    data.extend(length.to_be_bytes());
    data.extend([code, id]);
    data.extend(length.to_be_bytes());
    data.extend(body);
    data
}

struct EthernetTx {
    endpoint: Endpoint,
    mac: MacAddr,
    username: String,
    password: String,
    reply: Sender<Vec<u8>>,
    fault: Fault,
    name: String,
}
impl DataLinkSender for EthernetTx {
    fn build_and_send(
        &mut self,
        count: usize,
        size: usize,
        fill: &mut dyn FnMut(&mut [u8]),
    ) -> Option<io::Result<()>> {
        for _ in 0..count {
            let mut b = vec![0; size];
            fill(&mut b);
            if let Err(error) = self.send_to(&b, None)? {
                return Some(Err(error));
            }
        }
        Some(Ok(()))
    }
    fn send_to(&mut self, data: &[u8], _: Option<NetworkInterface>) -> Option<io::Result<()>> {
        let c = &self.endpoint.0;
        let response = match data[15] {
            2 => {
                c.logoffs.fetch_add(1, Ordering::SeqCst);
                c.logoff_names.lock().unwrap().push(self.name.clone());
                return Some(Ok(()));
            }
            1 => {
                if self.fault == Fault::WorkerPanic {
                    panic!("offline worker panic");
                }
                c.starts.fetch_add(1, Ordering::SeqCst);
                if self.fault == Fault::NoEap {
                    return Some(Ok(()));
                }
                if self.fault == Fault::Rejected {
                    let _ = self.reply.send(frame(
                        self.mac,
                        1,
                        1,
                        b"\x02Authentication Fail ErrCode=0",
                    ));
                    let _ = self.reply.send(frame(self.mac, 4, 1, &[]));
                    return Some(Ok(()));
                }
                if self.fault == Fault::Night {
                    let mut body = vec![2];
                    body.extend(b"Authentication Fail ErrCode=16");
                    let _ = self.reply.send(frame(self.mac, 1, 1, &body));
                    return Some(Ok(()));
                }
                frame(self.mac, 1, 1, &[1])
            }
            0 if data[22] == 1 => {
                assert!(
                    data[23..].starts_with(self.username.as_bytes()),
                    "identity mismatch"
                );
                c.identities.fetch_add(1, Ordering::SeqCst);
                if self.fault == Fault::RepeatedIdentity {
                    if c.identities.load(Ordering::SeqCst) == 1 {
                        let _ = self.reply.send(frame(self.mac, 1, 2, &[1]));
                    }
                    return Some(Ok(()));
                }
                let mut challenge = vec![4, 16];
                challenge.extend([42; 16]);
                frame(self.mac, 1, 2, &challenge)
            }
            0 if data[22] == 4 => {
                let mut input = vec![2];
                input.extend(self.password.as_bytes());
                input.extend([42; 16]);
                let expected = md5::Md5::digest(input);
                assert!(data[24..40] == expected[..], "challenge response mismatch");
                c.challenges.fetch_add(1, Ordering::SeqCst);
                frame(self.mac, 3, 2, &[])
            }
            _ => panic!("unexpected offline EAP frame"),
        };
        let _ = self.reply.send(response);
        Some(Ok(()))
    }
}

struct EthernetRx {
    _endpoint: Endpoint,
    rx: Receiver<Vec<u8>>,
    buffer: Vec<u8>,
}
impl DataLinkReceiver for EthernetRx {
    fn next(&mut self) -> io::Result<&[u8]> {
        self.buffer = self
            .rx
            .recv_timeout(Duration::from_millis(250))
            .map_err(|_| io::ErrorKind::Interrupted)?;
        Ok(&self.buffer)
    }
}

struct UdpPeer {
    endpoint: Endpoint,
    tx: Sender<Vec<u8>>,
    rx: Receiver<Vec<u8>>,
}
impl Datagram for UdpPeer {
    fn send(&self, data: Vec<u8>, quit: &AtomicBool, ctx: &Context) -> io::Result<()> {
        if ctx.cancelled() || quit.load(Ordering::Acquire) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut response = vec![0; 40];
        response[0] = 7;
        match (data[0], data.get(4).copied(), data.get(5).copied()) {
            (7, Some(1), _) => {
                assert_eq!(data, vec![7, 0, 8, 0, 1, 0, 0, 0]);
                response[4] = 2;
            }
            (7, Some(3), _) => {
                assert_eq!(data.len(), 244);
                *self.endpoint.0.info_address.lock().unwrap() =
                    Some(data[12..16].try_into().unwrap());
                response[4] = 4;
            }
            (255, _, _) => {
                assert_eq!(data.len(), 38);
                response[4] = 6;
            }
            (7, Some(11), Some(1)) => {
                response[4] = 11;
                response[5] = 2;
            }
            (7, Some(11), Some(3)) => {
                response[4] = 11;
                response[5] = 4;
                self.endpoint.0.heartbeats.fetch_add(1, Ordering::SeqCst);
            }
            _ => panic!("unexpected offline UDP frame"),
        }
        let _ = self.tx.send(response);
        Ok(())
    }
    fn receive(&self, quit: &AtomicBool, ctx: &Context) -> io::Result<Vec<u8>> {
        while !ctx.cancelled() && !quit.load(Ordering::Acquire) {
            if let Ok(data) = self.rx.recv_timeout(Duration::from_millis(50)) {
                return Ok(data);
            }
        }
        Err(io::ErrorKind::Interrupted.into())
    }
    fn is_valid(&self) -> bool {
        true
    }
}

impl Backend for Peer {
    fn spawn_budget(&self) -> usize {
        if self.fault == Fault::PartialSpawn {
            3
        } else {
            usize::MAX
        }
    }
    fn device(
        &self,
        mac: Option<MacAddr>,
        ip: Option<IpAddr>,
        choice: &AdapterChoice,
    ) -> io::Result<Device> {
        if self.fault == Fault::ManagerPanic {
            panic!("offline manager panic");
        }
        if self.fault == Fault::MissingDevice {
            return Err(io::ErrorKind::NotFound.into());
        }
        if self.fault == Fault::BlockedOpen {
            while !self.release.load(Ordering::Acquire) {
                thread::park_timeout(Duration::from_millis(20));
            }
        }
        assert_eq!(mac, Some(self.mac));
        let attempt = self.counts.device_opens.fetch_add(1, Ordering::SeqCst);
        let address = if self.fault == Fault::AddressChange {
            assert!(
                ip.is_none(),
                "observed IP must not become an explicit override"
            );
            assert_eq!(
                self.counts.endpoints.load(Ordering::SeqCst),
                0,
                "retired generation still owns endpoints"
            );
            if attempt == 1 {
                return Err(io::ErrorKind::AddrNotAvailable.into());
            }
            if attempt == 0 {
                "127.0.0.1/8"
            } else {
                "127.0.0.2/8"
            }
        } else {
            "127.0.0.1/8"
        };
        let interface = NetworkInterface {
            name: "offline".into(),
            index: 1,
            mac,
            ips: vec![address.parse().unwrap()],
            is_up: true,
            has_gateway: true,
        };
        let inventory = self
            .interfaces
            .as_ref()
            .map(|list| list.lock().unwrap().clone())
            .unwrap_or_else(|| vec![interface]);
        let interface = match choice {
            AdapterChoice::Configured => inventory.into_iter().next().unwrap(),
            _ => selected_interface(inventory, choice, mac)?,
        };
        if !interface.is_up {
            return Err(io::ErrorKind::AddrNotAvailable.into());
        }
        let ip_net = interface
            .ips
            .iter()
            .find(|net| ip.is_none_or(|ip| ip == net.ip()))
            .copied()
            .ok_or(io::ErrorKind::AddrNotAvailable)?;
        if self.interfaces.is_some() {
            assert_eq!(self.counts.endpoints.load(Ordering::SeqCst), 0);
        }
        self.counts
            .opened_names
            .lock()
            .unwrap()
            .push(interface.name.clone());
        let (tx, rx) = unbounded();
        // Only the explicit R1 probe keeps an injection endpoint.
        if self.fault == Fault::RepeatedIdentity {
            *self.inbox.lock().unwrap() = Some(tx.clone());
        }
        let send = EthernetTx {
            endpoint: Endpoint::new(&self.counts),
            mac: self.mac,
            username: self.username.clone(),
            password: self.password.clone(),
            reply: tx.clone(),
            fault: self.fault,
            name: interface.name.clone(),
        };
        let receive = EthernetRx {
            _endpoint: Endpoint::new(&self.counts),
            rx,
            buffer: Vec::new(),
        };
        Ok(Device::from_test_channel(
            interface,
            ip_net,
            (
                Box::new(send),
                Box::new(receive),
                Arc::new(move || {
                    let _ = tx.send(Vec::new());
                }),
            ),
        ))
    }
    fn device_current(&self, device: &Device) -> bool {
        if let Some(interfaces) = &self.interfaces {
            return interfaces
                .lock()
                .unwrap()
                .iter()
                .any(|a| device.matches_interface(a));
        }
        self.fault != Fault::AddressChange
            || !self.counts.address_changed.load(Ordering::SeqCst)
            || self.counts.device_opens.load(Ordering::SeqCst) > 1
    }
    fn resolve(
        &self,
        _: &Settings,
        binding: Option<crate::device::TransportBinding>,
        ctx: &Context,
    ) -> Option<(IpAddr, SocketAddr)> {
        self.counts.dns_bindings.lock().unwrap().push(binding);
        #[cfg(test)]
        while self.counts.defer_dns.load(Ordering::SeqCst) && !ctx.cancelled() {
            thread::sleep(Duration::from_millis(5));
        }
        if self.fault == Fault::DnsWait {
            ctx.wait(Duration::from_secs(90));
            return None;
        }
        Some((
            "127.0.0.1".parse().unwrap(),
            "127.0.0.1:53".parse().unwrap(),
        ))
    }
    fn socket(
        &self,
        _: IpAddr,
        binding: Option<crate::device::TransportBinding>,
        ctx: &Context,
    ) -> Option<Arc<dyn Datagram>> {
        self.counts.udp_bindings.lock().unwrap().push(binding);
        if self.fault == Fault::NoRoute {
            ctx.wait(Duration::from_secs(90));
            return None;
        }
        let (tx, rx) = unbounded();
        Some(Arc::new(UdpPeer {
            endpoint: Endpoint::new(&self.counts),
            tx,
            rx,
        }))
    }
}

fn wait_until(mut check: impl FnMut() -> bool, budget: Duration) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < budget, "offline wait exceeded budget");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Attach a deterministic peer to the real session manager for controller
/// integration tests. This function is absent from default product builds.
pub fn start_controller_peer(
    manager: &mut SessionManager,
    config: SessionConfig,
) -> io::Result<u64> {
    start_controller_peer_with_adapters(manager, config, Vec::new()).map(|(id, _)| id)
}

pub fn start_controller_peer_with_adapters(
    manager: &mut SessionManager,
    config: SessionConfig,
    names: Vec<String>,
) -> io::Result<(u64, impl Fn() -> Vec<String> + use<>)> {
    let mac = config
        .mac
        .as_deref()
        .and_then(|m| m.parse().ok())
        .ok_or_else(|| io::Error::other("offline MAC required"))?;
    let counts = Arc::new(Counts::default());
    let inventory = (!names.is_empty()).then(|| {
        std::sync::Mutex::new(
            names
                .into_iter()
                .enumerate()
                .map(|(index, name)| NetworkInterface {
                    name,
                    index: index as u32 + 1,
                    mac: Some(mac),
                    ips: vec!["127.0.0.1/8".parse().unwrap()],
                    is_up: true,
                    has_gateway: true,
                })
                .collect(),
        )
    });
    let peer = Arc::new(Peer {
        counts: counts.clone(),
        mac,
        username: config.username.clone(),
        password: config.password.clone(),
        fault: Fault::None,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: inventory,
    });
    let id = manager.start_with_backend(config, || {}, peer)?;
    Ok((id, move || counts.opened_names.lock().unwrap().clone()))
}

/// Runs exclusively on a caller-supplied scratch directory. No real network
/// or driver calls, even when installed on a connected workstation.
pub fn smoke(root: &Path, cycles: usize, round: usize, mut sample: impl FnMut(usize)) {
    std::fs::create_dir_all(root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(root.join("blocked-log-directory"), b"not a directory").unwrap();
    let mut manager = SessionManager::default();
    let mut delays = [Vec::new(), Vec::new(), Vec::new()];
    let mut previous_id = 0;
    let extra = [
        Fault::ManagerPanic,
        Fault::WorkerPanic,
        Fault::DnsWait,
        Fault::BlockedOpen,
        Fault::NoRoute,
        Fault::NoEap,
        Fault::Night,
        Fault::MissingDevice,
        Fault::PartialSpawn,
        Fault::LogDisabled,
        Fault::LogUnwritable,
        Fault::Rejected,
        Fault::None,
    ];
    for (cycle, fault) in (0..cycles)
        .map(|c| (c, Fault::None))
        .chain(extra.into_iter().enumerate().map(|(i, f)| (cycles + i, f)))
    {
        let group = if normal_sample(cycle, cycles, fault) {
            0
        } else if cycle == cycles + extra.len() - 1 {
            2
        } else {
            1
        };
        let role = ["normal", "fault", "recovery"][group];
        let _ = crate::util::take_wait_counts();
        let scenario_started = Instant::now();
        let log_dir = if fault == Fault::LogUnwritable {
            "blocked-log-directory"
        } else if fault == Fault::None {
            "normal-logs"
        } else {
            "logs"
        };
        let file_log = fault != Fault::LogDisabled;
        std::fs::write(&config_file, format!("username: ignored-yaml-user\npassword: ignored-yaml-password\nlog:\n  enable_console: false\n  enable_file: {file_log}\n  file_directory: {log_dir}\n  level: DEBUG\n")).unwrap();
        let mac = MacAddr(2, 0, 0, 0, 0, (cycle % 250) as u8);
        let username = format!("sentinel-account-{cycle}");
        let password = format!("sentinel-password-{cycle}");
        let counts = Arc::new(Counts::default());
        let release = Arc::new(AtomicBool::new(false));
        let peer = Arc::new(Peer {
            counts: counts.clone(),
            mac,
            username: username.clone(),
            password: password.clone(),
            fault,
            release: release.clone(),
            inbox: Default::default(),
            interfaces: None,
        });
        let config = || SessionConfig {
            username: username.clone(),
            password: password.clone(),
            mac: Some(mac.to_string()),
            adapter_id: None,
            config_file: config_file.clone(),
            data_root: root.to_path_buf(),
        };
        let id = manager
            .start_with_backend(config(), || {}, peer.clone())
            .unwrap();
        assert!(id > previous_id);
        previous_id = id;
        assert!(manager.start_with_backend(config(), || {}, peer).is_err());
        match fault {
            Fault::None | Fault::LogDisabled | Fault::LogUnwritable => wait_until(
                || manager.active().unwrap().snapshot().status == SessionStatus::Healthy,
                Duration::from_secs(8),
            ),
            Fault::ManagerPanic | Fault::WorkerPanic | Fault::PartialSpawn => wait_until(
                || manager.active().unwrap().is_finished(),
                Duration::from_secs(8),
            ),
            Fault::DnsWait | Fault::NoRoute => wait_until(
                || counts.logoffs.load(Ordering::SeqCst) == 1,
                Duration::from_secs(3),
            ),
            Fault::NoEap => wait_until(
                || counts.starts.load(Ordering::SeqCst) == 1,
                Duration::from_secs(5),
            ),
            Fault::RepeatedIdentity | Fault::AddressChange => unreachable!(),
            Fault::Rejected => wait_until(
                || manager.active().unwrap().is_finished(),
                Duration::from_secs(5),
            ),
            Fault::Night => wait_until(
                || manager.active().unwrap().snapshot().status == SessionStatus::ScheduledWait,
                Duration::from_secs(5),
            ),
            Fault::MissingDevice => wait_until(
                || manager.active().unwrap().is_finished(),
                Duration::from_secs(3),
            ),
            Fault::BlockedOpen => thread::sleep(Duration::from_millis(100)),
        }
        let start = Instant::now();
        manager.active().unwrap().request_stop();
        manager.active().unwrap().request_stop();
        if fault == Fault::BlockedOpen {
            thread::sleep(Duration::from_secs(3));
            assert!(manager.reap().is_none(), "blocked driver falsely reaped");
            release.store(true, Ordering::Release);
        }
        wait_until(
            || manager.active().unwrap().is_finished(),
            Duration::from_secs(3),
        );
        let outcome = manager.reap().unwrap();
        let stop_ms = start.elapsed().as_millis();
        delays[group].push(stop_ms);
        assert!(manager.reap().is_none());
        if fault == Fault::BlockedOpen {
            assert_eq!(counts.logoffs.load(Ordering::SeqCst), 0);
            assert_eq!(counts.starts.load(Ordering::SeqCst), 0);
        }
        assert_eq!(
            counts.endpoints.load(Ordering::SeqCst),
            0,
            "live endpoint leaked"
        );
        if matches!(
            fault,
            Fault::None | Fault::LogDisabled | Fault::LogUnwritable
        ) {
            assert_eq!(outcome, SessionOutcome::Stopped);
            assert_eq!(counts.logoffs.load(Ordering::SeqCst), 2);
            assert_eq!(counts.starts.load(Ordering::SeqCst), 1);
            assert_eq!(counts.identities.load(Ordering::SeqCst), 1);
            assert_eq!(counts.challenges.load(Ordering::SeqCst), 1);
            assert!(counts.heartbeats.load(Ordering::SeqCst) >= 1);
        } else if matches!(
            fault,
            Fault::ManagerPanic | Fault::WorkerPanic | Fault::PartialSpawn
        ) {
            assert_eq!(outcome, SessionOutcome::ThreadFailed);
        } else if fault == Fault::MissingDevice {
            assert_eq!(outcome, SessionOutcome::StartupFailed);
        } else if fault == Fault::Rejected {
            assert_eq!(
                outcome,
                SessionOutcome::Rejected(crate::Rejection::InvalidCredentials)
            );
            assert_eq!(counts.starts.load(Ordering::SeqCst), 1);
        } else {
            assert_eq!(outcome, SessionOutcome::Stopped);
        }
        let (ready, fallback) = crate::util::take_wait_counts();
        println!(
            "scenario cycle={cycle} kind={fault:?} elapsed_ms={} stop_ms={stop_ms} ready_wakes={ready} fallback_wakes={fallback} endpoints=0 round={round} role={role}",
            scenario_started.elapsed().as_millis()
        );
        sample(cycle);
    }
    let log = std::fs::read_to_string(root.join("logs/latest.log")).unwrap_or_default();
    assert!(
        !log.contains("sentinel-account-")
            && !log.contains("sentinel-password-")
            && !log.contains("ignored-yaml-")
    );
    assert!(!root.join("runtime").exists());
    let normal_log =
        std::fs::read_to_string(root.join("normal-logs/latest.log")).unwrap_or_default();
    assert!(normal_log.contains("Heartbeat done."));
    assert!(!normal_log.contains("Unexpected! Send channel is disconnected!"));
    assert!(
        !normal_log.contains("sentinel-account-") && !normal_log.contains("sentinel-password-")
    );
    println!(
        "cycles={cycles} + {} fault/recovery scenarios; active endpoints=0",
        extra.len()
    );
    for (role, mut group) in ["normal", "fault", "recovery"].into_iter().zip(delays) {
        let count = group.len();
        match percentiles(&mut group) {
            Some((p50, p95, max)) => println!(
                "stop_ms round={round} role={role} count={count} p50={p50} p95={p95} max={max}"
            ),
            None => println!("stop_ms round={round} role={role} count=0 no_samples"),
        }
    }
}

fn percentiles(values: &mut [u128]) -> Option<(u128, u128, u128)> {
    values.sort_unstable();
    let last = values.len().checked_sub(1)?;
    Some((
        values[values.len() / 2],
        values[last * 95 / 100],
        values[last],
    ))
}

#[test]
fn round4_percentiles() {
    assert_eq!(percentiles(&mut []), None);
    assert_eq!(percentiles(&mut [0]), Some((0, 0, 0)));
    assert_eq!(
        percentiles(&mut [u128::MAX, 0]),
        Some((u128::MAX, 0, u128::MAX))
    );
    assert_eq!(percentiles(&mut [7; 100]), Some((7, 7, 7)));
    assert_eq!(
        percentiles(&mut (0..100).rev().collect::<Vec<_>>()),
        Some((50, 94, 99))
    );
}

#[test]
fn repeated_identity_without_success_is_not_authenticated() {
    let _serial = TEST_SESSIONS.lock().unwrap();
    let root = std::env::temp_dir().join(format!("tidelink-r1-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(
        &config_file,
        "log:\n  enable_console: false\n  enable_file: false\n",
    )
    .unwrap();
    let counts = Arc::new(Counts::default());
    let mac = MacAddr(2, 0, 0, 0, 0, 1);
    let peer = Arc::new(Peer {
        counts: counts.clone(),
        mac,
        username: "synthetic".into(),
        password: "test-only".into(),
        fault: Fault::RepeatedIdentity,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: None,
    });
    let mut manager = SessionManager::default();
    manager
        .start_with_backend(
            SessionConfig {
                username: peer.username.clone(),
                password: peer.password.clone(),
                mac: Some(mac.to_string()),
                adapter_id: None,
                config_file,
                data_root: root.clone(),
            },
            || {},
            peer.clone(),
        )
        .unwrap();
    wait_until(
        || counts.identities.load(Ordering::SeqCst) == 2,
        Duration::from_secs(5),
    );
    let snapshot = manager.active().unwrap().snapshot();
    let mut challenge = vec![4, 16];
    challenge.extend([42; 16]);
    let inbox = peer.inbox.lock().unwrap().take().unwrap();
    inbox.send(frame(mac, 1, 2, &challenge)).unwrap();
    wait_until(
        || manager.active().unwrap().snapshot().status == SessionStatus::Healthy,
        Duration::from_secs(5),
    );
    inbox.send(frame(mac, 4, 2, &[])).unwrap();
    wait_until(
        || !manager.active().unwrap().snapshot().authenticated,
        Duration::from_secs(3),
    );
    manager.active().unwrap().request_stop();
    wait_until(
        || manager.active().unwrap().is_finished(),
        Duration::from_secs(3),
    );
    assert_eq!(manager.reap(), Some(SessionOutcome::Stopped));
    assert_eq!(counts.endpoints.load(Ordering::SeqCst), 0);
    assert!(
        !snapshot.authenticated,
        "cached identity is not proof of authentication"
    );
    assert!(snapshot.last_health.is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
static TEST_SESSIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn changed_device_address_retires_both_protocols_before_reopening() {
    let _serial = TEST_SESSIONS.lock().unwrap();
    let root = std::env::temp_dir().join(format!("tidelink-address-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(
        &config_file,
        "log:\n  enable_console: false\n  enable_file: false\n",
    )
    .unwrap();
    let counts = Arc::new(Counts::default());
    let mac = MacAddr(2, 0, 0, 0, 0, 2);
    let peer = Arc::new(Peer {
        counts: counts.clone(),
        mac,
        username: "synthetic".into(),
        password: "test-only".into(),
        fault: Fault::AddressChange,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: None,
    });
    let mut manager = SessionManager::default();
    manager
        .start_with_backend(
            SessionConfig {
                username: peer.username.clone(),
                password: peer.password.clone(),
                mac: Some(mac.to_string()),
                adapter_id: None,
                config_file,
                data_root: root.clone(),
            },
            || {},
            peer,
        )
        .unwrap();
    wait_until(
        || manager.active().unwrap().snapshot().status == SessionStatus::Healthy,
        Duration::from_secs(5),
    );
    assert_eq!(*counts.info_address.lock().unwrap(), Some([127, 0, 0, 1]));
    // The interface is valid through the initial DNS/socket checks and full
    // heartbeat. Change it explicitly only once that generation is healthy.
    counts.address_changed.store(true, Ordering::SeqCst);
    wait_until(
        || {
            counts.device_opens.load(Ordering::SeqCst) >= 3
                && manager.active().unwrap().snapshot().status == SessionStatus::Healthy
        },
        Duration::from_secs(25),
    );
    assert_eq!(*counts.info_address.lock().unwrap(), Some([127, 0, 0, 2]));
    manager.active().unwrap().request_stop();
    wait_until(
        || manager.active().unwrap().is_finished(),
        Duration::from_secs(3),
    );
    assert_eq!(manager.reap(), Some(SessionOutcome::Stopped));
    assert_eq!(counts.endpoints.load(Ordering::SeqCst), 0);
    assert_eq!(counts.logoffs.load(Ordering::SeqCst), 4);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selected_guid_survives_duplicate_mac_and_device_reopen() {
    let _serial = TEST_SESSIONS.lock().unwrap();
    let root = std::env::temp_dir().join(format!("tidelink-guid-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(
        &config_file,
        "log:\n  enable_console: false\n  enable_file: false\n",
    )
    .unwrap();
    let mac = MacAddr(2, 0, 0, 0, 0, 3);
    let a = NetworkInterface {
        name: r"\Device\NPF_{11111111-1111-1111-1111-111111111111}".into(),
        index: 1,
        mac: Some(mac),
        ips: vec!["127.0.0.1/8".parse().unwrap()],
        is_up: true,
        has_gateway: true,
    };
    let mut b = a.clone();
    b.name = r"\Device\NPF_{22222222-2222-2222-2222-222222222222}".into();
    b.index = 2;
    let counts = Arc::new(Counts::default());
    let peer = Arc::new(Peer {
        counts: counts.clone(),
        mac,
        username: "synthetic".into(),
        password: "test-only".into(),
        fault: Fault::None,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: Some(std::sync::Mutex::new(vec![a.clone(), b.clone()])),
    });
    let mut manager = SessionManager::default();
    manager
        .start_with_backend(
            SessionConfig {
                username: peer.username.clone(),
                password: peer.password.clone(),
                mac: Some(mac.to_string()),
                adapter_id: Some("{22222222-2222-2222-2222-222222222222}".into()),
                config_file,
                data_root: root.clone(),
            },
            || {},
            peer.clone(),
        )
        .unwrap();
    wait_until(
        || manager.active().unwrap().snapshot().status == SessionStatus::Healthy,
        Duration::from_secs(8),
    );
    assert_eq!(*counts.opened_names.lock().unwrap(), vec![b.name.clone()]);
    assert_eq!(*counts.info_address.lock().unwrap(), Some([127, 0, 0, 1]));
    let first = Some(crate::device::TransportBinding {
        source: "127.0.0.1".parse().unwrap(),
        index: 2,
    });
    assert_eq!(counts.dns_bindings.lock().unwrap().last(), Some(&first));
    assert_eq!(counts.udp_bindings.lock().unwrap().last(), Some(&first));
    let inventory = peer.interfaces.as_ref().unwrap();
    *inventory.lock().unwrap() = vec![a.clone()];
    // A has exactly the old MAC and IP but is not the selected device.
    wait_until(
        || counts.endpoints.load(Ordering::SeqCst) == 0,
        Duration::from_secs(15),
    );
    wait_until(
        || counts.device_opens.load(Ordering::SeqCst) >= 2,
        Duration::from_secs(8),
    );
    assert_eq!(*counts.opened_names.lock().unwrap(), vec![b.name.clone()]);
    b.ips = vec!["127.0.0.2/8".parse().unwrap()];
    b.index = 3;
    *inventory.lock().unwrap() = vec![b.clone(), a.clone()];
    wait_until(
        || {
            counts.opened_names.lock().unwrap().len() == 2
                && manager.active().unwrap().snapshot().status == SessionStatus::Healthy
        },
        Duration::from_secs(18),
    );
    assert_eq!(
        *counts.opened_names.lock().unwrap(),
        vec![b.name.clone(), b.name.clone()]
    );
    assert_eq!(*counts.info_address.lock().unwrap(), Some([127, 0, 0, 2]));
    let second = Some(crate::device::TransportBinding {
        source: "127.0.0.2".parse().unwrap(),
        index: 3,
    });
    assert_eq!(*counts.dns_bindings.lock().unwrap(), vec![first, second]);
    assert_eq!(*counts.udp_bindings.lock().unwrap(), vec![first, second]);
    manager.active().unwrap().request_stop();
    wait_until(
        || manager.active().unwrap().is_finished(),
        Duration::from_secs(3),
    );
    assert_eq!(manager.reap(), Some(SessionOutcome::Stopped));
    assert_eq!(counts.endpoints.load(Ordering::SeqCst), 0);
    assert_eq!(
        *counts.logoff_names.lock().unwrap(),
        vec![b.name.clone(); 4]
    );
    assert!(
        selected_interface(
            vec![a.clone(), b.clone()],
            &AdapterChoice::UniqueMac,
            Some(mac)
        )
        .is_err()
    );
    assert_eq!(
        selected_interface(vec![a.clone()], &AdapterChoice::UniqueMac, Some(mac))
            .unwrap()
            .name,
        a.name
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn round3_selected_transport_rejects_reused_index_and_preserves_configured_policy() {
    let mac = MacAddr(2, 0, 0, 0, 0, 9);
    let mut selected = NetworkInterface {
        name: "{22222222-2222-2222-2222-222222222222}".into(),
        index: 42,
        mac: Some(mac),
        ips: vec!["127.0.0.1/8".parse().unwrap()],
        is_up: true,
        has_gateway: true,
    };
    let peer = Peer {
        counts: Arc::new(Counts::default()),
        mac,
        username: "synthetic".into(),
        password: "test-only".into(),
        fault: Fault::None,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: Some(std::sync::Mutex::new(vec![selected.clone()])),
    };
    let choice = AdapterChoice::Selected(selected.name.clone());
    let opened = peer.device(Some(mac), None, &choice).unwrap();
    assert_eq!(
        opened.transport_binding(&choice).unwrap().unwrap().index,
        42
    );
    assert_eq!(
        opened
            .transport_binding(&AdapterChoice::Configured)
            .unwrap(),
        None
    );
    assert_eq!(
        opened.transport_binding(&AdapterChoice::UniqueMac).unwrap(),
        opened.transport_binding(&choice).unwrap()
    );
    selected.index = 43;
    assert!(!opened.matches_interface(&selected));
    let mut reused = selected.clone();
    reused.index = 42;
    reused.name = "{11111111-1111-1111-1111-111111111111}".into();
    assert!(!opened.matches_interface(&reused));
    drop(opened);
    assert_eq!(peer.counts.endpoints.load(Ordering::SeqCst), 0);
    *peer.interfaces.as_ref().unwrap().lock().unwrap() = vec![reused, selected];
    let reopened = peer.device(Some(mac), None, &choice).unwrap();
    assert_eq!(
        reopened.transport_binding(&choice).unwrap().unwrap().index,
        43
    );
    drop(reopened);
    assert_eq!(peer.counts.endpoints.load(Ordering::SeqCst), 0);
}

fn normal_sample(cycle: usize, cycles: usize, fault: Fault) -> bool {
    cycle < cycles && fault == Fault::None
}

#[test]
fn round4_normal_excludes_fault_and_recovery() {
    let rows = [
        (Fault::None, 0),
        (Fault::None, 4),
        (Fault::LogDisabled, 900),
        (Fault::LogUnwritable, 901),
        (Fault::None, 902),
    ];
    let mut values = Vec::new();
    for (cycle, (fault, ms)) in rows.into_iter().enumerate() {
        if normal_sample(cycle, 2, fault) {
            values.push(ms);
        }
    }
    assert_eq!(values, vec![0, 4]);
}

#[test]
fn round4_late_resolution_during_adapter_reopen() {
    let _serial = TEST_SESSIONS.lock().unwrap();
    let root = std::env::temp_dir().join(format!("tl-late-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(
        &config_file,
        "log:\n  enable_console: false\n  enable_file: false\n",
    )
    .unwrap();
    let mac = MacAddr(2, 0, 0, 0, 0, 6);
    let vpn = NetworkInterface {
        name: "{11111111-1111-1111-1111-111111111111}".into(),
        index: 5,
        mac: Some(mac),
        ips: vec!["127.0.0.1/8".parse().unwrap()],
        is_up: true,
        has_gateway: true,
    };
    let mut selected = vpn.clone();
    selected.name = "{22222222-2222-2222-2222-222222222222}".into();
    selected.has_gateway = false;
    selected.index = 7;
    let counts = Arc::new(Counts::default());
    counts.defer_dns.store(true, Ordering::SeqCst);
    let peer = Arc::new(Peer {
        counts: counts.clone(),
        mac,
        username: "synthetic".into(),
        password: "test-only".into(),
        fault: Fault::None,
        release: Arc::new(AtomicBool::new(false)),
        inbox: Default::default(),
        interfaces: Some(std::sync::Mutex::new(vec![vpn.clone(), selected.clone()])),
    });
    let mut manager = SessionManager::default();
    manager
        .start_with_backend(
            SessionConfig {
                username: peer.username.clone(),
                password: peer.password.clone(),
                mac: Some(mac.to_string()),
                adapter_id: Some(selected.name.clone()),
                config_file,
                data_root: root.clone(),
            },
            || {},
            peer.clone(),
        )
        .unwrap();
    wait_until(
        || !counts.dns_bindings.lock().unwrap().is_empty(),
        Duration::from_secs(8),
    );
    let mut reused = vpn;
    reused.index = 7;
    selected.index = 9;
    selected.ips = vec!["127.0.0.2/8".parse().unwrap()];
    *peer.interfaces.as_ref().unwrap().lock().unwrap() = vec![reused, selected.clone()];
    counts.defer_dns.store(false, Ordering::SeqCst);
    wait_until(
        || manager.active().unwrap().snapshot().status == SessionStatus::Healthy,
        Duration::from_secs(20),
    );
    let indices = |list: &std::sync::Mutex<Vec<Option<crate::device::TransportBinding>>>| {
        list.lock()
            .unwrap()
            .iter()
            .map(|x| x.unwrap().index)
            .collect::<Vec<_>>()
    };
    assert_eq!(indices(&counts.dns_bindings), [7, 9]);
    assert_eq!(indices(&counts.udp_bindings), [9]);
    assert_eq!(*counts.info_address.lock().unwrap(), Some([127, 0, 0, 2]));
    manager.active().unwrap().request_stop();
    wait_until(
        || manager.active().unwrap().is_finished(),
        Duration::from_secs(3),
    );
    assert_eq!(manager.reap(), Some(SessionOutcome::Stopped));
    assert_eq!(counts.endpoints.load(Ordering::SeqCst), 0);
    assert_eq!(
        *counts.opened_names.lock().unwrap(),
        vec![selected.name.clone(); 2]
    );
    assert!(
        counts
            .logoff_names
            .lock()
            .unwrap()
            .iter()
            .all(|n| *n == selected.name)
    );
    std::fs::remove_dir_all(root).unwrap();
}
