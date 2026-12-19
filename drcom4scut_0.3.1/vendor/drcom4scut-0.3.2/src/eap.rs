use crate::session::{Context, SessionStatus};
use std::cmp::min;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use bytes::{Buf, BufMut, Bytes, BytesMut};
use chrono::Local;
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use log::{debug, error, info, warn};
use md5::Digest;
use pnet_base::MacAddr;

use crate::device::Device;
use crate::eap::packet::*;
use crate::eap_relay::EapRelay;
use crate::settings::Settings;
use crate::util::{ChannelData, IdleWait, State, ip_to_vec, set_and_wake};

mod packet;
pub(crate) use packet::logoff_frame;

const MULTICAST_MAC: MacAddr = MacAddr(0x01, 0x80, 0xc2, 0x00, 0x00, 0x03);

/// How to react to an EAP Notification message.
enum NotificationAction {
    /// Informational message only; keep the session alive.
    Continue,
    /// Fatal account/state problem; stop and reconnect later.
    Stop,
    /// Not allowed to access the internet now; sleep until next scheduled time.
    Sleep,
}

#[derive(Default, PartialEq, Eq, Hash, Clone)]
struct ProcessData {
    ip: Vec<u8>,
    md5_extra_data: Vec<u8>,
    md5: Vec<u8>,
    response_identity_packet: Option<Vec<u8>>,
}

pub struct Process<'a> {
    eth_header: EthernetHeader,
    settings: &'a Settings,
    device: Arc<Device>,
    relay: Arc<EapRelay>,
    auth_valid: bool,
    timeout: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
    data: ProcessData,
    idle_wait: IdleWait,
    ctx: Context,
    receive_channel: Option<Receiver<Vec<u8>>>,
    send_channel: Option<Sender<(Vec<u8>, bool)>>,
    send_ts: Arc<AtomicI64>,
    cancel_resend: Arc<AtomicBool>,
    receiver_handle: Option<JoinHandle<()>>,
    resender_handle: Option<JoinHandle<()>>,
    sender_handle: Option<JoinHandle<()>>,
    heartbeat_handle: Option<JoinHandle<()>>,
}

