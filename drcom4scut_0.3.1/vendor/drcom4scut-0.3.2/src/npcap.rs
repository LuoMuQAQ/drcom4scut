//! Windows-only Npcap capture channel with kernel cBPF and event-driven reads.
//!
//! The production path dynamically loads the system copy of `Packet.dll`.
//! An outer-EAPOL/destination-MAC cBPF runs in
//! the driver, the receive thread waits on the Npcap read event instead of
//! issuing empty reads, and a wake event releases the thread on stop/quit.
#![allow(non_camel_case_types, non_snake_case, dead_code)]

use crate::device::{CaptureChannel, DataLinkReceiver, DataLinkSender, NetworkInterface};
use pnet_base::MacAddr;
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_int, c_void};
use std::io;
use std::mem;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::slice;
use std::sync::Arc;

use log::{debug, warn};

type LPADAPTER = *mut c_void;
type LPPACKET = *mut c_void;
type PVOID = *mut c_void;
type HANDLE = isize;

const NDIS_PACKET_TYPE_DIRECTED: u32 = 0x0000_0001;
const NDIS_PACKET_TYPE_MULTICAST: u32 = 0x0000_0002;
const NDIS_PACKET_TYPE_PROMISCUOUS: u32 = 0x0000_0020;
const NPF_DISABLE_LOOPBACK: u32 = 1;

const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;

const READ_BUFFER_SIZE: usize = 65_536;
const WRITE_BUFFER_SIZE: usize = 4_096;
const READ_POLL_MS: u32 = 250;
const EVENT_WAIT_MS: u32 = 500;

const BPF_LD: u16 = 0x00;
const BPF_JMP: u16 = 0x05;
const BPF_RET: u16 = 0x06;
const BPF_W: u16 = 0x00;
const BPF_H: u16 = 0x08;
const BPF_B: u16 = 0x10;
const BPF_ABS: u16 = 0x20;
const BPF_JA: u16 = 0x00;
const BPF_JEQ: u16 = 0x10;
const BPF_K: u16 = 0x00;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BpfInsn {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

#[repr(C)]
pub struct BpfProgram {
    pub bf_len: u32,
    pub bf_insns: *const BpfInsn,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct BpfHeader {
    tv_sec: u32,
    tv_usec: u32,
    caplen: u32,
    datalen: u32,
    hdrlen: u16,
    _padding: u16,
}

#[repr(C)]
struct Packet {
    h_event: HANDLE,
    overlapped: [u8; 32],
    buffer: PVOID,
    length: u32,
    bytes_received: u32,
    io_complete: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverError {
    Missing,
    WrongArchitecture,
    MissingExport,
    LoadFailed,
    ServiceUnavailable,
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Missing => "缺少系统 Packet.dll，请安装 Npcap",
            Self::WrongArchitecture => "Packet.dll 不是 x64 版本",
            Self::MissingExport => "Packet.dll 缺少必要的驱动接口",
            Self::LoadFailed => "无法加载系统 Packet.dll",
            Self::ServiceUnavailable => "驱动服务缺失、禁用或无法查询",
        })
    }
}
impl std::error::Error for DriverError {}

// Module is held by every adapter and packet allocation. Function pointers
// are resolved only from an absolute system path and never outlive Library.
struct Library(usize);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::FreeLibrary(self.0 as _);
        }
    }
}

