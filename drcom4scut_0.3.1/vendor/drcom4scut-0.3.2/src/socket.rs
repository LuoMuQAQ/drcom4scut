use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use log::{error, info};
use trust_dns_resolver::TokioAsyncResolver;
use trust_dns_resolver::config::{NameServerConfig, Protocol, ResolverConfig, ResolverOpts};

use crate::session::Context;
use crate::settings::Settings;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub fn resolve_dns(settings: &Settings, ctx: &Context) -> Option<(IpAddr, SocketAddr)> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    info!("DNS resolving...");
    let r = settings
        .dns
        .iter()
        .filter_map(|address| {
            if ctx.cancelled() {
                return None;
            }
            let mut config = ResolverConfig::new();
            config.add_name_server(NameServerConfig {
                socket_addr: *address,
                protocol: Protocol::Udp,
                tls_dns_name: None,
                trust_negative_responses: false,
                bind_addr: None,
            });
            info!("Use DNS: {}:{}", address.ip(), address.port());
            // Drive the resolver on this owner thread; dropping the runtime
            // cancels the DNS tasks, with no detached blocking resolver thread.
            let lookup = runtime.block_on(async {
                let resolver = TokioAsyncResolver::tokio(config, ResolverOpts::default());
                let query = resolver.lookup_ip(&settings.host);
                tokio::pin!(query);
                loop {
                    if ctx.cancelled() {
                        return None;
                    }
                    if let Ok(result) =
                        tokio::time::timeout(Duration::from_millis(200), &mut query).await
                    {
                        return result.ok();
                    }
                }
            })?;
            if let Some(ip) = lookup.iter().next() {
                Some((ip, *address))
            } else {
                error!("No addresses returned!");
                None
            }
        })
        .next();
    info!("Resolve result:");
    if let Some(r1) = r {
        info!("IP: {}", &r1.0);
    } else {
        error!("Resolve failed.");
    }
    r
}

pub fn socket_bind(ip: IpAddr, ctx: &Context) -> Option<UdpSocket> {
    let mut port = 36144;
    let address = SocketAddr::new(ip, 61440);
    let mut route_wait_attempts = 0;
    const MAX_ROUTE_WAITS: u32 = 3;

    loop {
        if ctx.cancelled() {
            return None;
        }
        match UdpSocket::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port)) {
            Ok(socket) => {
                match socket.connect(address) {
                    Ok(()) => return Some(socket),
                    Err(e) => {
                        // 区分错误类型：路由问题 vs 其他问题
                        let is_route_error = e
                            .raw_os_error()
                            .map_or(false, |code| code == 10051 || code == 10065);

                        if is_route_error {
                            if route_wait_attempts < MAX_ROUTE_WAITS {
                                // 网络可能未就绪，等待后重试
                                route_wait_attempts += 1;
                                info!(
                                    "Network route not ready (attempt {}), waiting...",
                                    route_wait_attempts
                                );
                                if ctx.wait(Duration::from_millis(500 * route_wait_attempts as u64))
                                {
                                    return None;
                                }
                                continue;
                            }
                            // 路由仍不可达：扫描端口没有意义，直接放弃
                            error!(
                                "Network route not ready after {MAX_ROUTE_WAITS} attempts, give up."
                            );
                            return None;
                        }
                        // 端口绑定成功但连接失败，尝试下一个端口
                    }
                }
            }
            Err(_) => {
                if port == u16::MAX {
                    return None;
                }
            }
        }
        port += 1;
        if port > 36144 + 1000 {
            // 防止无限循环，尝试1000个端口后放弃
            return None;
        }
    }
}

pub struct Socket {
    socket: UdpSocket,
}

pub(crate) trait Datagram: Send + Sync {
    fn send(&self, data: Vec<u8>, quit: &AtomicBool, ctx: &Context) -> io::Result<()>;
    fn receive(&self, quit: &AtomicBool, ctx: &Context) -> io::Result<Vec<u8>>;
    fn is_valid(&self) -> bool;
}

impl Socket {
    pub fn new(socket: UdpSocket) -> io::Result<Socket> {
        // 设置读写超时，避免永久阻塞
        socket.set_read_timeout(Some(Duration::from_millis(250)))?;
        socket.set_write_timeout(Some(Duration::from_millis(250)))?;
        Ok(Socket { socket })
    }
}

impl Datagram for Socket {
    fn send(&self, data: Vec<u8>, quit: &AtomicBool, ctx: &Context) -> io::Result<()> {
        let l = data.len();
        let mut n = 0;
        let max_attempts = 3;
        let mut attempts = 0;
        let mut started = Instant::now();
        while n < l {
            if quit.load(Ordering::Acquire) || ctx.cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match self.socket.send(&data[n..l]) {
                Ok(sent) => {
                    if sent == 0 {
                        return Err(io::ErrorKind::WriteZero.into());
                    }
                    n += sent;
                    attempts = 0;
                    started = Instant::now();
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && started.elapsed() < Duration::from_secs(5) =>
                {
                    continue;
                }
                Err(e) if attempts < max_attempts && is_transient(&e) => {
                    attempts += 1;
                    started = Instant::now();
                    ctx.wait(Duration::from_millis(50));
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn receive(&self, quit: &AtomicBool, ctx: &Context) -> io::Result<Vec<u8>> {
        let mut buffer = [0u8; 2048];
        let start = Instant::now();
        loop {
            if quit.load(Ordering::Acquire) || ctx.cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match self.socket.recv(&mut buffer) {
                Ok(size) => return Ok(buffer[..size].to_vec()),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && start.elapsed() < Duration::from_secs(30) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn is_valid(&self) -> bool {
        // local_addr() stays valid on a broken socket; SO_ERROR is a real probe.
        matches!(self.socket.take_error(), Ok(None))
    }
}

fn is_transient(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

#[cfg(test)]
#[test]
fn blocked_loopback_read_is_cancelled_without_waiting_thirty_seconds() {
    let socket = Socket::new(UdpSocket::bind("127.0.0.1:0").unwrap()).unwrap();
    let ctx = Context::detached();
    let worker_ctx = ctx.clone();
    let worker = std::thread::spawn(move || socket.receive(&AtomicBool::new(false), &worker_ctx));
    std::thread::sleep(Duration::from_millis(50));
    let started = Instant::now();
    ctx.stop();
    assert_eq!(
        worker.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}
