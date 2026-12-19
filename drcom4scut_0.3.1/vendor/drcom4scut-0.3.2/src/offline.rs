//! Compile-time-only offline protocol peer. Does not open Npcap, a network
//! socket, or a production data directory. All frames go through the actual
//! EAP/UDP worker, decoder, relay and session manager.
use crate::Settings;
use crate::device::{DataLinkReceiver, DataLinkSender, Device, NetworkInterface};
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
    endpoints: AtomicUsize,
    logoffs: AtomicUsize,
    starts: AtomicUsize,
    identities: AtomicUsize,
    challenges: AtomicUsize,
    heartbeats: AtomicUsize,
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

#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    ManagerPanic,
    WorkerPanic,
    DnsWait,
    BlockedOpen,
    NoRoute,
    NoEap,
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
    fn device(&self, mac: Option<MacAddr>, _: Option<IpAddr>) -> io::Result<Device> {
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
        let (tx, rx) = unbounded();
        let send = EthernetTx {
            endpoint: Endpoint::new(&self.counts),
            mac: self.mac,
            username: self.username.clone(),
            password: self.password.clone(),
            reply: tx.clone(),
            fault: self.fault,
        };
        let receive = EthernetRx {
            _endpoint: Endpoint::new(&self.counts),
            rx,
            buffer: Vec::new(),
        };
        let interface = NetworkInterface {
            name: "offline".into(),
            index: 1,
            mac,
            ips: vec!["127.0.0.1/8".parse().unwrap()],
        };
        Ok(Device::from_test_channel(
            interface,
            "127.0.0.1/8".parse().unwrap(),
            (
                Box::new(send),
                Box::new(receive),
                Arc::new(move || {
                    let _ = tx.send(Vec::new());
                }),
            ),
        ))
    }
    fn resolve(&self, _: &Settings, ctx: &Context) -> Option<(IpAddr, SocketAddr)> {
        if self.fault == Fault::DnsWait {
            ctx.wait(Duration::from_secs(90));
            return None;
        }
        Some((
            "127.0.0.1".parse().unwrap(),
            "127.0.0.1:53".parse().unwrap(),
        ))
    }
    fn socket(&self, _: IpAddr, ctx: &Context) -> Option<Arc<dyn Datagram>> {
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
    let mac = config
        .mac
        .as_deref()
        .and_then(|m| m.parse().ok())
        .ok_or_else(|| io::Error::other("offline MAC required"))?;
    let peer = Arc::new(Peer {
        counts: Arc::new(Counts::default()),
        mac,
        username: config.username.clone(),
        password: config.password.clone(),
        fault: Fault::None,
        release: Arc::new(AtomicBool::new(false)),
    });
    manager.start_with_backend(config, || {}, peer)
}

/// Runs exclusively on a caller-supplied scratch directory. No real network
/// or driver calls, even when installed on a connected workstation.
pub fn smoke(root: &Path, cycles: usize, mut sample: impl FnMut(usize)) {
    std::fs::create_dir_all(root).unwrap();
    let config_file = root.join("config.yml");
    std::fs::write(root.join("blocked-log-directory"), b"not a directory").unwrap();
    let mut manager = SessionManager::default();
    let mut delays = Vec::new();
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
        Fault::None,
    ];
    for (cycle, fault) in (0..cycles)
        .map(|c| (c, Fault::None))
        .chain(extra.into_iter().enumerate().map(|(i, f)| (cycles + i, f)))
    {
        let log_dir = if fault == Fault::LogUnwritable {
            "blocked-log-directory"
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
        });
        let config = || SessionConfig {
            username: username.clone(),
            password: password.clone(),
            mac: Some(mac.to_string()),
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
            delays.push(start.elapsed().as_millis());
        } else if matches!(
            fault,
            Fault::ManagerPanic | Fault::WorkerPanic | Fault::PartialSpawn
        ) {
            assert_eq!(outcome, SessionOutcome::ThreadFailed);
        } else if fault == Fault::MissingDevice {
            assert_eq!(outcome, SessionOutcome::StartupFailed);
        } else {
            assert_eq!(outcome, SessionOutcome::Stopped);
        }
        sample(cycle);
    }
    let log = std::fs::read_to_string(root.join("logs/latest.log")).unwrap_or_default();
    assert!(
        !log.contains("sentinel-account-")
            && !log.contains("sentinel-password-")
            && !log.contains("ignored-yaml-")
    );
    assert!(!root.join("runtime").exists());
    delays.sort_unstable();
    println!(
        "cycles={} + {} fault/recovery scenarios; active endpoints=0; stop_ms p50={} p95={} max={}",
        cycles,
        extra.len(),
        delays[delays.len() / 2],
        delays[(delays.len() - 1) * 95 / 100],
        delays.last().unwrap()
    );
}
