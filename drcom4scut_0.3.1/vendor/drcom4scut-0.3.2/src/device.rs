#[cfg(windows)]
use crate::npcap::interfaces;
use ipnetwork::IpNetwork;
use pnet_base::MacAddr;
#[cfg(not(windows))]
use pnet_datalink::{
    Channel, Config, DataLinkReceiver, DataLinkSender, NetworkInterface, channel, interfaces,
};
use std::io::{Error, ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
#[derive(Clone)]
pub struct NetworkInterface {
    pub name: String,
    pub index: u32,
    pub mac: Option<MacAddr>,
    pub ips: Vec<IpNetwork>,
    pub is_up: bool,
    pub has_gateway: bool,
}

#[cfg(windows)]
pub trait DataLinkSender: Send {
    fn build_and_send(
        &mut self,
        count: usize,
        size: usize,
        fill: &mut dyn FnMut(&mut [u8]),
    ) -> Option<Result<()>>;
    fn send_to(&mut self, packet: &[u8], dst: Option<NetworkInterface>) -> Option<Result<()>>;
}

#[cfg(windows)]
pub trait DataLinkReceiver: Send {
    fn next(&mut self) -> Result<&[u8]>;
}

#[cfg(windows)]
pub type CaptureChannel = (
    Box<dyn DataLinkSender>,
    Box<dyn DataLinkReceiver>,
    Arc<dyn Fn() + Send + Sync>,
);

pub struct Device {
    pub mac: MacAddr,
    pub ip_net: IpNetwork,
    interface_name: String,
    interface_index: u32,
    sender: Mutex<Box<dyn DataLinkSender>>,
    receiver: Mutex<Box<dyn DataLinkReceiver>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// The IP Helper AdapterName and Packet's NPF name represent the same GUID.
/// Strip only the documented prefix and optional paired braces, never a suffix.
pub fn adapter_identity_matches(a: &str, b: &str) -> bool {
    fn normalize(name: &str) -> String {
        let name = name.to_ascii_lowercase();
        let id = name.strip_prefix(r"\device\npf_").unwrap_or(&name);
        id.strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or(id)
            .to_owned()
    }
    !a.is_empty() && !b.is_empty() && normalize(a) == normalize(b)
}

#[derive(Clone, Debug)]
pub(crate) enum AdapterChoice {    Configured,
    Selected(String),
    UniqueMac,
}

/// Runtime-only binding, derived from the device actually opened for this
/// generation. The system index is deliberately not a saved adapter ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TransportBinding {
    pub source: Ipv4Addr,
    pub index: u32,
}

pub(crate) fn selected_interface(
    interfaces: Vec<NetworkInterface>,
    choice: &AdapterChoice,
    mac: Option<MacAddr>,
) -> Result<NetworkInterface> {
    let mut matches = interfaces.into_iter().filter(|adapter| match choice {
        AdapterChoice::Selected(id) => adapter_identity_matches(id, &adapter.name),
        AdapterChoice::UniqueMac => mac.is_some() && adapter.mac == mac,
        AdapterChoice::Configured => false,
    });
    let first = matches
        .next()
        .ok_or_else(|| Error::new(ErrorKind::AddrNotAvailable, "Selected adapter unavailable"))?;
    if matches.next().is_some() {
        return Err(Error::new(
            ErrorKind::AddrNotAvailable,
            "Selected adapter is ambiguous",
        ));
    }
    Ok(first)
}

#[cfg(windows)]
fn preferred_auto_interface(interfaces: Vec<NetworkInterface>) -> Option<NetworkInterface> {
    let mut candidates: Vec<_> = interfaces.into_iter().filter(|adapter| adapter.is_up && adapter.ips.iter().any(|ip| matches!(ip.ip(), IpAddr::V4(address) if !address.is_unspecified() && !address.is_link_local() && !address.is_loopback()))).collect();
    candidates.sort_by(|a, b| {
        b.has_gateway
            .cmp(&a.has_gateway)
            .then_with(|| a.name.cmp(&b.name))
    });
    candidates.into_iter().next()
}

#[inline]
fn filter_interface<P: FnMut(&NetworkInterface) -> bool>(f: P) -> Option<NetworkInterface> {
    interfaces().into_iter().find(f)
}

fn is_global_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    !(a == 0
        || ip.is_private()
        || (a == 100 && (b & 0b1100_0000) == 0b0100_0000)
        || ip.is_loopback()
        || ip.is_link_local()
        || (a == 192 && b == 0 && c == 0 && d != 9 && d != 10)
        || ip.is_documentation()
        || (a == 198 && (b & 0xfe) == 18)
        || (a & 240) == 240
        || ip.is_broadcast())
}

