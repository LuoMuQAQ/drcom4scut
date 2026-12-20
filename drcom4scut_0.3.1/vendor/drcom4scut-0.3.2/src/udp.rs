use crate::session::{Context, SessionStatus};
use std::cmp::min;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use bytes::BytesMut;
use chrono::Local;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError, unbounded};
use log::{debug, error, info};
use pnet_base::MacAddr;

use crate::settings::Settings;
use crate::socket::Datagram;
use crate::udp::packet::{
    Alive, HeaderType, HeartbeatType, MiscAlive, MiscHeartbeat1, MiscHeartbeat3, MiscInfo,
    decrypt_info,
};
use crate::util::{ChannelData, IdleWait, State, random_vec, set_and_wake};

mod packet;

/// Try to acquire a write lock with a short backoff. Silently skipping the
/// update on contention (the old behavior) can leave stale or empty protocol
/// state behind and cause panics or malformed packets later.
fn write_with_retry<T>(
    lock: &RwLock<T>,
    attempts: u32,
) -> Option<std::sync::RwLockWriteGuard<'_, T>> {
    for i in 0..attempts {
        if let Ok(g) = lock.try_write() {
            return Some(g);
        }
        thread::sleep(Duration::from_millis(1 + i as u64));
    }
    None
}

#[derive(Default, PartialEq, Eq, Hash, Clone)]
struct ProcessData {
    counter: u8,
    rnd: Vec<u8>,
    cks_md5: Vec<u8>,
    flux: Vec<u8>,
    decrypted_from_misc_response_info: Vec<u8>,
}

pub struct Process<'a> {
    mac: MacAddr,
    ip: IpAddr,
    dns: SocketAddr,
    settings: &'a Settings,
    socket: Arc<dyn Datagram>,
    rx: Receiver<ChannelData>,
    alive: Arc<AtomicBool>,
    timeout: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    sleep: Arc<AtomicBool>,
    data: Arc<RwLock<ProcessData>>,
    idle_wait: IdleWait,
    ctx: Context,
    auth_generation: Option<u64>,
    awaiting_heartbeat4: bool,
    receive_channel: Option<Receiver<Vec<u8>>>,
    send_channel: Option<Sender<(Vec<u8>, bool)>>,
    send_ts: Arc<AtomicI64>,
    cancel_resend: Arc<AtomicBool>,
    receiver_handle: Option<JoinHandle<()>>,
    resender_handle: Option<JoinHandle<()>>,
    sender_handle: Option<JoinHandle<()>>,
    heartbeat_handle: Option<JoinHandle<()>>,
}

impl<'a> Process<'a> {
    pub fn new(
        settings: &'a Settings,
        socket: Arc<dyn Datagram>,
        rx: Receiver<ChannelData>,
        mac: MacAddr,
        ip: IpAddr,
        dns: SocketAddr,
    ) -> Process<'a> {
        Process {
            alive: Arc::new(AtomicBool::new(false)),
            timeout: Arc::new(AtomicU8::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            quit: Arc::new(AtomicBool::new(false)),
            sleep: Arc::new(AtomicBool::new(false)),
            data: Arc::new(RwLock::new(ProcessData::default())),
            idle_wait: IdleWait::new(),
            ctx: Context::detached(),
            auth_generation: None,
            awaiting_heartbeat4: false,
            receive_channel: None,
            send_channel: None,
            send_ts: Arc::new(AtomicI64::new(0)),
            cancel_resend: Arc::new(AtomicBool::new(true)),
            settings,
            socket,
            rx,
            mac,
            ip,
            dns,
            resender_handle: None,
            sender_handle: None,
            heartbeat_handle: None,
            receiver_handle: None,
        }
    }

    pub(crate) fn set_context(&mut self, ctx: Context) {
        self.ctx = ctx;
    }