impl Process<'_> {
    pub fn new(settings: &Settings, device: Arc<Device>, relay: Arc<EapRelay>) -> Process<'_> {
        Process {
            eth_header: EthernetHeader {
                destination: MULTICAST_MAC,
                source: device.mac,
                ethernet_type: ethernet_types::IEEE8021X,
            },
            data: ProcessData {
                ip: ip_to_vec(&device.ip_net.ip()),
                ..Default::default()
            },
            relay,
            auth_valid: false,
            timeout: Arc::new(AtomicU8::new(0)),
            stop: Arc::new(AtomicBool::new(false)),
            quit: Arc::new(AtomicBool::new(false)),
            settings,
            device,
            idle_wait: IdleWait::new(),
            ctx: Context::detached(),
            receive_channel: None,
            send_channel: None,
            send_ts: Arc::new(AtomicI64::new(0)),
            cancel_resend: Arc::new(AtomicBool::new(true)),
            receiver_handle: None,
            resender_handle: None,
            sender_handle: None,
            heartbeat_handle: None,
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
        let device = self.device.clone();
        self.receiver_handle = Some(
            match self.ctx.spawn("EAP-Receiver", move || {
                let duration = Duration::from_millis(interval as u64);
                let mut cnt = 0;
                loop {
                    if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                        debug!("EAP-Receiver thread quit!");
                        return;
                    }
                    if stop.load(Ordering::Relaxed) {
                        thread::park();
                        continue;
                    }
                    match device.receive_eapol() {
                        Ok(frame) => {
                            cnt = 0;
                            if let Some(v) = frame {
                                if tx.send(v).is_err() {
                                    error!("Unexpected! Receive channel is disconnected!");
                                    set_and_wake(&quit, &wake);
                                }
                            }
                        }
                        Err(e) => {
                            if ctx.cancelled() || quit.load(Ordering::Acquire) {
                                return;
                            }
                            ctx.event(SessionStatus::Recovering);
                            error!("Receive error: {e}");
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
        let resender_handle = match self.ctx.spawn("EAP-Resender", move || {
            loop {
                if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                    debug!("EAP-Resender thread quit!");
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
        let device = self.device.clone();
        let count = self.settings.retry.count;
        let interval = self.settings.retry.interval;
        let send_ts = self.send_ts.clone();
        let cancel_resend = self.cancel_resend.clone();
        self.sender_handle = Some(
            match self.ctx.spawn("EAP-Sender", move || {
                let duration = Duration::from_millis(interval as u64);
                let mut data = Vec::new();
                let mut resend = false;
                loop {
                    if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                        debug!("EAP-Sender thread quit!");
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
                        Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                        Err(_) => {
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

                        match device.send(data.clone()) {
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
        let mut data = data;
        let l = 96usize.saturating_sub(data.len());
        if l > 0 {
            data.extend_from_slice(&[0u8].repeat(l));
        }
        debug!("Will blocking send...");
        let channel = self.send_channel.as_ref().unwrap();
        if channel.send((data, resend)).is_err() {
            self.quit.store(true, Ordering::Release);
            error!("Unexpected! Send channel is disconnected!");
            return;
        }
        debug!("Sent.");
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
        let mut ret = false;
        while !self.ctx.cancelled() && !self.stop.load(Ordering::Acquire) {
            if self.ctx.cancelled() || self.quit.load(Ordering::Acquire) {
                debug!("EAP-Process thread quit!");
                self.relay.publish(ChannelData {
                    state: State::Quit,
                    data: Vec::new(),
                });
                self.device.wake_receiver();
                return State::Quit;
            }
            // Health check: a worker thread that finished without quit being
            // set has died unexpectedly (e.g. panicked); quit and reconnect.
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
                error!("Worker thread died unexpectedly, restarting EAP process.");
                self.quit.store(true, Ordering::Release);
                continue;
            }
            let raw = match self.receive() {
                Some(v) => v,
                None => {
                    if !self.quit.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
                        self.idle_wait
                            .wait(self.receive_channel.as_ref().unwrap(), None);
                    }
                    continue;
                }
            };
            let bytes = &mut Bytes::copy_from_slice(&raw[..]);
            let header = Header::from_bytes(bytes);
            // check ethernet header
            if header.ethernet_header.is_none() {
                continue;
            }
            let eth_header = header.ethernet_header.unwrap();
            if eth_header.ethernet_type != ethernet_types::IEEE8021X
                || !eth_header.is_send_to(&self.eth_header)
            {
                continue;
            }
            // check eapol header
            if header.eapol_header.is_none() {
                continue;
            }
            let eapol_header = header.eapol_header.unwrap();
            if eapol_header.version != 1 {
                continue;
            }
            match eapol_header.eapol_type {
                eapol_types::EAP_PACKET => {
                    // check eap header
                    if header.eap_header.is_none() {
                        continue;
                    }

                    let eap_header = header.eap_header.unwrap();
                    match eap_header.code {
                        eap_codes::REQUEST => {
                            if eap_header.eap_type.is_none() {
                                continue;
                            }
                            match eap_header.eap_type.unwrap() {
                                EAPType::Identity => {
                                    self.on_request_identity(&eth_header, &eap_header)
                                }
                                EAPType::Notification => {
                                    match self.on_request_notification(&eap_header, bytes) {
                                        NotificationAction::Sleep => {
                                            ret = true;
                                            self.ctx.schedule(self.settings.time);
                                            self.relay.publish(ChannelData {
                                                state: State::Sleep,
                                                data: Vec::new(),
                                            });
                                            self.stop.store(true, Ordering::Release);
                                        }
                                        NotificationAction::Stop => {
                                            self.stop.store(true, Ordering::Release);
                                        }
                                        NotificationAction::Continue => {}
                                    }
                                }
                                EAPType::Md5Challenge => {
                                    self.on_request_md5_challenge(&eap_header, bytes)
                                }
                            }
                        }
                        eap_codes::RESPONSE => {
                            error!("Unexpected packet received: RESPONSE");
                        }
                        eap_codes::SUCCESS => self.on_success(),
                        eap_codes::FAILURE => {
                            // Login's initial Logoff can legitimately receive FAILURE.
                            if self.auth_valid {
                                self.auth_valid = false;
                                self.ctx.event(SessionStatus::Recovering);
                                self.relay.publish(ChannelData {
                                    state: State::Stop,
                                    data: Vec::new(),
                                });
                            }
                            debug!("Received: FAILURE");
                        }
                        _ => error!("Unexpected packet EAP Code: {}", eap_header.code.0),
                    }
                }
                eapol_types::EAPOL_START => {
                    error!("Unexpected packet received: EAPOL_START");
                }
                eapol_types::EAPOL_LOGOFF => {
                    error!("Unexpected packet received: EAPOL_LOGOFF");
                }
                _ => error!(
                    "Unexpected packet EAPOL Type: {}",
                    eapol_header.eapol_type.0
                ),
            }
        }
        self.device.wake_receiver();
        if ret { State::Sleep } else { State::Stop }
    }

    #[inline]
    fn login_start(&mut self) {
        self.timeout.store(0, Ordering::Release);
        self.data.response_identity_packet = None;
        if self.auth_valid {
            self.auth_valid = false;
            self.relay.publish(ChannelData {
                state: State::Stop,
                data: Vec::new(),
            });
        }
        self.relay.begin_authentication();
        self.send_logoff();
        if self.ctx.wait(Duration::from_secs(2)) {
            return;
        }
        self.send_start();
    }

    fn on_request_identity(&mut self, eth_header: &EthernetHeader, eap_header: &EAPHeader) {
        self.cancel_resend();
        self.timeout.store(0, Ordering::Release);
        if let Some(ref mut v) = self.data.response_identity_packet {
            v[19] = eap_header.identifier;
            let v = v.clone();
            self.ctx.event(SessionStatus::Authenticated);
            info!("Send Heartbeat(Response, Identity) packet.");
            self.send(v, false);
        } else if eap_header.identifier > 1 {
            warn!("Maybe you have been login.");
            self.login_start()
        } else {
            self.eth_header.destination = eth_header.source;
            self.send_response_identity(eap_header)
        }
    }

    fn on_request_notification(
        &mut self,
        eap_header: &EAPHeader,
        bytes: &mut Bytes,
    ) -> NotificationAction {
        let Some(payload_len) = (eap_header.length as usize).checked_sub(5) else {
            error!("NOTIFICATION: EAP length < 5, drop.");
            return NotificationAction::Continue;
        };
        if bytes.len() < payload_len {
            error!("NOTIFICATION: Unexpected payload!");
            return NotificationAction::Continue;
        }
        self.cancel_resend();
        let s = match String::from_utf8(bytes.split_to(payload_len).to_vec()) {
            Ok(s) => s,
            Err(_) => {
                error!("NOTIFICATION: Parse string failed!");
                return NotificationAction::Continue;
            }
        };

        if let Some(s) = s.strip_prefix("userid error") {
            if let Ok(x) = i32::from_str(s) {
                match x {
                    1 => error!("Account does not exist."),
                    2 | 3 => error!("Username or password invalid."),
                    4 => error!("This account might be expended."),
                    _ => (),
                }
            }
            NotificationAction::Stop
        } else if let Some(s) = s.strip_prefix("Authentication Fail ErrCode=") {
            if let Ok(x) = i32::from_str(s) {
                match x {
                    0 => error!("Username or password invalid."),
                    5 => error!("This account is suspended."),
                    9 => error!("This account might be expended."),
                    11 => error!("You are not allowed to perform a radius authentication."),
                    16 => {
                        error!("You are not allowed to access the internet now.");
                        return NotificationAction::Sleep;
                    }
                    30 | 63 => error!("No more time available for this account."),
                    _ => (),
                }
            }
            NotificationAction::Stop
        } else if s.strip_prefix("AdminReset").is_some() {
            error!("AdminReset.");
            NotificationAction::Stop
        } else if s.strip_prefix("Mac, IP, NASip, PORT").is_some() {
            error!("You are not allowed to login using current IP/MAC address.");
            NotificationAction::Stop
        } else if s.strip_prefix("flowover").is_some() {
            error!("Data usage has reached the limit.");
            NotificationAction::Continue
        } else if s.strip_prefix("In use").is_some() {
            error!("This account is in use.");
            NotificationAction::Continue
        } else {
            NotificationAction::Continue
        }
    }

    fn on_request_md5_challenge(&mut self, eap_header: &EAPHeader, bytes: &mut Bytes) {
        let Some(payload_len) = (eap_header.length as usize).checked_sub(5) else {
            error!("MD5 Challenge: EAP length < 5, drop.");
            return;
        };
        if bytes.len() < payload_len {
            error!("MD5 Challenge: Unexpected payload!");
        } else {
            self.cancel_resend();
            self.send_response_md5_challenge(eap_header, bytes)
        }
    }

    fn on_success(&mut self) {
        self.cancel_resend();
        self.ctx.event(SessionStatus::Authenticated);
        info!("802.1X Authorization success!");
        // notify UDP process should start
        self.auth_valid = true;
        self.relay.publish(ChannelData {
            state: State::Success,
            data: self.data.md5.clone(),
        });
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
        let timeout = self.timeout.clone();
        let eap_timeout = self.settings.heartbeat.eap_timeout;
        let count = min(self.settings.retry.count, u8::MAX as i32) as u8;
        let relay = self.relay.clone();
        self.heartbeat_handle = Some(
            match self.ctx.spawn("EAP-Heartbeat", move || {
                let duration = Duration::from_secs(eap_timeout as u64);
                loop {
                    if ctx.cancelled() || quit.load(Ordering::Relaxed) {
                        debug!("EAP-Heartbeat thread quit!");
                        return;
                    }
                    if stop.load(Ordering::Relaxed) {
                        thread::park();
                        continue;
                    }
                    if ctx.wait_worker(&quit, duration) {
                        return;
                    }
                    let cnt = timeout.load(Ordering::Relaxed);
                    if cnt > count {
                        error!(
                            "Heartbeat timeout! No Request, Identity packet received for {}s.",
                            eap_timeout * cnt as i32
                        );
                        set_and_wake(&stop, &wake);
                        ctx.event(SessionStatus::Recovering);
                        relay.publish(ChannelData {
                            state: State::Stop,
                            data: Vec::new(),
                        });
                    }
                    timeout.store(cnt.saturating_add(1), Ordering::Relaxed);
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

    fn send_logoff(&mut self) {
        info!("Send Logoff packet.");
        self.eth_header.destination = MULTICAST_MAC;
        self.send(packet::logoff_frame(self.eth_header.source), false)
        // Failure
    }

    fn send_start(&mut self) {
        info!("Send Start packet.");
        let data = &mut BytesMut::with_capacity(96);
        self.eth_header.destination = MULTICAST_MAC;
        self.eth_header.append_to(data);
        EAPOL_HEADER_START.append_to(data);
        self.send(data.to_vec(), true)
        // Request, Identity
    }

    fn send_response_identity(&mut self, eap_header: &EAPHeader) {
        info!("Send Response, Identity packet.");
        let payload = &mut BytesMut::with_capacity(96);
        payload.put(self.settings.username.as_bytes());
        payload.put(&self.settings.data.response_identity.unknown[..]);
        payload.put(&self.data.ip[..]);
        let length = payload.len() as u16 + 5;
        let data = &mut BytesMut::with_capacity(96);
        self.eth_header.append_to(data);
        EAPOLHeader {
            version: 1,
            eapol_type: eapol_types::EAP_PACKET,
            length,
        }
        .append_to(data);
        EAPHeader {
            code: eap_codes::RESPONSE,
            identifier: eap_header.identifier,
            length,
            eap_type: Some(EAPType::Identity),
        }
        .append_to(data);
        data.put(payload);
        self.data.response_identity_packet = Some(data.to_vec());
        self.send(data.to_vec(), true)
        // Request, MD5-Challenge
    }

    fn send_response_md5_challenge(&mut self, eap_header: &EAPHeader, bytes: &mut Bytes) {
        info!("Send Response, MD5-Challenge packet.");
        if bytes.is_empty() {
            error!("MD5 Challenge: empty payload, drop.");
            return;
        }
        let md5_size = bytes.get_u8() as usize;
        if bytes.len() < md5_size {
            error!("MD5 Challenge: truncated md5 value, drop.");
            return;
        }
        let md5_value = bytes.split_to(md5_size).to_vec();
        let Some(extra_len) = (eap_header.length as usize).checked_sub(md5_size + 6) else {
            error!("MD5 Challenge: invalid length field, drop.");
            return;
        };
        let extra_len = extra_len.min(bytes.len());
        self.data.md5_extra_data = bytes.split_to(extra_len).to_vec();
        let md5 = &md5::Md5::digest(&{
            let mut not_encrypt =
                BytesMut::with_capacity(1 + self.settings.password.len() + md5_value.len());
            not_encrypt.put_u8(eap_header.identifier);
            not_encrypt.put(self.settings.password.as_bytes());
            not_encrypt.put(&md5_value[..]);
            not_encrypt
        })[..];
        self.data.md5 = md5.to_vec();
        let payload = &mut BytesMut::with_capacity(96);
        payload.put_u8(md5.len() as u8);
        payload.put(md5);
        payload.put(self.settings.username.as_bytes());
        payload.put(&self.settings.data.response_md5_challenge.unknown[..]);
        payload.put(&self.data.ip[..]);
        let data = &mut BytesMut::with_capacity(96);
        self.eth_header.append_to(data);
        let length = payload.len() as u16 + 5;
        EAPOLHeader {
            version: 1,
            eapol_type: eapol_types::EAP_PACKET,
            length,
        }
        .append_to(data);
        EAPHeader {
            code: eap_codes::RESPONSE,
            identifier: eap_header.identifier,
            length,
            eap_type: Some(EAPType::Md5Challenge),
        }
        .append_to(data);
        data.put(payload);
        self.send(data.to_vec(), true)
        // Success
    }
}

impl Drop for Process<'_> {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        self.ctx.wake_workers();
        self.device.wake_receiver();
        self.send_channel.take();
        for h in [
            &self.receiver_handle,
            &self.resender_handle,
            &self.sender_handle,
            &self.heartbeat_handle,
        ]
        .into_iter()
        .flatten()
        {
            h.thread().unpark();
        }
        for h in [
            &mut self.receiver_handle,
            &mut self.resender_handle,
            &mut self.sender_handle,
            &mut self.heartbeat_handle,
        ]
        .into_iter()
        .filter_map(Option::take)
        {
            if h.join().is_err() {
                self.ctx.fail();
            }
        }
    }
}

#[test]
fn test_md5_calc() {
    let mut data = BytesMut::new();
    data.put_u8(0);
    data.put("qwert12345".as_bytes());
    data.put(&hex::decode("ff62b079ca26d283ca26d28300000000").unwrap()[..]);
    let r = hex::encode(md5::Md5::digest(&data)).to_lowercase();
    assert_eq!(&r, "313a3758ad589ce03dc6af0371c31239");
}