fn is_global_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    let is_multicast = (s[0] & 0xff00) == 0xff00;
    let is_unicast_link_local = (s[0] & 0xffc0) == 0xfe80;
    let is_unique_local = (s[0] & 0xfe00) == 0xfc00;
    let is_documentation = (s[0] == 0x2001 && s[1] == 0x0db8) || s[0] == 0x3fff;
    let is_ipv4_mapped = s[0..5] == [0, 0, 0, 0, 0] && s[5] == 0xffff;
    let is_discard = s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0;
    let is_benchmarking = s[0] == 0x2001 && s[1] == 0x0002 && s[2] == 0;
    let is_ietf_non_global = s[0] == 0x2001
        && s[1] < 0x0200
        && !(s[1] == 0x0001 && s[2..7] == [0, 0, 0, 0, 0] && matches!(s[7], 1 | 2))
        && s[1] != 0x0003
        && !(s[1] == 0x0004 && s[2] == 0x0112)
        && !(0x0020..=0x003f).contains(&s[1]);
    let is_nat64_local = s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001;
    !(ip.is_unspecified()
        || ip.is_loopback()
        || is_ipv4_mapped
        || is_discard
        || is_nat64_local
        || is_ietf_non_global
        || is_benchmarking
        || is_documentation
        || is_unique_local
        || is_unicast_link_local
        || (is_multicast && (s[0] & 0x000f) != 0x000e))
}

fn is_global_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_global_v4(v4),
        IpAddr::V6(v6) => is_global_v6(v6),
    }
}

fn get_first_valid_ip(e: &NetworkInterface) -> Option<&IpNetwork> {
    e.ips
        .iter()
        .find(|&ip_net| ip_net.prefix() != 0 && is_global_ip(ip_net.ip()))
}

pub fn get_all_interfaces() -> Vec<NetworkInterface> {
    let mut all_interfaces = interfaces();
    all_interfaces.sort_by(|a, b| a.index.cmp(&b.index));
    all_interfaces
}

pub fn get_device(mac: Option<MacAddr>, ip: Option<IpAddr>) -> Result<Device> {
    if let Some(m) = mac {
        return Device::from_mac(m, ip);
    }
    if let Some(ip) = ip {
        return Device::from_ip(ip);
    }
    Device::default()
}

impl Device {
    #[cfg(all(windows, feature = "offline-tests"))]
    pub(crate) fn from_test_channel(
        interface: NetworkInterface,
        ip_net: IpNetwork,
        (tx, rx, wake): CaptureChannel,
    ) -> Self {
        Self {
            mac: interface.mac.unwrap(),
            ip_net,
            interface_name: interface.name,
            interface_index: interface.index,
            sender: Mutex::new(tx),
            receiver: Mutex::new(rx),
            wake,
        }
    }

