use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

use log::{error, info, warn};
use std::{future::Future, pin::Pin};
use trust_dns_resolver::config::{
    LookupIpStrategy, NameServerConfig, Protocol, ResolverConfig, ResolverOpts,
};
use trust_dns_resolver::name_server::{GenericConnector, RuntimeProvider};
use trust_dns_resolver::proto::{TokioTime, iocompat::AsyncIoTokioAsStd};
use trust_dns_resolver::{AsyncResolver, TokioHandle};

use crate::device::TransportBinding;
use crate::session::Context;
use crate::settings::Settings;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
fn configure_interface(
    socket: &impl std::os::windows::io::AsRawSocket,
    index: u32,
) -> io::Result<()> {
    use windows_sys::Win32::Networking::WinSock::{
        IP_UNICAST_IF, IPPROTO_IP, SOCKET_ERROR, getsockopt, setsockopt,
    };
    let socket = socket.as_raw_socket() as usize;
    checked_interface_option(
        index,
        |value| {
            let result = unsafe {
                setsockopt(
                    socket,
                    IPPROTO_IP,
                    IP_UNICAST_IF,
                    (&value as *const u32).cast(),
                    4,
                )
            };
            if result == SOCKET_ERROR {
                Err(io::Error::from_raw_os_error(unsafe {
                    windows_sys::Win32::Networking::WinSock::WSAGetLastError()
                }))
            } else {
                Ok(())
            }
        },
        || {
            let mut value = 0u32;
            let mut size = 4;
            let result = unsafe {
                getsockopt(
                    socket,
                    IPPROTO_IP,
                    IP_UNICAST_IF,
                    (&mut value as *mut u32).cast(),
                    &mut size,
                )
            };
            if result == SOCKET_ERROR {
                return Err(io::Error::from_raw_os_error(unsafe {
                    windows_sys::Win32::Networking::WinSock::WSAGetLastError()
                }));
            }
            interface_readback(value, size)
        },
    )
}