macro_rules! packet_api {
    ($($name:ident($($ty:ty),*) $(-> $ret:ty)?;)* @optional $($opt:ident($($oty:ty),*) $(-> $oret:ty)?;)*) => {
        struct PacketApi {
            _library: Library,
            $($name: unsafe extern "C" fn($($ty),*) $(-> $ret)?,)*
            $($opt: Option<unsafe extern "C" fn($($oty),*) $(-> $oret)?>,)*
        }
        impl PacketApi {
            fn load(path: &Path) -> Result<Self, DriverError> {
                use windows_sys::Win32::System::LibraryLoader::*;
                if !path.is_file() { return Err(DriverError::Missing); }
                let bytes = std::fs::read(path).map_err(|_| DriverError::LoadFailed)?;
                let pe = bytes.get(60..64).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize).ok_or(DriverError::WrongArchitecture)?;
                if bytes.get(..2) != Some(b"MZ") || bytes.get(pe..pe.saturating_add(6)) != Some(b"PE\0\0\x64\x86") { return Err(DriverError::WrongArchitecture); }
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
                let raw = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
                if raw.is_null() { return Err(DriverError::LoadFailed); }
                let library = Library(raw as usize);
                unsafe {
                    Ok(Self {
                        $($name: mem::transmute::<_, unsafe extern "C" fn($($ty),*) $(-> $ret)?>(GetProcAddress(raw, concat!(stringify!($name), "\0").as_ptr()).ok_or(DriverError::MissingExport)?),)*
                        $($opt: GetProcAddress(raw, concat!(stringify!($opt), "\0").as_ptr()).map(|p| mem::transmute::<_, unsafe extern "C" fn($($oty),*) $(-> $oret)?>(p)),)*
                        _library: library,
                    })
                }
            }
        }
    }
}
packet_api! {
    PacketOpenAdapter(*mut c_char) -> LPADAPTER;
    PacketCloseAdapter(LPADAPTER);
    PacketGetAdapterNames(*mut c_char, *mut u32) -> u8;
    PacketSetHwFilter(LPADAPTER, u32) -> u8;
    PacketSetBuff(LPADAPTER, c_int) -> u8;
    PacketSetReadTimeout(LPADAPTER, c_int) -> u8;
    PacketAllocatePacket() -> LPPACKET;
    PacketInitPacket(LPPACKET, PVOID, u32);
    PacketFreePacket(LPPACKET);
    PacketReceivePacket(LPADAPTER, LPPACKET, u8) -> u8;
    PacketSendPacket(LPADAPTER, LPPACKET, u8) -> u8;
    @optional
    PacketSetMinToCopy(LPADAPTER, c_int) -> u8;
    PacketSetBpf(LPADAPTER, *const BpfProgram) -> u8;
    PacketGetReadEvent(LPADAPTER) -> HANDLE;
    PacketSetLoopbackBehavior(LPADAPTER, u32) -> u8;
}

pub fn system_dir() -> Result<PathBuf, DriverError> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buffer = vec![0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() {
        return Err(DriverError::LoadFailed);
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..length],
    )))
}

fn packet_paths() -> Result<[PathBuf; 2], DriverError> {
    let system = system_dir()?;
    Ok([
        system.join("Npcap").join("Packet.dll"),
        system.join("Packet.dll"),
    ])
}

fn load_api() -> Result<Arc<PacketApi>, DriverError> {
    let mut error = DriverError::Missing;
    for path in packet_paths()? {
        match PacketApi::load(&path) {
            Ok(api) if driver_service_usable(&path) => return Ok(Arc::new(api)),
            Ok(_) => error = DriverError::ServiceUnavailable,
            Err(e) if e != DriverError::Missing => error = e,
            Err(_) => {}
        }
    }
    Err(error)
}

/// A demand-start driver need not already be running. Never change its configuration.
pub fn driver_service_usable(path: &Path) -> bool {
    use windows_sys::Win32::System::Services::*;
    let names: &[&str] = if path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n.eq_ignore_ascii_case("Npcap"))
    {
        &["npcap"]
    } else {
        &["npcap", "npf"]
    };
    unsafe {
        let manager = OpenSCManagerW(ptr::null(), ptr::null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return false;
        }
        let usable = names.iter().any(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            let service = OpenServiceW(
                manager,
                wide.as_ptr(),
                SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS,
            );
            if service.is_null() {
                return false;
            }
            let mut needed = 0;
            QueryServiceConfigW(service, ptr::null_mut(), 0, &mut needed);
            let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
            let config = buffer.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
            let usable = needed > 0
                && QueryServiceConfigW(service, config, needed, &mut needed) != 0
                && (*config).dwServiceType == SERVICE_KERNEL_DRIVER
                && (*config).dwStartType != SERVICE_DISABLED;
            CloseServiceHandle(service);
            usable
        });
        CloseServiceHandle(manager);
        usable
    }
}

pub fn driver_status() -> Result<(), DriverError> {
    load_api().map(|_| ())
}

pub fn probe_packet_path(path: &Path) -> Result<(), DriverError> {
    // Load only the trusted spelling, even if the caller used mixed separators.
    let requested = path.to_string_lossy().replace('/', "\\");
    let trusted = packet_paths()?
        .into_iter()
        .find(|p| p.to_string_lossy().eq_ignore_ascii_case(&requested))
        .ok_or(DriverError::LoadFailed)?;
    PacketApi::load(&trusted).map(|_| ())
}