    fn start_receive_thread(&mut self) {
        if let Some(handle) = &self.receiver_handle {
            handle.thread().unpark();
            return;
        }
        let (tx, rx) = unbounded::<Vec<u8>>();
        self.receive_channel = Some(rx);
        let ctx = self.ctx.clone();
        let wake = self.idle_wait.notifier();
        let quit = self.quit.clone();
        let stop = self.stop.clone();
        let count = self.settings.retry.count;
        let interval = self.settings.retry.interval;
        let socket = self.socket.clone();
        self.receiver_handle = Some(
            match self.ctx.spawn("UDP-Receiver", move || {
                let duration = Duration::from_millis(interval as u64);
                let mut cnt = 0;
                let mut consecutive_errors = 0;
                loop {
                    if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                        debug!("UDP-Receiver thread quit!");
                        return;
                    }
                    if stop.load(Ordering::Relaxed) {
                        thread::park();
                        continue;
                    }
                    // 检查 Socket 有效性
                    if consecutive_errors > 5 && !socket.is_valid() {
                        error!("UDP Socket appears invalid, signaling quit.");
                        set_and_wake(&quit, &wake);
                        return;
                    }
                    match socket.receive(&quit, &ctx) {
                        Ok(v) => {
                            cnt = 0;
                            consecutive_errors = 0;
                            if tx.send(v).is_err() {
                                error!("Unexpected! Receive channel is disconnected!");
                                set_and_wake(&quit, &wake);
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                            ) =>
                        {
                            // Read timeout just means 30s of silence, not an
                            // error. Keep waiting without counting it.
                            debug!("Receive timeout (idle), keep waiting.");
                            continue;
                        }
                        Err(e) => {
                            if ctx.cancelled() || quit.load(Ordering::Acquire) {
                                return;
                            }
                            ctx.event(SessionStatus::Recovering);
                            error!("Receive error: {e}");
                            cnt += 1;
                            consecutive_errors += 1;
                            if cnt > count {
                                set_and_wake(&quit, &wake);
                            } else {
                                if ctx.wait_worker(&quit, duration) {
                                    return;
                                }
                            }
                        }
                    }
                }
            }) {
                Ok(h) => h,
                Err(_) => {
                    self.ctx.fail();
                    return;
                }
            },
        );
    }