#[cfg(any(windows, test))]
fn interface_readback(value: u32, size: i32) -> io::Result<u32> {
    if size != 4 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

fn checked_interface_option(
    index: u32,
    set: impl FnOnce(u32) -> io::Result<()>,
    get: impl FnOnce() -> io::Result<u32>,
) -> io::Result<()> {
    if index == 0 {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    // WinSock takes network order on set, but reads back a native DWORD.
    // Accepting both would also authorize the byte-swapped interface.
    set(index.to_be())?;
    if get()? != index {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn configure_interface<T>(_: &T, _: u32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[derive(Clone)]
struct DnsRuntime {
    handle: TokioHandle,
    binding: Option<TransportBinding>,
}

fn prepare_tcp(
    remote: SocketAddr,
    binding: TransportBinding,
    configure: impl FnOnce(u32) -> io::Result<()>,
    bind: impl FnOnce(SocketAddr) -> io::Result<()>,
) -> io::Result<()> {
    if !remote.is_ipv4() {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    configure(binding.index)?;
    bind(SocketAddr::new(binding.source.into(), 0))
}

fn dns_source(
    local: SocketAddr,
    remote: SocketAddr,
    binding: TransportBinding,
) -> io::Result<SocketAddr> {
    if !local.is_ipv4()
        || !remote.is_ipv4()
        || (!local.ip().is_unspecified() && local.ip() != IpAddr::V4(binding.source))
    {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    Ok(SocketAddr::new(binding.source.into(), local.port()))
}

fn dns_udp_socket(
    local: SocketAddr,
    remote: SocketAddr,
    binding: TransportBinding,
    configure: impl FnOnce(&UdpSocket, u32) -> io::Result<()>,
) -> io::Result<UdpSocket> {
    // trust-dns-resolver 0.23.2 GenericConnector passes None to the UDP
    // creator even when NameServerConfig.bind_addr is populated. Keep its
    // randomized local port, but enforce the generation's address here.
    let socket = UdpSocket::bind(dns_source(local, remote, binding)?)?;
    configure(&socket, binding.index)?;
    if socket.local_addr()?.ip() != IpAddr::V4(binding.source) {
        return Err(io::ErrorKind::AddrNotAvailable.into());
    }
    Ok(socket)
}

impl RuntimeProvider for DnsRuntime {
    type Handle = TokioHandle;
    type Timer = TokioTime;
    type Udp = tokio::net::UdpSocket;
    type Tcp = AsyncIoTokioAsStd<tokio::net::TcpStream>;

    fn create_handle(&self) -> Self::Handle {
        self.handle.clone()
    }

    fn connect_tcp(
        &self,
        remote: SocketAddr,
    ) -> Pin<Box<dyn Send + Future<Output = io::Result<Self::Tcp>>>> {
        let binding = self.binding;
        Box::pin(async move {
            let tcp = if let Some(binding) = binding {
                if !remote.is_ipv4() {
                    return Err(io::ErrorKind::AddrNotAvailable.into());
                }
                let tcp = tokio::net::TcpSocket::new_v4()?;
                prepare_tcp(
                    remote,
                    binding,
                    |index| configure_interface(&tcp, index),
                    |local| tcp.bind(local),
                )?;
                let stream = tcp.connect(remote).await?;
                if stream.local_addr()?.ip() != IpAddr::V4(binding.source) {
                    return Err(io::ErrorKind::AddrNotAvailable.into());
                }
                stream
            } else {
                tokio::net::TcpStream::connect(remote).await?
            };
            Ok(AsyncIoTokioAsStd(tcp))
        })
    }

    fn bind_udp(
        &self,
        local: SocketAddr,
        remote: SocketAddr,
    ) -> Pin<Box<dyn Send + Future<Output = io::Result<Self::Udp>>>> {
        let binding = self.binding;
        Box::pin(async move {
            if let Some(binding) = binding {
                let socket = dns_udp_socket(local, remote, binding, configure_interface)?;
                socket.set_nonblocking(true)?;
                tokio::net::UdpSocket::from_std(socket)
            } else {
                tokio::net::UdpSocket::bind(local).await
            }
        })
    }
}

fn is_fake_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            a == 198 && (b == 18 || b == 19)
        }
        IpAddr::V6(_) => false,
    }
}

fn pick_resolved_ip(
    ips: impl IntoIterator<Item = IpAddr>,
    require_ipv4: bool,
    reject_fake_ip: bool,
) -> Option<IpAddr> {
    ips.into_iter().find(|ip| {
        (!require_ipv4 || ip.is_ipv4()) && (!reject_fake_ip || !is_fake_ip(*ip))
    })
}

fn resolve_with_policy(
    binding: Option<TransportBinding>,
    cancelled: impl Fn() -> bool,
    mut query: impl FnMut(Option<TransportBinding>, bool) -> Option<(IpAddr, SocketAddr)>,
) -> Option<(IpAddr, SocketAddr)> {
    if cancelled() {
        return None;
    }
    if let Some(found) = query(binding, false) {
        return Some(found);
    }
    // Windows TUN proxies (Clash / FlClash / Mihomo / sing-box / WireGuard)
    // commonly install WFP rules blocking outbound port 53 on physical NICs.
    // Keep Dr.COM UDP:61440 bound to the selected NIC, but fall back to
    // unbound DNS (rejecting 198.18.0.0/15 FakeIP) when bound DNS fails.
    if binding.is_some() && !cancelled() {
        warn!(
            "Interface-bound DNS failed on all servers (possible VPN/TUN DNS filter); falling back to unbound DNS lookup."
        );
        return query(None, true);
    }
    None
}

fn query_dns_servers(
    runtime: &tokio::runtime::Runtime,
    settings: &Settings,
    query_binding: Option<TransportBinding>,
    require_ipv4: bool,
    reject_fake_ip: bool,
    ctx: &Context,
) -> Option<(IpAddr, SocketAddr)> {
    settings
        .dns
        .iter()
        .filter_map(|address| {
            if ctx.cancelled() {
                return None;
            }
            if require_ipv4 && !address.is_ipv4() {
                return None;
            }
            let mut config = ResolverConfig::new();
            config.add_name_server(NameServerConfig {
                socket_addr: *address,
                protocol: Protocol::Udp,
                tls_dns_name: None,
                trust_negative_responses: false,
                bind_addr: query_binding.map(|b| SocketAddr::new(b.source.into(), 0)),
            });
            info!(
                "Use DNS: {}:{}{}",
                address.ip(),
                address.port(),
                if query_binding.is_none() && reject_fake_ip {
                    " (unbound fallback)"
                } else {
                    ""
                }
            );
            // Drive the resolver on this owner thread; dropping the runtime
            // cancels the DNS tasks, with no detached blocking resolver thread.
            let lookup = runtime.block_on(async {
                let mut opts = ResolverOpts::default();
                if require_ipv4 {
                    opts.ip_strategy = LookupIpStrategy::Ipv4Only;
                }
                let server_budget = if query_binding.is_some() {
                    opts.timeout = Duration::from_millis(1200);
                    opts.attempts = 1;
                    Duration::from_millis(1200)
                } else {
                    opts.timeout = Duration::from_secs(3);
                    opts.attempts = 2;
                    Duration::from_secs(4)
                };
                let resolver = AsyncResolver::new(
                    config,
                    opts,
                    GenericConnector::new(DnsRuntime {
                        handle: TokioHandle::default(),
                        binding: query_binding,
                    }),
                );
                let query = resolver.lookup_ip(&settings.host);
                tokio::pin!(query);
                let deadline = Instant::now() + server_budget;
                loop {
                    if ctx.cancelled() || Instant::now() >= deadline {
                        return None;
                    }
                    let step = deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(200));
                    if let Ok(result) = tokio::time::timeout(step, &mut query).await {
                        return result.ok();
                    }
                }
            })?;
            if let Some(ip) = pick_resolved_ip(lookup.iter(), require_ipv4, reject_fake_ip) {
                Some((ip, *address))
            } else {
                error!("No usable addresses returned!");
                None
            }
        })
        .next()
}

pub(crate) fn resolve_dns(
    settings: &Settings,
    binding: Option<TransportBinding>,
    ctx: &Context,
) -> Option<(IpAddr, SocketAddr)> {
    let require_ipv4 = binding.is_some();
    if let Ok(literal) = settings.host.parse::<IpAddr>() {
        if !require_ipv4 || literal.is_ipv4() {
            let dns = settings
                .dns
                .iter()
                .copied()
                .find(|a| !require_ipv4 || a.is_ipv4())
                .unwrap_or_else(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 53));
            info!("Resolve result:");
            info!("IP: {} (literal)", literal);
            return Some((literal, dns));
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    info!("DNS resolving...");
    let r = resolve_with_policy(
        binding,
        || ctx.cancelled(),
        |query_binding, reject_fake_ip| {
            query_dns_servers(
                &runtime,
                settings,
                query_binding,
                require_ipv4,
                reject_fake_ip,
                ctx,
            )
        },
    );
    info!("Resolve result:");
    if let Some(r1) = r {
        info!("IP: {}", &r1.0);
    } else {
        error!("Resolve failed.");
    }
    r
}

pub(crate) fn socket_bind(
    ip: IpAddr,
    binding: Option<TransportBinding>,
    ctx: &Context,
) -> Option<UdpSocket> {
    socket_bind_at(
        SocketAddr::new(ip, 61440),
        36144,
        binding,
        ctx,
        configure_interface,
    )
}

fn socket_bind_at(
    address: SocketAddr,
    port: u16,
    binding: Option<TransportBinding>,
    ctx: &Context,
    configure: impl Fn(&UdpSocket, u32) -> io::Result<()>,
) -> Option<UdpSocket> {
    bind_attempts(
        address,
        port,
        binding,
        || ctx.cancelled(),
        |addr| UdpSocket::bind(addr),
        configure,
        |socket, peer| socket.connect(peer),
        |socket| Some(socket.local_addr().ok()?.ip()),
        |ms| ctx.wait(Duration::from_millis(ms)),
    )
}

fn bind_attempts<S>(
    address: SocketAddr,
    mut port: u16,
    binding: Option<TransportBinding>,
    cancelled: impl Fn() -> bool,
    bind: impl Fn(SocketAddr) -> io::Result<S>,
    configure: impl Fn(&S, u32) -> io::Result<()>,
    connect: impl Fn(&S, SocketAddr) -> io::Result<()>,
    source_of: impl Fn(&S) -> Option<IpAddr>,
    mut wait: impl FnMut(u64) -> bool,
) -> Option<S> {
    let mut route_wait_attempts = 0;
    const MAX_ROUTE_WAITS: u32 = 3;
    let source = binding.map_or(Ipv4Addr::UNSPECIFIED, |binding| binding.source);
    if binding.is_some() && !address.is_ipv4() {
        return None;
    }

    loop {
        if cancelled() {
            return None;
        }
        match bind(SocketAddr::new(IpAddr::V4(source), port)) {
            Ok(socket) => {
                if let Some(binding) = binding {
                    if let Err(e) = configure(&socket, binding.index) {
                        error!("UDP interface selection failed: {:?}", e.raw_os_error());
                        return None;
                    }
                }
                match connect(&socket, address) {
                    Ok(()) => {
                        if cancelled()
                            || (binding.is_some() && source_of(&socket)? != IpAddr::V4(source))
                        {
                            return None;
                        }
                        return Some(socket);
                    }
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
                                if wait(500 * route_wait_attempts as u64) {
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
                        error!("UDP connect failed: {:?}", e.raw_os_error());
                        return None;
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::AddrInUse && port != 0 => {}
            Err(e) => {
                error!("UDP bind failed: {:?}", e.raw_os_error());
                return None;
            }
        }
        if port >= 36144 + 1000 {
            return None;
        }
        port += 1;
    }
}

#[cfg(test)]
#[test]
fn round3_loopback_transport_uses_selected_source() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let ctx = Context::detached();
    let source = "127.0.0.2".parse().unwrap();
    let binding = TransportBinding { source, index: 42 };
    let configured = std::cell::Cell::new(0);
    let socket = socket_bind_at(
        peer.local_addr().unwrap(),
        0,
        Some(binding),
        &ctx,
        |_, index| {
            assert_eq!(index, 42);
            configured.set(configured.get() + 1);
            Ok(())
        },
    );
    if let Some(socket) = socket {
        assert_eq!(socket.local_addr().unwrap().ip(), IpAddr::V4(source));
        assert_eq!(configured.get(), 1);
    } else {
        let error = UdpSocket::bind(SocketAddr::new(source.into(), 0)).unwrap_err();
        println!("Loopback alias unavailable: {:?}", error.raw_os_error());
        assert_eq!(error.kind(), io::ErrorKind::AddrNotAvailable);
        assert_eq!(configured.get(), 0);
    }
    let binding = TransportBinding {
        source: Ipv4Addr::LOCALHOST,
        ..binding
    };
    let socket = socket_bind_at(
        peer.local_addr().unwrap(),
        0,
        Some(binding),
        &ctx,
        |_, _| Ok(()),
    )
    .unwrap();
    assert_eq!(
        socket.local_addr().unwrap().ip(),
        IpAddr::V4(binding.source)
    );
    assert!(
        socket_bind_at(
            peer.local_addr().unwrap(),
            0,
            Some(binding),
            &ctx,
            |_, _| Err(io::ErrorKind::AddrNotAvailable.into())
        )
        .is_none()
    );
}

#[test]
fn round3_interface_option_network_order_and_no_fallback() {
    let index = 0x12345678;
    checked_interface_option(
        index,
        |value| {
            assert_eq!(value.to_ne_bytes(), [0x12, 0x34, 0x56, 0x78]);
            Ok(())
        },
        || Ok(index),
    )
    .unwrap();
    assert!(checked_interface_option(index, |_| Ok(()), || Ok(1u32)).is_err());
    assert!(
        checked_interface_option(
            index,
            |_| Err(io::ErrorKind::AddrNotAvailable.into()),
            || panic!("failed set must stop")
        )
        .is_err()
    );
    assert!(
        checked_interface_option(0, |_| panic!("invalid index"), || panic!("invalid index"))
            .is_err()
    );
}

#[test]
fn round3_dns_provider_overrides_resolvers_wildcard_and_does_not_fallback() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    let remote = peer.local_addr().unwrap();
    let local = "0.0.0.0:0".parse().unwrap();
    let binding = TransportBinding {
        source: Ipv4Addr::LOCALHOST,
        index: 42,
    };
    let socket = dns_udp_socket(local, remote, binding, |_, index| {
        assert_eq!(index, 42);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        socket.local_addr().unwrap().ip(),
        IpAddr::V4(binding.source)
    );
    assert!(
        dns_udp_socket(local, remote, binding, |_, _| Err(
            io::ErrorKind::AddrNotAvailable.into()
        ))
        .is_err()
    );
    assert!(
        dns_udp_socket(local, "[::1]:53".parse().unwrap(), binding, |_, _| panic!(
            "wrong family"
        ))
        .is_err()
    );
    assert!(
        dns_udp_socket(
            "127.0.0.2:0".parse().unwrap(),
            remote,
            binding,
            |_, _| panic!("wrong address")
        )
        .is_err()
    );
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

#[cfg(all(test, windows))]
#[test]
fn round4_windows_unicast_loopback_factories() {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::{
        NetworkManagement::{IpHelper::*, Ndis::NET_LUID_LH},
        Networking::WinSock::*,
    };
    let mut index = 0;
    let mut luid: NET_LUID_LH = unsafe { std::mem::zeroed() };
    unsafe {
        assert_eq!(
            GetBestInterface(u32::from_ne_bytes([127, 0, 0, 1]), &mut index),
            0
        );
        assert_ne!(index, 0);
        assert_eq!(ConvertInterfaceIndexToLuid(index, &mut luid), 0);
        assert_eq!((luid.Value >> 48) as u32, IF_TYPE_SOFTWARE_LOOPBACK);
    }
    let peer = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let remote = peer.local_addr().unwrap();
    let mut failures = 0;
    for source in [Ipv4Addr::LOCALHOST, Ipv4Addr::new(127, 0, 0, 2)] {
        let local = SocketAddr::new(source.into(), 0);
        let raw = UdpSocket::bind(local).unwrap();
        let input = index.to_be_bytes();
        assert_eq!(
            unsafe {
                setsockopt(
                    raw.as_raw_socket() as _,
                    IPPROTO_IP,
                    IP_UNICAST_IF,
                    input.as_ptr(),
                    4,
                )
            },
            0
        );
        let check = |label: &str, s: &UdpSocket| {
            let mut bytes = [0u8; 4];
            let mut len = 4;
            assert_eq!(
                unsafe {
                    getsockopt(
                        s.as_raw_socket() as _,
                        IPPROTO_IP,
                        IP_UNICAST_IF,
                        bytes.as_mut_ptr(),
                        &mut len,
                    )
                },
                0
            );
            let actual = s.local_addr().unwrap();
            println!(
                "W01 {label} index={index} set={input:?} get={bytes:?} len={len} local={actual}"
            );
            assert_eq!((len, u32::from_ne_bytes(bytes)), (4, index));
            assert_eq!(actual.ip(), IpAddr::V4(source));
            assert_ne!(actual.port(), 0);
        };
        check("control", &raw);
        raw.connect(remote).unwrap();
        check("connected", &raw);
        let helper = UdpSocket::bind(local).unwrap();
        let binding = TransportBinding { index, source };
        let result = configure_interface(&helper, index);
        let dns = dns_udp_socket(local, remote, binding, configure_interface);
        let session = socket_bind_at(
            remote,
            0,
            Some(binding),
            &Context::detached(),
            configure_interface,
        );
        println!("helper={result:?} dns={dns:?} session={session:?}");
        if result.is_ok() {
            check("helper", &helper)
        } else {
            failures += 1;
        }
        if let Ok(s) = dns {
            check("dns", &s)
        } else {
            failures += 1;
        }
        if let Some(s) = session {
            check("session", &s)
        } else {
            failures += 1;
        }
    }
    assert_eq!(failures, 0);
}

#[test]
fn round4_asymmetric_index_and_errors() {
    for size in [-1, 0, 3, 5, 8] {
        assert_eq!(
            interface_readback(0x12345678, size).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
    assert_eq!(interface_readback(0x12345678, 4).unwrap(), 0x12345678);
    let e = checked_interface_option(
        42,
        |_| Err(io::Error::from_raw_os_error(10013)),
        || panic!("unexpected get"),
    )
    .unwrap_err();
    assert_eq!(e.raw_os_error(), Some(10013));
    let index = 0x12345678;
    checked_interface_option(
        index,
        |x| {
            assert_eq!(x.to_ne_bytes(), [0x12, 0x34, 0x56, 0x78]);
            Ok(())
        },
        || Ok(index),
    )
    .unwrap();
    for wrong in [0, index.swap_bytes(), index + 1] {
        assert!(checked_interface_option(index, |_| Ok(()), || Ok(wrong)).is_err());
    }
    let err = checked_interface_option(
        index,
        |_| Ok(()),
        || Err(io::Error::from_raw_os_error(10022)),
    )
    .unwrap_err();
    assert_eq!(err.raw_os_error(), Some(10022));
}

#[test]
fn round4_port_and_route_limits() {
    use std::cell::RefCell;
    for mode in [
        "busy",
        "last",
        "noaddr",
        "denied",
        "10051",
        "10065",
        "cancel",
        "cancelled",
        "stale",
    ] {
        let ports = RefCell::new(Vec::new());
        let mut waits = vec![];
        let binding = TransportBinding {
            source: Ipv4Addr::LOCALHOST,
            index: 73,
        };
        let result = bind_attempts(
            "127.0.0.1:1".parse().unwrap(),
            36144,
            Some(binding),
            || mode == "cancelled",
            |addr| {
                assert_eq!(addr.ip(), IpAddr::V4(binding.source));
                ports.borrow_mut().push(addr.port());
                match mode {
                    "busy" => Err(io::ErrorKind::AddrInUse.into()),
                    "last" if addr.port() != 37144 => Err(io::ErrorKind::AddrInUse.into()),
                    "noaddr" => Err(io::ErrorKind::AddrNotAvailable.into()),
                    _ => Ok(addr.port()),
                }
            },
            |_, index| {
                assert_eq!(index, 73);
                if mode == "denied" {
                    Err(io::ErrorKind::PermissionDenied.into())
                } else {
                    Ok(())
                }
            },
            |_, _| match mode {
                "denied" => panic!("connect after failed selection"),
                "10051" | "10065" => Err(io::Error::from_raw_os_error(mode.parse().unwrap())),
                "cancel" => Err(io::Error::from_raw_os_error(10051)),
                _ => Ok(()),
            },
            |_| {
                Some(if mode == "stale" {
                    Ipv4Addr::UNSPECIFIED.into()
                } else {
                    binding.source.into()
                })
            },
            |ms| {
                waits.push(ms);
                mode == "cancel"
            },
        );
        let ports = ports.into_inner();
        println!(
            "W05 {mode} attempts={} first={:?} last={:?} waits={waits:?}",
            ports.len(),
            ports.first(),
            ports.last()
        );
        assert_eq!(result, (mode == "last").then_some(37144));
        match mode {
            "busy" | "last" => assert_eq!(ports, (36144..=37144).collect::<Vec<_>>()),
            "10051" | "10065" => {
                assert_eq!(ports, [36144; 4]);
                assert_eq!(waits, [500, 1000, 1500]);
            }
            "cancelled" => assert!(ports.is_empty()),
            _ => assert_eq!(ports, [36144]),
        }
        if mode == "cancel" {
            assert_eq!(waits, [500]);
        }
    }
}

#[test]
fn round4_dns_transport_contract() {
    let binding = TransportBinding {
        source: Ipv4Addr::LOCALHOST,
        index: 73,
    };
    for remote in ["127.0.0.1:1", "127.0.0.2:2"] {
        let remote = remote.parse().unwrap();
        let mut calls = vec![];
        prepare_tcp(
            remote,
            binding,
            |idx| {
                calls.push(idx);
                Ok(())
            },
            |addr| {
                assert_eq!(addr, SocketAddr::new(binding.source.into(), 0));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(calls, [73]);
        assert!(
            prepare_tcp(
                remote,
                binding,
                |_| Err(io::ErrorKind::PermissionDenied.into()),
                |_| panic!("fallback")
            )
            .is_err()
        );
        assert!(dns_source("[::]:0".parse().unwrap(), remote, binding).is_err());
        assert_eq!(
            dns_source("0.0.0.0:12345".parse().unwrap(), remote, binding).unwrap(),
            "127.0.0.1:12345".parse().unwrap()
        );
    }
    assert!(
        prepare_tcp(
            "[::1]:1".parse().unwrap(),
            binding,
            |_| panic!("wrong family"),
            |_| panic!()
        )
        .is_err()
    );
}

#[test]
fn bound_dns_falls_back_to_unbound_without_accepting_fake_ip() {
    let binding = TransportBinding {
        source: Ipv4Addr::new(125, 216, 249, 80),
        index: 18,
    };
    let dns: SocketAddr = "202.38.193.33:53".parse().unwrap();
    let real_ip: IpAddr = "202.38.210.131".parse().unwrap();

    // 1. When bound DNS succeeds, unbound fallback is never called.
    let mut calls = Vec::new();
    let ok = resolve_with_policy(
        Some(binding),
        || false,
        |b, reject_fake| {
            calls.push((b, reject_fake));
            Some((real_ip, dns))
        },
    );
    assert_eq!(ok, Some((real_ip, dns)));
    assert_eq!(calls, vec![(Some(binding), false)]);

    // 2. When bound DNS fails (e.g. TUN/WFP blocks port 53 on physical NIC),
    //    falls back to unbound DNS with FakeIP rejection enabled.
    let mut calls = Vec::new();
    let fallback = resolve_with_policy(
        Some(binding),
        || false,
        |b, reject_fake| {
            calls.push((b, reject_fake));
            if b.is_some() {
                None
            } else {
                Some((real_ip, dns))
            }
        },
    );
    assert_eq!(fallback, Some((real_ip, dns)));
    assert_eq!(calls, vec![(Some(binding), false), (None, true)]);

    // 3. Cancellation suppresses unbound fallback.
    let cancelled = std::cell::Cell::new(false);
    let mut calls = Vec::new();
    let stopped = resolve_with_policy(
        Some(binding),
        || cancelled.get(),
        |b, reject_fake| {
            calls.push((b, reject_fake));
            cancelled.set(true);
            None
        },
    );
    assert_eq!(stopped, None);
    assert_eq!(calls, vec![(Some(binding), false)]);

    // 4. FakeIP (198.18.0.0/15) is filtered out on unbound fallback while real IPs pass.
    assert!(is_fake_ip("198.18.0.1".parse().unwrap()));
    assert!(is_fake_ip("198.19.255.254".parse().unwrap()));
    assert!(!is_fake_ip("198.17.255.254".parse().unwrap()));
    assert!(!is_fake_ip("198.20.0.1".parse().unwrap()));
    assert!(!is_fake_ip(real_ip));
    assert_eq!(
        pick_resolved_ip(
            [
                "198.18.0.42".parse().unwrap(),
                "::1".parse().unwrap(),
                real_ip,
            ],
            true,
            true,
        ),
        Some(real_ip)
    );
    assert_eq!(
        pick_resolved_ip(["198.18.0.42".parse().unwrap()], true, true),
        None
    );
}