pub fn interfaces() -> Vec<NetworkInterface> {
    use ipnetwork::IpNetwork;
    use std::net::{IpAddr, Ipv4Addr};
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::*;
    let Ok(api) = load_api() else {
        return Vec::new();
    };
    let mut names = vec![0u8; 4096];
    let mut len = names.len() as u32;
    unsafe {
        if (api.PacketGetAdapterNames)(names.as_mut_ptr().cast(), &mut len) == 0 {
            if len == 0 || len > 1024 * 1024 {
                return Vec::new();
            }
            names.resize(len as usize, 0);
            if (api.PacketGetAdapterNames)(names.as_mut_ptr().cast(), &mut len) == 0 {
                return Vec::new();
            }
        }
    }
    let names: Vec<_> = names
        .split(|b| *b == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf8_lossy)
        .collect();
    let mut size = 15000u32;
    for _ in 0..3 {
        let mut buffer = vec![0u64; size.div_ceil(8) as usize];
        let mut node = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // Windows owns the linked list only within this aligned buffer.
        // Match the previous pnet Windows enumeration (GetAdaptersInfo,
        // which returns IPv4 addresses/prefixes) and its automatic selection.
        let code = unsafe {
            GetAdaptersAddresses(
                AF_INET as u32,
                GAA_FLAG_INCLUDE_GATEWAYS,
                ptr::null(),
                node,
                &mut size,
            )
        };
        if code == 111 {
            continue;
        }
        if code != 0 {
            return Vec::new();
        }
        let mut result = Vec::new();
        unsafe {
            while let Some(raw) = node.as_ref() {
                node = raw.Next;
                if raw.PhysicalAddressLength != 6 || raw.AdapterName.is_null() || raw.IfType == 131
                {
                    continue;
                }
                let id = std::ffi::CStr::from_ptr(raw.AdapterName.cast()).to_string_lossy();
                let mut matching = names.iter().filter(|name| {
                    crate::device::adapter_identity_matches(&id, name)
                });
                let Some(name) = matching.next() else {
                    continue;
                };
                if matching.next().is_some() { continue; }
                let [a, b, c, d, e, f, ..] = raw.PhysicalAddress;
                let mut ips = Vec::new();
                let mut addr = raw.FirstUnicastAddress;
                while let Some(entry) = addr.as_ref() {
                    addr = entry.Next;
                    let sa = entry.Address.lpSockaddr;
                    if sa.is_null() {
                        continue;
                    }
                    let ip = match (*sa).sa_family {
                        AF_INET => IpAddr::V4(Ipv4Addr::from(
                            (*sa.cast::<SOCKADDR_IN>())
                                .sin_addr
                                .S_un
                                .S_addr
                                .to_ne_bytes(),
                        )),
                        _ => continue,
                    };
                    if let Ok(net) = IpNetwork::new(ip, entry.OnLinkPrefixLength) {
                        ips.push(net);
                    }
                }
                let mut gateway = raw.FirstGatewayAddress;
                let mut has_gateway = false;
                while let Some(entry) = gateway.as_ref() {
                    gateway = entry.Next;
                    let sa = entry.Address.lpSockaddr;
                    if !sa.is_null()
                        && (*sa).sa_family == AF_INET
                        && (*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr != 0
                    {
                        has_gateway = true;
                        break;
                    }
                }
                result.push(NetworkInterface {
                    name: name.to_string(),
                    index: raw.Anonymous1.Anonymous.IfIndex,
                    mac: Some(MacAddr(a, b, c, d, e, f)),
                    ips,
                    is_up: raw.OperStatus == 1,
                    has_gateway,
                });
            }
        }
        return result;
    }
    Vec::new()
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> HANDLE;
    fn SetEvent(handle: HANDLE) -> i32;
    fn ResetEvent(handle: HANDLE) -> i32;
    fn WaitForMultipleObjects(count: u32, handles: *const HANDLE, wait_all: i32, ms: u32) -> u32;
    fn CloseHandle(handle: HANDLE) -> i32;
}

struct Handle(HANDLE);

impl Handle {
    fn create(manual_reset: bool) -> io::Result<Self> {
        let raw = unsafe { CreateEventW(ptr::null(), i32::from(manual_reset), 0, ptr::null()) };
        if raw == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
    fn raw(&self) -> HANDLE {
        self.0
    }
    fn set(&self) {
        unsafe {
            SetEvent(self.0);
        }
    }
    fn reset(&self) {
        unsafe {
            ResetEvent(self.0);
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Accept only outer EAPOL frames addressed to `mac`; reject VLAN and all
/// ordinary traffic before the driver copies the frame to user space.
pub fn eapol_for_mac_bpf(mac: [u8; 6]) -> [BpfInsn; 8] {
    [
        BpfInsn {
            code: BPF_LD | BPF_H | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 12,
        },
        BpfInsn {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 0,
            jf: 5,
            k: 0x0000_888e,
        },
        BpfInsn {
            code: BPF_LD | BPF_W | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 0,
        },
        BpfInsn {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 0,
            jf: 3,
            k: u32::from_be_bytes([mac[0], mac[1], mac[2], mac[3]]),
        },
        BpfInsn {
            code: BPF_LD | BPF_H | BPF_ABS,
            jt: 0,
            jf: 0,
            k: 4,
        },
        BpfInsn {
            code: BPF_JMP | BPF_JEQ | BPF_K,
            jt: 0,
            jf: 1,
            k: u32::from(u16::from_be_bytes([mac[4], mac[5]])),
        },
        BpfInsn {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: 0x0000_ffff,
        },
        BpfInsn {
            code: BPF_RET | BPF_K,
            jt: 0,
            jf: 0,
            k: 0x0000_0000,
        },
    ]
}

/// Small classic-BPF interpreter used by unit tests and offline validation.
/// Only the instructions emitted by this module are accepted; anything else
/// drops the frame rather than guessing at the driver's semantics.
pub fn run_bpf(program: &[BpfInsn], frame: &[u8]) -> u32 {
    let mut accumulator: u32 = 0;
    let mut pc = 0usize;
    for _ in 0..=program.len() * 2 + 1 {
        let Some(insn) = program.get(pc) else {
            return 0;
        };
        match insn.code {
            code if code == BPF_LD | BPF_H | BPF_ABS => {
                let start = insn.k as usize;
                let Some(end) = start.checked_add(2) else {
                    return 0;
                };
                let Some(bytes) = frame.get(start..end) else {
                    return 0;
                };
                accumulator = u32::from(u16::from_be_bytes([bytes[0], bytes[1]]));
                pc += 1;
            }
            code if code == BPF_LD | BPF_W | BPF_ABS => {
                let start = insn.k as usize;
                let Some(end) = start.checked_add(4) else {
                    return 0;
                };
                let Some(bytes) = frame.get(start..end) else {
                    return 0;
                };
                accumulator = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
                pc += 1;
            }
            code if code == BPF_LD | BPF_B | BPF_ABS => {
                let Some(byte) = frame.get(insn.k as usize) else {
                    return 0;
                };
                accumulator = u32::from(*byte);
                pc += 1;
            }
            code if code == BPF_JMP | BPF_JEQ | BPF_K => {
                pc += if accumulator == insn.k {
                    1 + usize::from(insn.jt)
                } else {
                    1 + usize::from(insn.jf)
                };
            }
            code if code == BPF_JA => {
                pc += 1 + insn.k as usize;
            }
            code if code == BPF_RET | BPF_K => return insn.k,
            _ => return 0,
        }
    }
    0
}

#[inline]
fn word_align(value: usize) -> usize {
    value.wrapping_add(3) & !3
}

/// Decode the `bpf_hdr` records returned by one `PacketReceivePacket` call.
/// Any truncated or impossible record ends parsing; no record may point or
/// step outside the buffer the driver filled.
fn decode_records(buffer: &[u8], received: usize) -> Vec<(usize, usize)> {
    let mut frames = Vec::new();
    let received = received.min(buffer.len());
    let header_size = mem::size_of::<BpfHeader>();
    let mut offset = 0usize;
    while offset
        .checked_add(header_size)
        .is_some_and(|end| end <= received)
    {
        // The buffer comes from the driver; read only the fixed header first.
        let header =
            unsafe { ptr::read_unaligned(buffer.as_ptr().add(offset) as *const BpfHeader) };
        let hdrlen = header.hdrlen as usize;
        let caplen = header.caplen as usize;
        if hdrlen < header_size || offset + hdrlen > received {
            break;
        }
        if caplen > received - offset - hdrlen {
            break;
        }
        frames.push((offset + hdrlen, caplen));
        let step = word_align(hdrlen + caplen);
        if step == 0 || step > received - offset {
            break;
        }
        offset += step;
    }
    frames
}

fn disable_loopback(api: &PacketApi, adapter: LPADAPTER) {
    if let Some(function) = api.PacketSetLoopbackBehavior {
        unsafe {
            function(adapter, NPF_DISABLE_LOOPBACK);
        }
    }
}

fn install_bpf(api: &PacketApi, adapter: LPADAPTER, mac: [u8; 6]) -> io::Result<()> {
    let program = eapol_for_mac_bpf(mac);
    let block = BpfProgram {
        bf_len: program.len() as u32,
        bf_insns: program.as_ptr(),
    };
    if !api
        .PacketSetBpf
        .is_some_and(|f| unsafe { f(adapter, &block) != 0 })
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn set_read_timeout(api: &PacketApi, adapter: LPADAPTER, timeout: c_int) -> io::Result<()> {
    if unsafe { (api.PacketSetReadTimeout)(adapter, timeout) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Adapter {
    raw: LPADAPTER,
    api: Arc<PacketApi>,
}

impl Drop for Adapter {
    fn drop(&mut self) {
        unsafe {
            (self.api.PacketCloseAdapter)(self.raw);
        }
    }
}

// Packet.dll supports concurrent send/receive on an adapter; its handle is
// immutable after open and closed only after both owners release their Arc.
unsafe impl Send for Adapter {}
unsafe impl Sync for Adapter {}

struct PacketHandle {
    raw: LPPACKET,
    api: Arc<PacketApi>,
}

impl Drop for PacketHandle {
    fn drop(&mut self) {
        unsafe {
            (self.api.PacketFreePacket)(self.raw);
        }
    }
}

unsafe impl Send for PacketHandle {}

struct Sender {
    adapter: Arc<Adapter>,
    buffer: Vec<u8>,
    packet: PacketHandle,
}

impl DataLinkSender for Sender {
    fn build_and_send(
        &mut self,
        num_packets: usize,
        packet_size: usize,
        func: &mut dyn FnMut(&mut [u8]),
    ) -> Option<io::Result<()>> {
        if packet_size == 0 || num_packets == 0 {
            return Some(Ok(()));
        }
        let total = num_packets.checked_mul(packet_size)?;
        if total > self.buffer.len() {
            return None;
        }
        for packet in self.buffer[..total].chunks_mut(packet_size) {
            func(packet);
            unsafe {
                (self.packet.api.PacketInitPacket)(
                    self.packet.raw,
                    packet.as_mut_ptr() as PVOID,
                    packet_size as u32,
                );
            }
            if unsafe { (self.adapter.api.PacketSendPacket)(self.adapter.raw, self.packet.raw, 0) }
                == 0
            {
                return Some(Err(io::Error::last_os_error()));
            }
        }
        Some(Ok(()))
    }

    fn send_to(&mut self, packet: &[u8], _dst: Option<NetworkInterface>) -> Option<io::Result<()>> {
        self.build_and_send(1, packet.len(), &mut |buffer: &mut [u8]| {
            buffer.copy_from_slice(packet);
        })
    }
}

struct WakeHandle {
    event: Handle,
}

impl WakeHandle {
    fn new() -> io::Result<Arc<Self>> {
        Ok(Arc::new(Self {
            event: Handle::create(true)?,
        }))
    }
    fn wake(&self) {
        self.event.set();
    }
}

struct Receiver {
    adapter: Arc<Adapter>,
    buffer: Vec<u8>,
    packet: PacketHandle,
    frames: VecDeque<(usize, usize)>,
    read_event: Option<HANDLE>,
    event_driven: bool,
    wake: Arc<WakeHandle>,
}

impl Receiver {
    /// Wait for data or the stop wake event. A timeout never calls
    /// `PacketReceivePacket`.
    fn wait(&mut self) -> io::Result<bool> {
        if !self.event_driven {
            return Ok(true);
        }
        let Some(read_event) = self.read_event else {
            return Ok(true);
        };
        let handles = [self.wake.event.raw(), read_event];
        match wait_action(unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, EVENT_WAIT_MS) })
        {
            ReadAction::Receive => Ok(true),
            ReadAction::Interrupt => {
                self.wake.event.reset();
                Err(io::Error::from(io::ErrorKind::Interrupted))
            }
            ReadAction::PollOnly => Ok(false),
            ReadAction::Failed => Err(io::Error::last_os_error()),
        }
    }

    fn read_once(&mut self) -> io::Result<bool> {
        let result =
            unsafe { (self.adapter.api.PacketReceivePacket)(self.adapter.raw, self.packet.raw, 0) };
        if result == 0 {
            return Err(io::Error::last_os_error());
        }
        let received = unsafe { (*(self.packet.raw as *const Packet)).bytes_received as usize };
        if received == 0 {
            // The driver's event is independent from our stop wake event.
            if let Some(event) = self.read_event {
                unsafe {
                    ResetEvent(event);
                }
            }
            return Ok(false);
        }
        let decoded = decode_records(&self.buffer, received);
        self.frames.extend(decoded.iter().copied());
        Ok(!decoded.is_empty())
    }
}

impl DataLinkReceiver for Receiver {
    fn next(&mut self) -> io::Result<&[u8]> {
        loop {
            if let Some((start, len)) = self.frames.pop_front() {
                let data = unsafe { self.buffer.as_ptr().add(start) };
                return Ok(unsafe { slice::from_raw_parts(data, len) });
            }
            let should_read = self.wait()?;
            if should_read && self.read_once()? {
                continue;
            }
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
    }
}

/// Open the production capture channel: kernel EAPOL cBPF, no loopback, large
/// buffer, and event-driven reads. If the driver rejects the BPF program the
/// channel stays usable with the legacy 250 ms read and the user-space gate.
pub fn open_channel(interface: &NetworkInterface, mac: MacAddr) -> io::Result<CaptureChannel> {
    let api = load_api().map_err(io::Error::other)?;
    let name = CString::new(interface.name.as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "interface name has NUL"))?;
    let raw = unsafe { (api.PacketOpenAdapter)(name.as_ptr() as *mut c_char) };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    let adapter = Arc::new(Adapter {
        raw,
        api: api.clone(),
    });

    // Prefer hardware directed/multicast filtering; fall back to the old
    // promiscuous mode only when the adapter rejects the narrower filter.
    if unsafe {
        (api.PacketSetHwFilter)(
            adapter.raw,
            NDIS_PACKET_TYPE_DIRECTED | NDIS_PACKET_TYPE_MULTICAST,
        )
    } == 0
    {
        let error = io::Error::last_os_error();
        warn!(
            "PacketSetHwFilter directed|multicast failed on {}: {error}; using promiscuous mode",
            interface.name
        );
        if unsafe { (api.PacketSetHwFilter)(adapter.raw, NDIS_PACKET_TYPE_PROMISCUOUS) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let large_buffer = unsafe { (api.PacketSetBuff)(adapter.raw, READ_BUFFER_SIZE as c_int) } != 0;
    if !large_buffer {
        warn!("64 KiB driver buffer rejected; using compatibility capture buffer");
        if unsafe { (api.PacketSetBuff)(adapter.raw, 4096) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let min_copy = api
        .PacketSetMinToCopy
        .is_some_and(|f| unsafe { f(adapter.raw, 1) != 0 });

    let read_event = api
        .PacketGetReadEvent
        .map(|f| unsafe { f(adapter.raw) })
        .unwrap_or(0);
    let read_event = (read_event != 0).then_some(read_event);
    let kernel_filter = match install_bpf(
        &api,
        adapter.raw,
        [mac.0, mac.1, mac.2, mac.3, mac.4, mac.5],
    ) {
        Ok(()) => {
            debug!("Installed outer-EAPOL kernel filter on {}", interface.name);
            disable_loopback(&api, adapter.raw);
            true
        }
        Err(err) => {
            warn!(
                "PacketSetBpf was rejected on {}: {err}; falling back to the 250 ms read with user-space EAPOL filtering",
                interface.name
            );
            false
        }
    };

    let mut event_driven = false;
    if kernel_filter && min_copy && large_buffer {
        if read_event.is_some() {
            match set_read_timeout(&api, adapter.raw, -1) {
                Ok(()) => event_driven = true,
                Err(err) => warn!(
                    "PacketSetReadTimeout(-1) failed on {}: {err}; falling back to 250 ms reads",
                    interface.name
                ),
            }
        } else {
            warn!(
                "PacketGetReadEvent is unavailable on {}; falling back to 250 ms reads",
                interface.name
            );
        }
    }
    if !event_driven {
        set_read_timeout(&api, adapter.raw, READ_POLL_MS as c_int).map_err(|err| {
            io::Error::other(format!(
                "PacketSetReadTimeout({READ_POLL_MS}) failed on {}: {err}",
                interface.name
            ))
        })?;
    }

    let mut read_buffer = vec![0u8; READ_BUFFER_SIZE];
    let read_packet = unsafe { (api.PacketAllocatePacket)() };
    if read_packet.is_null() {
        return Err(io::Error::last_os_error());
    }
    let read_packet = PacketHandle {
        raw: read_packet,
        api: api.clone(),
    };
    unsafe {
        (api.PacketInitPacket)(
            read_packet.raw,
            read_buffer.as_mut_ptr() as PVOID,
            READ_BUFFER_SIZE as u32,
        );
    }

    let mut write_buffer = vec![0u8; WRITE_BUFFER_SIZE];
    let write_packet = unsafe { (api.PacketAllocatePacket)() };
    if write_packet.is_null() {
        return Err(io::Error::last_os_error());
    }
    let write_packet = PacketHandle {
        raw: write_packet,
        api: api.clone(),
    };
    unsafe {
        (api.PacketInitPacket)(
            write_packet.raw,
            write_buffer.as_mut_ptr() as PVOID,
            WRITE_BUFFER_SIZE as u32,
        );
    }

    let wake = WakeHandle::new()?;
    let sender = Box::new(Sender {
        adapter: adapter.clone(),
        buffer: write_buffer,
        packet: write_packet,
    });
    let receiver = Box::new(Receiver {
        adapter,
        buffer: read_buffer,
        packet: read_packet,
        frames: VecDeque::new(),
        read_event,
        event_driven,
        wake: wake.clone(),
    });
    Ok((sender, receiver, Arc::new(move || wake.wake())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac() -> [u8; 6] {
        [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff]
    }

    fn frame(destination: [u8; 6], ether_type: [u8; 2], payload: usize) -> Vec<u8> {
        let mut frame = vec![0u8; 14 + payload];
        frame[..6].copy_from_slice(&destination);
        frame[6..12].copy_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        frame[12..14].copy_from_slice(&ether_type);
        frame
    }

    #[test]
    fn bpf_abi_is_windows_x64_layout() {
        assert_eq!(mem::size_of::<BpfInsn>(), 8);
        assert_eq!(mem::align_of::<BpfInsn>(), 4);
        assert_eq!(mem::size_of::<BpfProgram>(), 16);
        assert_eq!(mem::size_of::<BpfHeader>(), 20);
    }

    #[test]
    fn installer_and_runtime_accept_the_same_system_packet_paths() {
        let system = system_dir().unwrap();
        for candidate in [
            system.join("Npcap").join("Packet.dll"),
            system.join("Npcap/Packet.dll"),
            system.join("Packet.dll"),
        ] {
            assert_eq!(
                probe_packet_path(&candidate),
                PacketApi::load(&candidate).map(|_| ()),
                "installer rejected a runtime driver candidate: {candidate:?}"
            );
        }
    }

    #[test]
    fn dynamic_loader_reports_missing_wrong_arch_and_missing_exports() {
        let dir = std::env::temp_dir().join(format!("drcom-driver-probe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Packet.dll");
        assert!(matches!(PacketApi::load(&path), Err(DriverError::Missing)));
        let mut fake = vec![0u8; 80];
        fake[..2].copy_from_slice(b"MZ");
        fake[60..64].copy_from_slice(&64u32.to_le_bytes());
        fake[64..70].copy_from_slice(b"PE\0\0\x4c\x01");
        std::fs::write(&path, fake).unwrap();
        assert!(matches!(
            PacketApi::load(&path),
            Err(DriverError::WrongArchitecture)
        ));
        assert!(matches!(
            PacketApi::load(&system_dir().unwrap().join("kernel32.dll")),
            Err(DriverError::MissingExport)
        ));
        assert_eq!(probe_packet_path(&path), Err(DriverError::LoadFailed));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dynamic_loader_accepts_required_only_packet_exports() {
        // Compile a disposable, inert DLL using the active Rust compiler so the
        // test runs on both MSVC and GNU toolchains without an external C compiler.
        let dir =
            std::env::temp_dir().join(format!("drcom-optional-exports-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rs_file = dir.join("fixture.rs");
        let dll = dir.join("Packet.dll");
        let exports = [
            "PacketOpenAdapter",
            "PacketCloseAdapter",
            "PacketGetAdapterNames",
            "PacketSetHwFilter",
            "PacketSetBuff",
            "PacketSetReadTimeout",
            "PacketAllocatePacket",
            "PacketInitPacket",
            "PacketFreePacket",
            "PacketReceivePacket",
            "PacketSendPacket",
        ];
        let code = exports
            .iter()
            .map(|name| format!("#[no_mangle] pub extern \"C\" fn {name}() {{}}\n"))
            .collect::<String>();
        std::fs::write(&rs_file, code).unwrap();
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let result = std::process::Command::new(rustc)
            .arg("--edition=2021")
            .arg("--crate-type=cdylib")
            .arg(&rs_file)
            .arg("-o")
            .arg(&dll)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "fixture DLL did not compile: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let api = PacketApi::load(&dll).expect("optional exports must not prevent loading");
        assert!(
            api.PacketSetBpf.is_none()
                && api.PacketGetReadEvent.is_none()
                && api.PacketSetLoopbackBehavior.is_none()
                && api.PacketSetMinToCopy.is_none()
        );
        drop(api);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn kernel_filter_rejects_short_ordinary_vlan_and_other_macs() {
        let program = eapol_for_mac_bpf(mac());
        for length in 0..13 {
            let short = vec![0u8; length];
            assert_eq!(run_bpf(&program, &short), 0, "length {length}");
        }
        let ordinary = frame(mac(), [0x08, 0x00], 32);
        assert_eq!(run_bpf(&program, &ordinary), 0);
        let mut vlan = frame([0x01, 0x80, 0xc2, 0x00, 0x00, 0x03], [0x81, 0x00], 32);
        vlan[16..18].copy_from_slice(&[0x88, 0x8e]);
        assert_eq!(run_bpf(&program, &vlan), 0);
        let multicast = frame([0x01, 0x80, 0xc2, 0x00, 0x00, 0x03], [0x88, 0x8e], 0);
        assert_eq!(run_bpf(&program, &multicast), 0);
        let other_unicast = frame([0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x00], [0x88, 0x8e], 0);
        assert_eq!(run_bpf(&program, &other_unicast), 0);
    }

    #[test]
    fn kernel_filter_accepts_minimal_and_full_eapol_to_this_mac() {
        let program = eapol_for_mac_bpf(mac());
        let minimal = frame(mac(), [0x88, 0x8e], 0);
        assert_eq!(minimal.len(), 14);
        assert_eq!(run_bpf(&program, &minimal), 0x0000_ffff);
        let full = frame(mac(), [0x88, 0x8e], 82);
        assert_eq!(full.len(), 96);
        assert_eq!(run_bpf(&program, &full), 0x0000_ffff);
    }

    #[test]
    fn decode_records_walks_aligned_records_and_rejects_bad_tails() {
        let mut buffer = Vec::new();
        for (index, payload) in [14usize, 3, 0].into_iter().enumerate() {
            let header_size = mem::size_of::<BpfHeader>();
            let header = BpfHeader {
                caplen: payload as u32,
                datalen: payload as u32,
                hdrlen: header_size as u16,
                ..Default::default()
            };
            let start = buffer.len();
            buffer.resize(start + header_size + payload, 0);
            unsafe {
                ptr::write(buffer.as_mut_ptr().add(start) as *mut BpfHeader, header);
            }
            buffer[start + header_size..start + header_size + payload]
                .fill(u8::try_from(index).unwrap_or(0));
            let step = word_align(header_size + payload);
            buffer.resize(start + step, 0);
        }
        let received = buffer.len();
        let frames = decode_records(&buffer, received);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0], (20, 14));
        assert_eq!(frames[1].1, 3);
        assert_eq!(frames[2].1, 0);

        let truncated = &buffer[..buffer.len() - 1];
        let _ = decode_records(truncated, truncated.len());

        let mut malformed = buffer.clone();
        unsafe {
            (*(malformed.as_mut_ptr() as *mut BpfHeader)).caplen = u32::MAX;
        }
        assert!(decode_records(&malformed, malformed.len()).is_empty());
    }

    #[test]
    fn timeout_and_wake_actions_do_not_read() {
        assert_eq!(wait_action(WAIT_OBJECT_0), ReadAction::Interrupt);
        assert_eq!(wait_action(WAIT_OBJECT_0 + 1), ReadAction::Receive);
        assert_eq!(wait_action(WAIT_TIMEOUT), ReadAction::PollOnly);
        assert_eq!(wait_action(u32::MAX), ReadAction::Failed);
    }

    #[test]
    fn word_alignment_matches_bpf() {
        assert_eq!(word_align(0), 0);
        assert_eq!(word_align(1), 4);
        assert_eq!(word_align(20), 20);
        assert_eq!(word_align(21), 24);
        assert_eq!(word_align(34), 36);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadAction {
    Receive,
    PollOnly,
    Interrupt,
    Failed,
}

fn wait_action(result: u32) -> ReadAction {
    match result {
        WAIT_OBJECT_0 => ReadAction::Interrupt,
        value if value == WAIT_OBJECT_0 + 1 => ReadAction::Receive,
        WAIT_TIMEOUT => ReadAction::PollOnly,
        _ => ReadAction::Failed,
    }
}