    pub(crate) fn from_selected_interface(
        interface: NetworkInterface,
        ip: Option<IpAddr>,
    ) -> Result<Device> {
        #[cfg(windows)]
        let up = interface.is_up;
        #[cfg(not(windows))]
        let up = interface.is_up();
        if !up {
            return Err(Error::new(
                ErrorKind::AddrNotAvailable,
                "Selected adapter is down",
            ));
        }
        if let Some(ip) = ip {
            let ip_net = interface
                .ips
                .iter()
                .find(|net| net.ip() == ip)
                .copied()
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::AddrNotAvailable,
                        "Configured address is not assigned to the selected adapter",
                    )
                })?;
            Self::with_ip_net(interface, ip_net)
        } else {
            Self::new(interface)
        }
    }

    pub(crate) fn matches_interface(&self, adapter: &NetworkInterface) -> bool {
        #[cfg(windows)]
        let up = adapter.is_up;
        #[cfg(not(windows))]
        let up = adapter.is_up();
        up && adapter_identity_matches(&self.interface_name, &adapter.name)
            && adapter.index == self.interface_index
            && adapter.mac == Some(self.mac)
            && adapter.ips.contains(&self.ip_net)
    }

    pub(crate) fn transport_binding(
        &self,
        choice: &AdapterChoice,
    ) -> Result<Option<TransportBinding>> {
        if matches!(choice, AdapterChoice::Configured) {
            return Ok(None);
        }
        match self.ip_net.ip() {
            IpAddr::V4(source) if !source.is_unspecified() && self.interface_index != 0 => {
                Ok(Some(TransportBinding {
                    source,
                    index: self.interface_index,
                }))
            }
            _ => Err(Error::new(
                ErrorKind::AddrNotAvailable,
                "Selected adapter transport unavailable",
            )),
        }
    }
    pub fn from_mac(mac: MacAddr, ip: Option<IpAddr>) -> Result<Device> {
        let interface = filter_interface(|e| match e.mac {
            Some(ref m) => *m == mac,
            None => false,
        });
        match interface {
            Some(interface) => {
                #[cfg(windows)]
                if !interface.is_up {
                    return Err(Error::new(
                        ErrorKind::AddrNotAvailable,
                        "Selected adapter is down",
                    ));
                }
                match ip {
                    Some(ip) => {
                        let ip_net = interface
                            .ips
                            .iter()
                            .find(|i| i.ip() == ip)
                            .copied()
                            .ok_or_else(|| {
                                Error::new(
                                    ErrorKind::AddrNotAvailable,
                                    "Configured address is not assigned to the selected adapter",
                                )
                            })?;
                        Device::with_ip_net(interface, ip_net)
                    }
                    None => Device::new(interface),
                }
            }
            None => Err(Error::new(
                ErrorKind::NotFound,
                format!("Can't get interface which MAC address is {mac}."),
            )),
        }
    }

    pub fn from_ip(ip: IpAddr) -> Result<Device> {
        let mut ip_net = IpNetwork::new(IpAddr::from(Ipv4Addr::new(0, 0, 0, 0)), 0).unwrap();
        let interface = filter_interface(|e| {
            for i in &e.ips {
                if i.ip() == ip {
                    ip_net = *i;
                    return true;
                }
            }
            false
        });
        match interface {
            Some(interface) => Device::with_ip_net(interface, ip_net),
            None => Err(Error::new(
                ErrorKind::NotFound,
                format!("Can't get interface which IP address is {ip}."),
            )),
        }
    }

    pub fn new(interface: NetworkInterface) -> Result<Device> {
        let ip = if let Some(ip) = get_first_valid_ip(&interface) {
            ip.to_owned()
        } else if let Some(ip) = interface.ips.iter().find(|ip| matches!(ip.ip(), IpAddr::V4(address) if !address.is_unspecified() && !address.is_link_local() && !address.is_loopback())) {
            ip.to_owned()
        } else {
            return Err(Error::new(ErrorKind::AddrNotAvailable, "No usable IPv4 address on selected adapter"));
        };
        Device::with_ip_net(interface, ip)
    }

    pub fn with_ip_net(interface: NetworkInterface, ip_net: IpNetwork) -> Result<Device> {
        if interface.mac.is_none() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!(
                    "The interface {} has not a valid MAC address.",
                    interface.name
                ),
            ));
        }
        #[cfg(windows)]
        let (tx, rx, wake) = crate::npcap::open_channel(&interface, interface.mac.unwrap())?;
        #[cfg(not(windows))]
        let (tx, rx, wake): (_, _, Arc<dyn Fn() + Send + Sync>) = match channel(
            &interface,
            Config {
                read_timeout: Some(std::time::Duration::from_millis(250)),
                ..Config::default()
            },
        )? {
            Channel::Ethernet(tx, rx) => (tx, rx, Arc::new(|| {})),
            _ => return Err(Error::other("Unknown channel type")),
        };
        Ok(Device {
            sender: Mutex::new(tx),
            receiver: Mutex::new(rx),
            wake,
            mac: interface.mac.unwrap(),
            ip_net,
            interface_name: interface.name,
            interface_index: interface.index,
        })
    }

    pub fn default() -> Result<Device> {
        let all_interfaces = get_all_interfaces();
        #[cfg(windows)]
        {
            return preferred_auto_interface(all_interfaces)
                .ok_or_else(|| Error::new(ErrorKind::AddrNotAvailable, "No usable adapter"))
                .and_then(Device::new);
        }
        #[cfg(not(windows))]
        {
            for e in &all_interfaces {
                if let Some(ip_net) = get_first_valid_ip(e) {
                    return Device::with_ip_net(e.to_owned(), ip_net.to_owned());
                }
            }
            if let Some(e) = all_interfaces.first() {
                Device::new(e.to_owned())
            } else {
                Err(Error::new(
                    ErrorKind::NotFound,
                    "Can't get the default interface.",
                ))
            }
        }
    }

    pub fn send(&self, data: Vec<u8>) -> Result<()> {
        let mut sender = self.sender.lock().unwrap_or_else(|e| e.into_inner());
        let mut attempts = 0;
        const MAX_ATTEMPTS: u32 = 100;
        loop {
            if let Some(r) = sender.send_to(&data[..], None) {
                return r;
            }
            attempts += 1;
            if attempts >= MAX_ATTEMPTS {
                return Err(Error::new(
                    ErrorKind::TimedOut,
                    format!("Send buffer busy after {} attempts", MAX_ATTEMPTS),
                ));
            }
            std::thread::sleep(std::time::Duration::from_micros(100));
        }
    }

    pub fn receive_eapol(&self) -> Result<Option<Vec<u8>>> {
        receive_eapol_frame(
            self.receiver
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut(),
        )
    }

    /// Wake a receive thread that is waiting on the kernel read event.
    pub fn wake_receiver(&self) {
        (self.wake)();
    }
}