    fn start_send_thread(&mut self) {
        if let Some(handle) = &self.resender_handle {
            handle.thread().unpark();
            if let Some(handle) = &self.sender_handle {
                handle.thread().unpark();
            }
            return;
        }
        let (tx, rx) = unbounded::<(Vec<u8>, bool)>();
        self.send_channel = Some(tx.clone());
        let ctx = self.ctx.clone();
        let wake = self.idle_wait.notifier();
        let quit = self.quit.clone();
        let stop = self.stop.clone();
        let interval = self.settings.retry.interval;
        let send_ts = self.send_ts.clone();
        let cancel_resend = self.cancel_resend.clone();
        let resender_handle = match self.ctx.spawn("UDP-ReSender", move || {
            loop {
                if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                    debug!("UDP-Resender thread quit!");
                    return;
                }
                if stop.load(Ordering::Relaxed) {
                    thread::park();
                    continue;
                }
                while cancel_resend.load(Ordering::Acquire) {
                    if ctx.cancelled() || quit.load(Ordering::Acquire) {
                        return;
                    }
                    thread::park();
                }
                if ctx.cancelled() || quit.load(Ordering::Acquire) || stop.load(Ordering::Acquire) {
                    continue;
                }
                let wait_ts = send_ts.load(Ordering::Acquire) - Local::now().timestamp_millis()
                    + (interval as i64);
                if wait_ts > 0 {
                    thread::park_timeout(Duration::from_millis(wait_ts as u64));
                } else if wait_ts > -interval as i64 {
                    debug!("Resending...");
                    cancel_resend.store(true, Ordering::Release);
                    if tx.send((Vec::new(), true)).is_err() {
                        error!("Unexpected! Send channel is disconnected!");
                        set_and_wake(&quit, &wake);
                    }
                } else {
                    // wait_ts <= -interval: system slept or clock jumped,
                    // reset the base timestamp and resend immediately
                    // instead of busy-spinning.
                    debug!("Clock jump detected, resending immediately...");
                    send_ts.store(Local::now().timestamp_millis(), Ordering::Release);
                    cancel_resend.store(true, Ordering::Release);
                    if tx.send((Vec::new(), true)).is_err() {
                        error!("Unexpected! Send channel is disconnected!");
                        set_and_wake(&quit, &wake);
                    }
                }
            }
        }) {
            Ok(h) => h,
            Err(_) => {
                self.ctx.fail();
                return;
            }
        };
        let resend_thread = resender_handle.thread().clone();
        self.resender_handle = Some(resender_handle);
        let ctx = self.ctx.clone();
        let wake = self.idle_wait.notifier();
        let quit = self.quit.clone();
        let stop = self.stop.clone();
        let socket = self.socket.clone();
        let count = self.settings.retry.count;
        let interval = self.settings.retry.interval;
        let send_ts = self.send_ts.clone();
        let cancel_resend = self.cancel_resend.clone();
        self.sender_handle = Some(
            match self.ctx.spawn("UDP-Sender", move || {
                let duration = Duration::from_millis(interval as u64);
                let mut data = Vec::new();
                let mut resend = false;
                loop {
                    if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                        debug!("UDP-Sender thread quit!");
                        return;
                    }
                    if stop.load(Ordering::Relaxed) {
                        thread::park();
                        continue;
                    }
                    match rx.recv_timeout(Duration::from_millis(200)) {
                        Ok((v, b)) => {
                            debug!("Sender received.");
                            if !v.is_empty() {
                                data = v;
                                resend = b;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => {
                            if ctx.cancelled() || quit.load(Ordering::Acquire) {
                                return;
                            }
                            set_and_wake(&quit, &wake);
                            error!("Unexpected! Send channel is disconnected!");
                            continue;
                        }
                    }
                    let mut cnt = 0;
                    loop {
                        if ctx.cancelled()
                            || quit.load(Ordering::Relaxed)
                            || stop.load(Ordering::Relaxed)
                        {
                            break;
                        }

                        match socket.send(data.clone(), &quit, &ctx) {
                            Ok(_) => {
                                send_ts.store(Local::now().timestamp_millis(), Ordering::Release);
                                cancel_resend.store(!resend, Ordering::Release);
                                if resend {
                                    resend_thread.unpark();
                                }
                                break;
                            }
                            Err(e) => {
                                if ctx.cancelled() || quit.load(Ordering::Acquire) {
                                    return;
                                }
                                ctx.event(SessionStatus::Recovering);
                                error!("Send error: {e}");
                                cnt += 1;
                                if cnt > count {
                                    set_and_wake(&quit, &wake);
                                } else {
                                    if ctx.wait_worker(&quit, duration) {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    debug!("Sender sent packet.");
                }
            }) {
                Ok(h) => h,
                Err(_) => {
                    self.ctx.fail();
                    return;
                }
            },
        );
    }

    fn receive(&self) -> Option<Vec<u8>> {
        let channel = self.receive_channel.as_ref().unwrap();
        match channel.try_recv() {
            Ok(v) => Some(v),
            Err(TryRecvError::Disconnected) => {
                self.quit.store(true, Ordering::Release);
                error!("Unexpected! Receive channel is disconnected!");
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    fn send(&self, data: Vec<u8>, resend: bool) {
        let channel = self.send_channel.as_ref().unwrap();
        debug!("Will blocking send...");
        if channel.send((data, resend)).is_err() {
            self.quit.store(true, Ordering::Release);
            error!("Unexpected! Send channel is disconnected!");
            return;
        }
        debug!("Sent.");
    }

    // The UDP owner is the only EAP consumer. No detached receiver can
    // outlive its Process and take authentication intended for a replacement.
    fn on_eap(&mut self, message: ChannelData) {
        match message.state {
            State::Success => {
                info!("Receive SUCCESS from EAP.");
                self.data.write().unwrap_or_else(|e| e.into_inner()).cks_md5 = message.data;
                self.auth_generation = Some(message.generation);
            }
            state => {
                self.auth_generation = None;
                self.data
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .cks_md5
                    .clear();
                match state {
                    State::Stop => {
                        info!("Receive STOP from EAP.");
                        self.stop.store(true, Ordering::Release);
                    }
                    State::Sleep => {
                        info!("Receive SLEEP from EAP.");
                        self.sleep.store(true, Ordering::Release);
                        self.stop.store(true, Ordering::Release);
                    }
                    State::Quit => {
                        info!("Receive QUIT from EAP.");
                        self.quit.store(true, Ordering::Release);
                    }
                    State::Success => unreachable!(),
                }
            }
        }
    }

    fn poll_eap(&mut self) {
        while !self.stop.load(Ordering::Acquire) && !self.quit.load(Ordering::Acquire) {
            match self.rx.try_recv() {
                Ok(message) => self.on_eap(message),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.quit.store(true, Ordering::Release);
                    break;
                }
            }
        }
    }

    fn cancel_resend(&self) {
        self.cancel_resend.store(true, Ordering::Release);
    }

    pub fn start(&mut self) -> State {
        self.stop.store(false, Ordering::Release);
        self.start_receive_thread();
        self.start_send_thread();
        if self.ctx.cancelled() {
            return State::Quit;
        }
        self.login_start();
        while !self.ctx.cancelled() && !self.stop.load(Ordering::Acquire) {
            self.poll_eap();
            if self.ctx.cancelled() || self.quit.load(Ordering::Acquire) {
                debug!("UDP-Process thread quit!");
                return State::Quit;
            }
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            // Health check: a worker thread that finished without quit being
            // set has died unexpectedly (e.g. panicked); rebuild the process.
            if self
                .receiver_handle
                .as_ref()
                .is_some_and(|h| h.is_finished())
                || self
                    .resender_handle
                    .as_ref()
                    .is_some_and(|h| h.is_finished())
                || self.sender_handle.as_ref().is_some_and(|h| h.is_finished())
            {
                error!("Worker thread died unexpectedly, restarting UDP process.");
                self.quit.store(true, Ordering::Release);
                continue;
            }
            if self
                .alive
                .compare_exchange(true, false, Ordering::Acquire, Ordering::Acquire)
                == Ok(true)
            {
                self.send_alive();
            }
            let raw = match self.receive() {
                Some(v) => v,
                None => {
                    if !self.quit.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
                        self.idle_wait
                            .wait(self.receive_channel.as_ref().unwrap(), Some(&self.rx));
                    }
                    continue;
                }
            };

            match HeaderType::from_vec(&raw[..]) {
                HeaderType::Invalid => continue,
                HeaderType::Unknown => error!("Unknown packet"),
                HeaderType::UnknownMisc => error!("Unknown Misc packet"),
                HeaderType::UnknownMessage => {
                    error!("Unknown Message packet")
                }
                HeaderType::MiscAlive => {
                    error!("Unexpected packet MiscAlive")
                }
                HeaderType::MiscResponseAlive => {
                    self.cancel_resend();
                    info!("Receive MiscResponseAlive.");
                    if raw.len() < 12 {
                        error!("Short MiscResponseAlive packet (len={}), drop.", raw.len());
                        continue;
                    }
                    if let Some(mut r) = write_with_retry(&self.data, 10) {
                        r.flux = Vec::from(&raw[8..12]);
                    } else {
                        error!("Failed to acquire write lock for flux data");
                    }
                    self.send_misc_info();
                }
                HeaderType::MiscInfo => {
                    error!("Unexpected packet MiscInfo")
                }
                HeaderType::MiscResponseInfo => {
                    self.cancel_resend();
                    info!("Receive MiscResponseInfo.");
                    self.on_response_info(raw);
                }
                HeaderType::MiscHeartbeat => {
                    self.cancel_resend();
                    match HeartbeatType::from_vec(&raw[..]).0 {
                        2 => {
                            info!("Receive MiscHeartbeat2.");
                            if raw.len() < 20 {
                                error!("Short MiscHeartbeat2 packet (len={}), drop.", raw.len());
                                continue;
                            }
                            if let Some(mut r) = write_with_retry(&self.data, 10) {
                                r.flux = Vec::from(&raw[16..20]);
                            } else {
                                error!("Failed to acquire write lock for heartbeat2 flux");
                            }
                            self.send_misc_heartbeat_3();
                            self.awaiting_heartbeat4 = true;
                        }
                        4 => {
                            if !std::mem::take(&mut self.awaiting_heartbeat4) || raw.len() < 20 {
                                continue;
                            }
                            info!("Receive MiscHeartbeat4.");
                            self.timeout.store(0, Ordering::Release);
                            if let Some(generation) = self.auth_generation {
                                self.ctx.heartbeat(generation);
                            }
                            info!("Heartbeat done.");
                        }
                        x => error!("Unexpected packet MiscHeartbeat Type{}", x),
                    }
                }
                HeaderType::MiscResponseHeartbeatAlive => {
                    self.cancel_resend();
                    info!("Receive MiscResponseHeartbeatAlive.");
                    self.send_misc_heartbeat_1();
                }
                HeaderType::MessageServerInformation => {
                    info!("Server information received");
                }
            }
        }
        if self.ctx.cancelled() || self.quit.load(Ordering::Acquire) {
            State::Quit
        } else if self.sleep.load(Ordering::Relaxed) {
            State::Sleep
        } else {
            State::Stop
        }
    }

    #[inline]
    fn login_start(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.timeout.store(0, Ordering::Release);
        self.sleep.store(false, Ordering::Release);
        self.send_ts.store(0, Ordering::Release);
        info!("Waiting SUCCESS message from EAP.");
        // A previous login's checksum must not release this wait. SUCCESS is
        // replayed by the relay only while that EAP session remains valid.
        self.data
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .cks_md5
            .clear();
        let started = Instant::now();
        loop {
            self.poll_eap();
            if self.ctx.cancelled()
                || self.quit.load(Ordering::Acquire)
                || self.stop.load(Ordering::Acquire)
            {
                return;
            }
            if !self
                .data
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .cks_md5
                .is_empty()
            {
                break;
            }
            if started.elapsed() >= Duration::from_secs(90) {
                self.ctx.event(SessionStatus::Recovering);
                error!("Timed out waiting SUCCESS from EAP, restarting UDP process.");
                self.quit.store(true, Ordering::Release);
                return;
            }
            match self.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(message) => self.on_eap(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.quit.store(true, Ordering::Release);
                }
            }
        }
        self.send_misc_alive()
    }

    fn on_response_info(&mut self, raw: Vec<u8>) {
        if raw.len() < 32 {
            error!("Short MiscResponseInfo packet (len={}), drop.", raw.len());
            return;
        }
        let mut v = raw[16..32].to_vec();
        decrypt_info(&mut v);
        if let Some(mut r) = write_with_retry(&self.data, 10) {
            r.decrypted_from_misc_response_info = v;
        } else {
            error!("Failed to acquire write lock for response info");
        }
        self.start_heartbeat_thread();
    }

    fn start_heartbeat_thread(&mut self) {
        if let Some(handle) = &self.heartbeat_handle {
            handle.thread().unpark();
            return;
        }
        let ctx = self.ctx.clone();
        let wake = self.idle_wait.notifier();
        let quit = self.quit.clone();
        let stop = self.stop.clone();
        let alive = self.alive.clone();
        let timeout = self.timeout.clone();
        let udp_timeout = self.settings.heartbeat.udp_timeout;
        let count = min(self.settings.retry.count, u8::MAX as i32) as u8;
        self.heartbeat_handle = Some(match self.ctx.spawn("UDP-Heartbeat", move || {
            let duration = std::time::Duration::from_secs(udp_timeout as u64);
            loop {
                if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                    debug!("UDP-Heartbeat thread quit!");
                    return;
                }
                if stop.load(Ordering::Relaxed) {
                    thread::park();
                    continue;
                }
                set_and_wake(&alive, &wake);
                if ctx.wait_worker(&quit, duration) { return; }
                if ctx.cancelled() || quit.load(Ordering::Acquire) { return; }
                let cnt = timeout.load(Ordering::Relaxed);
                if cnt > count {
                    error!("Heartbeat timeout. No Misc Heartbeat packet received for {}s. Restarting UDP process.", udp_timeout * cnt as i32);
                    set_and_wake(&quit, &wake);
                    return;
                }
                timeout.store(cnt.saturating_add(1), Ordering::Release);
            }
        }) { Ok(h) => h, Err(_) => { self.ctx.fail(); return; } });
    }

    fn send_misc_alive(&mut self) {
        info!("Send MiscAlive.");
        let data = &mut BytesMut::with_capacity(8);
        MiscAlive::append_to(data);
        self.send(data.to_vec(), true)
    }

    fn send_misc_info(&mut self) {
        info!("Send MiscInfo.");
        let data = &mut BytesMut::with_capacity(244);
        let settings = &self.settings;
        let fixed = &settings.data.misc_info;
        match write_with_retry(&self.data, 10) {
            Some(mut dt) => {
                let cks = (MiscInfo {
                    mac: self.mac,
                    ip: self.ip,
                    unknown1: fixed.unknown1.clone(),
                    flux: dt.flux.clone(),
                    cks32_param: fixed.cks32_param.clone(),
                    username: settings.username.clone(),
                    hostname: settings.hostname.clone(),
                    dns1: self.dns.ip(),
                    dns2: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
                    unknown2: fixed.unknown2.clone(),
                    os_major: fixed.os_major.clone(),
                    os_minor: fixed.os_minor.clone(),
                    os_build: fixed.os_build.clone(),
                    os_unknown: fixed.os_unknown.clone(),
                    version: fixed.version.clone(),
                    hash: fixed.hash.clone(),
                })
                .append_to(data);
                info!("calculate cks and apply to md5.");
                let cks_array = cks.to_le_bytes();
                if dt.cks_md5.len() < cks_array.len() {
                    error!(
                        "cks_md5 not ready (len={}), skip misc_info.",
                        dt.cks_md5.len()
                    );
                    return;
                }
                dt.cks_md5[..cks_array.len()].copy_from_slice(&cks_array);
            }
            None => {
                error!("Failed to acquire write lock for misc_info, using stale data");
                return;
            }
        }
        self.send(data.to_vec(), true)
    }

    fn send_misc_heartbeat_1(&mut self) {
        info!("Send MiscHeartbeat1.");
        let data = &mut BytesMut::with_capacity(40);
        match write_with_retry(&self.data, 10) {
            Some(mut dt) => {
                dt.counter = dt.counter.wrapping_add(1);
                dt.rnd = random_vec(2);
                MiscHeartbeat1 {
                    counter: dt.counter,
                    rnd: dt.rnd.clone(),
                    flux: dt.flux.clone(),
                }
                .append_to(data);
            }
            None => {
                error!("Failed to acquire write lock for heartbeat1");
                return;
            }
        }
        self.send(data.to_vec(), true)
    }

    fn send_misc_heartbeat_3(&mut self) {
        info!("Send MiscHeartbeat3.");
        let data = &mut BytesMut::with_capacity(40);
        match write_with_retry(&self.data, 10) {
            Some(mut dt) => {
                dt.counter = dt.counter.wrapping_add(1);
                MiscHeartbeat3 {
                    counter: dt.counter,
                    rnd: dt.rnd.clone(),
                    flux: dt.flux.clone(),
                    ip: self.ip,
                }
                .append_to(data);
            }
            None => {
                error!("Failed to acquire write lock for heartbeat3");
                return;
            }
        }
        self.send(data.to_vec(), true)
    }

    fn send_alive(&mut self) {
        info!("Send Alive.");
        let data = &mut BytesMut::with_capacity(40);
        match self.data.try_read() {
            Ok(dt) => {
                if dt.cks_md5.is_empty() || dt.decrypted_from_misc_response_info.is_empty() {
                    error!("Alive data not ready, skip this alive packet.");
                    return;
                }
                Alive {
                    cks_md5: dt.cks_md5.clone(),
                    decrypted_from_misc_response_info: dt.decrypted_from_misc_response_info.clone(),
                }
                .append_to(data);
            }
            Err(_) => {
                error!("Failed to acquire read lock for alive");
                return;
            }
        }
        self.send(data.to_vec(), true)
    }
}

impl Drop for Process<'_> {
    fn drop(&mut self) {
        // Also runs during unwinding. Wake parked workers so retired sockets
        // and channels can be released; receive/retry waits already have limits.
        self.quit.store(true, Ordering::Release);
        self.ctx.wake_workers();
        self.stop.store(true, Ordering::Release);
        for handle in [
            &self.receiver_handle,
            &self.resender_handle,
            &self.sender_handle,
            &self.heartbeat_handle,
        ]
        .into_iter()
        .flatten()
        {
            handle.thread().unpark();
        }
        self.send_channel.take();
        for handle in [
            &mut self.receiver_handle,
            &mut self.resender_handle,
            &mut self.sender_handle,
            &mut self.heartbeat_handle,
        ]
        .into_iter()
        .filter_map(Option::take)
        {
            if handle.join().is_err() {
                self.ctx.fail();
            }
        }
    }
}

#[cfg(test)]
mod reconnect_tests {
    use super::*;
    use crate::eap_relay::EapRelay;
    use crate::socket::Socket;
    use std::net::UdpSocket;

    fn fixture(
        settings: &Settings,
        rx: Receiver<ChannelData>,
    ) -> (Process<'_>, Receiver<(Vec<u8>, bool)>) {
        // Bind loopback only, without starting packet workers or contacting any
        // server. Capture the outgoing handshake intent in an in-memory queue.
        let socket = Socket::new(UdpSocket::bind("127.0.0.1:0").unwrap()).unwrap();
        let mut p = Process::new(
            settings,
            Arc::new(socket),
            rx,
            MacAddr::zero(),
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            "127.0.0.1:53".parse().unwrap(),
        );
        let (tx, outgoing) = unbounded();
        p.send_channel = Some(tx);
        (p, outgoing)
    }

    fn success(byte: u8) -> ChannelData {
        ChannelData {
            generation: 0,
            state: State::Success,
            data: vec![byte; 16],
        }
    }

    #[test]
    fn heartbeat_counter_wraps_on_long_lived_sessions() {
        let settings = Settings::default();
        let (mut udp, outgoing) = fixture(&settings, EapRelay::default().subscribe());
        udp.data.write().unwrap().flux = vec![0; 4];
        for round in 0..=128u16 {
            udp.send_misc_heartbeat_1();
            udp.send_misc_heartbeat_3();
            assert_eq!(outgoing.try_recv().unwrap().0[1], (round * 2 + 1) as u8);
            assert_eq!(outgoing.try_recv().unwrap().0[1], (round * 2 + 2) as u8);
        }
    }

    #[test]
    fn rebuilt_udp_uses_cached_success_without_waiting_for_eap_to_authenticate_again() {
        let settings = Settings::default();
        let relay = EapRelay::default();
        relay.publish(success(7));
        let old = relay.subscribe();
        let (mut udp, outgoing) = fixture(&settings, relay.subscribe());
        udp.login_start();
        assert!(!udp.quit.load(Ordering::Acquire));
        assert_eq!(udp.data.read().unwrap().cks_md5, vec![7; 16]);
        let (packet, resend) = outgoing.try_recv().unwrap();
        assert!(resend && !packet.is_empty());
        assert!(outgoing.try_recv().is_err());
        // Old inbox may retain its own replay, but not this generation's data.
        assert_eq!(old.try_recv().unwrap().data, vec![7; 16]);
        assert!(matches!(old.try_recv(), Err(TryRecvError::Disconnected)));
    }

    #[test]
    fn stop_sleep_and_quit_abort_pending_login_without_a_handshake() {
        let settings = Settings::default();
        for state in [State::Stop, State::Sleep, State::Quit] {
            let (tx, rx) = unbounded();
            tx.send(success(1)).unwrap();
            tx.send(ChannelData {
                generation: 0,
                state: state.clone(),
                data: vec![],
            })
            .unwrap();
            let (mut udp, outgoing) = fixture(&settings, rx);
            udp.login_start();
            assert!(outgoing.try_recv().is_err());
            assert!(udp.data.read().unwrap().cks_md5.is_empty());
            match state {
                State::Quit => assert!(udp.quit.load(Ordering::Acquire)),
                State::Sleep => {
                    assert!(udp.sleep.load(Ordering::Acquire) && udp.stop.load(Ordering::Acquire))
                }
                State::Stop => assert!(udp.stop.load(Ordering::Acquire)),
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn queued_stop_precedes_udp_packet_and_pending_heartbeat_after_login() {
        let settings = Settings::default();
        let (control, rx) = unbounded();
        let (mut udp, _) = fixture(&settings, rx);
        // Stand in for the network workers: use only in-memory packet queues.
        // The login send is a rendezvous, so all three inputs are ready before
        // the owner starts its data loop.
        let (packet_tx, packet_rx) = unbounded();
        udp.receive_channel = Some(packet_rx);
        let (send, outgoing) = crossbeam_channel::bounded(0);
        udp.send_channel = Some(send);
        let (finish_worker, worker_wait) = unbounded::<()>();
        for slot in [
            &mut udp.receiver_handle,
            &mut udp.resender_handle,
            &mut udp.sender_handle,
        ] {
            let wait = worker_wait.clone();
            *slot = Some(thread::spawn(move || {
                let _ = wait.recv();
            }));
        }
        control.send(success(1)).unwrap();
        let alive = udp.alive.clone();
        let wake = udp.idle_wait.notifier();

        thread::scope(|scope| {
            scope.spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(2);
                // An operation is not available on a rendezvous receiver
                // without a sender. Wait for login_start's send *without*
                // accepting it, so its initial alive reset has happened.
                let mut select = crossbeam_channel::Select::new();
                select.recv(&outgoing);
                select.ready_deadline(deadline).unwrap();
                control
                    .send(ChannelData {
                        generation: 0,
                        state: State::Stop,
                        data: vec![],
                    })
                    .unwrap();
                packet_tx.send(vec![1, 2, 3]).unwrap();
                set_and_wake(&alive, &wake);
                assert!(outgoing.recv_deadline(deadline).unwrap().1);
            });
            assert!(matches!(udp.start(), State::Stop));
            assert!(udp.alive.load(Ordering::Acquire));
            assert_eq!(
                udp.receive_channel.as_ref().unwrap().try_recv().unwrap(),
                vec![1, 2, 3]
            );
        });
        drop(finish_worker);
    }

    #[test]
    fn next_login_does_not_reuse_checksum_from_previous_session() {
        let settings = Settings::default();
        let (tx, rx) = unbounded();
        let (mut udp, outgoing) = fixture(&settings, rx);
        tx.send(success(1)).unwrap();
        udp.login_start();
        outgoing.try_recv().unwrap();
        // An unpark token is not authentication; STOP must terminate the wait.
        thread::current().unpark();
        tx.send(ChannelData {
            generation: 0,
            state: State::Stop,
            data: vec![],
        })
        .unwrap();
        tx.send(success(2)).unwrap();
        udp.login_start();
        assert!(udp.stop.load(Ordering::Acquire));
        assert!(outgoing.try_recv().is_err());
        udp.stop.store(false, Ordering::Release);
        udp.login_start();
        assert_eq!(udp.data.read().unwrap().cks_md5, vec![2; 16]);
        assert!(outgoing.try_recv().is_ok());
    }

    #[test]
    fn dropping_process_cancels_idle_sender_and_parked_resender() {
        let settings = Settings::default();
        let (_tx, rx) = unbounded();
        let (mut udp, _) = fixture(&settings, rx);
        udp.start_send_thread();
        let started = Instant::now();
        // Exercise workers after they have had a chance to enter idle waits,
        // not only the easier case where quit is set before either starts.
        thread::sleep(Duration::from_millis(30));
        drop(udp);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}

#[test]
fn test() {
    dbg!(encoding_rs::GB18030.decode_with_bom_removal(hex::decode("d7d432303139c4ea39d4c23239c8d5c6f0a3acc8e7d0e8d4dacee5c9bdd0a3c7f8b0ecc0edcdf8c2e7d6d0d0c4cfe0b9d8d2b5cef1a3acc7ebd2c6b2bdd6c1cee5c9bdd0a3c7f831bac5c2a5caa6c9fab7fecef1d6d0d0c4d2bbc2a5b6abb2e0b4f3ccfc31d6c135bac5b4b0bfdaa1a3cfeacfb8d0c5cfa2c7ebbcfb687474703a2f2f7765622e736375742e6564752e636e2f323031392f303932352f633135323835613333353931312f706167652e68746d00").unwrap().as_slice()));
    dbg!(encoding_rs::GB18030.decode_with_bom_removal(hex::decode("d6c2d0a3d4b0cdf8d3c3bba7a3accfd6d2d1b7a2b2bcc6bbb9fbb5e7c4d4d0c2b0e6c8cfd6a4bfcdbba7b6cba3acd6a7b3d6a1be6d61634f532031302e313520436174616c696e61a1bfa3acbfc9b5bd20687474703a2f2f3230322e33382e3139332e36352f20cfc2d4d8a1a3cad7b4ceb0b2d7b0c7b0a3acd0e8cfc8b6cfbfaad3d0cfdfc1acbdd3bbf2b0ceb3f6cdf8cfdfa3acc8bbbaf3b5c7c2bdcedecfdfcdf8c2e7a3acd4d9bdf8d0d0b0b2d7b0a1a3c8e7c4fad3d0c6e4cbfcd2c9cecaa3acbbb6d3add6").unwrap().as_slice()));
}
