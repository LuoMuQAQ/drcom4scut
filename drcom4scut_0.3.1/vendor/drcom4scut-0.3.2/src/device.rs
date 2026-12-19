#[cfg(windows)]
use crate::npcap::interfaces;
use ipnetwork::IpNetwork;
use pnet_base::MacAddr;
#[cfg(not(windows))]
use pnet_datalink::{
    Channel, Config, DataLinkReceiver, DataLinkSender, NetworkInterface, channel, interfaces,
};
use std::io::{Error, ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
#[derive(Clone)]
pub struct NetworkInterface {
    pub name: String,
    pub index: u32,
    pub mac: Option<MacAddr>,
    pub ips: Vec<IpNetwork>,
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
    sender: Mutex<Box<dyn DataLinkSender>>,
    receiver: Mutex<Box<dyn DataLinkReceiver>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

#[inline]
fn filter_interface<P: FnMut(&NetworkInterface) -> bool>(f: P) -> Option<NetworkInterface> {
    interfaces().into_iter().find(f)
}

fn get_first_valid_ip(e: &NetworkInterface) -> Option<&IpNetwork> {
    e.ips
        .iter()
        .find(|&ip_net| ip_net.prefix() != 0 && ip_net.ip().is_global())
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
            sender: Mutex::new(tx),
            receiver: Mutex::new(rx),
            wake,
        }
    }
    pub fn from_mac(mac: MacAddr, ip: Option<IpAddr>) -> Result<Device> {
        let interface = filter_interface(|e| match e.mac {
            Some(ref m) => *m == mac,
            None => false,
        });
        match interface {
            Some(interface) => match ip {
                Some(ip) => {
                    let ip_net = interface
                        .ips
                        .iter()
                        .find(|i| i.ip() == ip)
                        .copied()
                        .unwrap_or_else(|| {
                            IpNetwork::new(ip, if ip.is_ipv4() { 32 } else { 128 }).unwrap()
                        });
                    Device::with_ip_net(interface, ip_net)
                }
                None => Device::new(interface),
            },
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
        } else if let Some(ip) = interface.ips.first() {
            ip.to_owned()
        } else {
            IpNetwork::new(IpAddr::from(Ipv4Addr::new(0, 0, 0, 0)), 0).unwrap()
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
        })
    }

    pub fn default() -> Result<Device> {
        let all_interfaces = get_all_interfaces();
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