// Match the existing EAP loop's outer Ethernet type gate before copying the frame.
// Read exactly once so the caller keeps checking stop and quit on ordinary traffic.
fn receive_eapol_frame(receiver: &mut dyn DataLinkReceiver) -> Result<Option<Vec<u8>>> {
    let frame = match receiver.next() {
        Ok(frame) => frame,
        Err(err) if err.kind() == ErrorKind::Interrupted => return Ok(None),
        Err(err) => return Err(err),
    };
    Ok((frame.get(12..14) == Some(&[0x88, 0x8e])).then(|| frame.to_vec()))
}

#[cfg(test)]
mod receive_tests {
    use super::*;
    use std::collections::VecDeque;

    #[cfg(windows)]
    #[test]
    fn selected_adapter_and_auto_selection_use_exact_identity() {
        let mac = MacAddr(2, 0, 0, 0, 0, 1);
        let a = NetworkInterface {
            name: r"\Device\NPF_{aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa}".into(),
            index: 1,
            mac: Some(mac),
            ips: vec!["10.0.0.1/24".parse().unwrap()],
            is_up: true,
            has_gateway: false,
        };
        let mut b = a.clone();
        b.name = r"\Device\NPF_{bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb}".into();
        b.index = 2;
        b.has_gateway = true;
        let choice = AdapterChoice::Selected("BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB".into());
        for inventory in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
            assert_eq!(
                selected_interface(inventory.clone(), &choice, Some(mac))
                    .unwrap()
                    .name,
                b.name
            );
            assert_eq!(
                preferred_auto_interface(inventory.clone()).unwrap().name,
                b.name
            );
            assert!(selected_interface(inventory, &AdapterChoice::UniqueMac, Some(mac)).is_err());
        }
        assert!(selected_interface(vec![a.clone()], &choice, Some(mac)).is_err());
        assert_eq!(
            selected_interface(vec![a.clone()], &AdapterChoice::UniqueMac, Some(mac))
                .unwrap()
                .name,
            a.name
        );
        assert!(Device::from_selected_interface(b, Some("10.0.0.99".parse().unwrap())).is_err());
        assert!(!adapter_identity_matches(
            "{aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa}",
            r"\Device\VPN_{aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa}"
        ));
    }

    #[derive(Default)]
    struct Receiver {
        frames: VecDeque<Result<Vec<u8>>>,
        current: Vec<u8>,
        calls: usize,
    }

    impl DataLinkReceiver for Receiver {
        fn next(&mut self) -> Result<&[u8]> {
            self.calls += 1;
            self.current = self
                .frames
                .pop_front()
                .expect("one next call per iteration")?;
            Ok(&self.current)
        }
    }

    #[test]
    fn skips_runt_ordinary_and_vlan_frames_without_draining() {
        let mut receiver = Receiver::default();
        receiver.frames.extend((0..14).map(|n| Ok(vec![0x88; n])));
        let mut ordinary = vec![0; 18];
        ordinary[12..14].copy_from_slice(&[0x08, 0x00]);
        receiver.frames.push_back(Ok(ordinary));
        let mut vlan = vec![0; 18];
        vlan[12..14].copy_from_slice(&[0x81, 0x00]);
        vlan[16..18].copy_from_slice(&[0x88, 0x8e]);
        receiver.frames.push_back(Ok(vlan));
        for calls in 1..=16 {
            assert_eq!(receive_eapol_frame(&mut receiver).unwrap(), None);
            assert_eq!(receiver.calls, calls);
        }
    }

    #[test]
    fn forwards_raw_outer_eapol_and_preserves_driver_errors() {
        let mut receiver = Receiver::default();
        let mut eapol = vec![0x5a; 64];
        eapol[12..14].copy_from_slice(&[0x88, 0x8e]);
        // Even a frame with no EAPOL payload must reach the original length checks.
        receiver.frames.push_back(Ok(eapol[..14].to_vec()));
        receiver.frames.push_back(Ok(eapol.clone()));
        receiver
            .frames
            .push_back(Err(Error::new(ErrorKind::TimedOut, "read timeout")));
        assert_eq!(
            receive_eapol_frame(&mut receiver).unwrap().unwrap(),
            eapol[..14]
        );
        assert_eq!(receive_eapol_frame(&mut receiver).unwrap(), Some(eapol));
        let err = receive_eapol_frame(&mut receiver).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::TimedOut);
        assert_eq!(err.to_string(), "read timeout");
        assert_eq!(receiver.calls, 3);
    }

    #[test]
    fn interrupted_wake_returns_no_frame_without_error() {
        let mut receiver = Receiver::default();
        receiver
            .frames
            .push_back(Err(Error::new(ErrorKind::Interrupted, "wake")));
        assert_eq!(receive_eapol_frame(&mut receiver).unwrap(), None);
        assert_eq!(receiver.calls, 1);
    }

    #[test]
    fn is_global_ip_matches_rfc6890_global_rules() {
        for addr in [
            "202.38.210.131",
            "110.65.1.1",
            "192.0.0.9",
            "192.0.0.10",
            "2001:4860:4860::8888",
            "2001:1::1",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_global_ip(ip), "expected global: {addr}");
        }
        for addr in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "172.16.0.1",
            "192.0.0.1",
            "192.0.2.1",
            "192.168.1.1",
            "198.18.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "2001:db8::1",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(!is_global_ip(ip), "expected non-global: {addr}");
        }
    }
}

#[test]
#[ignore]
fn test_device() {
    println!("{:?}", Device::default().unwrap().mac);
    assert!(Device::from_mac(MacAddr::new(0, 0, 0, 0, 0, 0), None).is_err());
    println!(
        "{:?}",
        Device::from_ip(IpAddr::from([125, 217, 254, 225]))
            .unwrap()
            .mac
    );
}
