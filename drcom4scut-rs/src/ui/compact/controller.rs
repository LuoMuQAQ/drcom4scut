//! Hidden, lightweight controller. It owns every piece of background state and
//! never allocates painting resources. All OS calls that can re-enter a window
//! procedure run without holding a `RefCell` borrow.

use std::cell::RefCell;
use std::sync::Once;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetWindowLongPtrW, IsWindow,
    KillTimer, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetTimer, SetWindowLongPtrW, GWLP_USERDATA, IDYES, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK,
    MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_NCDESTROY,
    WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::controller::ReconnectBackoff;
use crate::legacy_core;
use drcom_core::{SessionConfig, SessionManager, SessionOutcome};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use crate::health::{status_view, HealthMonitor};
use crate::model::{Adapter, LinkState, Settings};
use crate::platform;
use crate::{adapters, paths, settings};

use super::{
    window, PREVIEW_BLOCK_CONNECT, PREVIEW_CMD_CLEAR_FIELDS, PREVIEW_CMD_OPEN_SETTINGS,
    PREVIEW_RETRY_SESSION, PREVIEW_TRAY_UNAVAILABLE, PREVIEW_STATE_CONNECTING,
    PREVIEW_STATE_DEGRADED, PREVIEW_STATE_ERROR, PREVIEW_STATE_FIRST_USE, PREVIEW_STATE_OFFLINE,
    PREVIEW_STATE_ONLINE, PREVIEW_STATE_WAITING, WM_APP_CONNECT, WM_APP_DISCONNECT, WM_APP_EXIT,
    WM_APP_OPEN, WM_APP_PREVIEW, WM_APP_STATE, WM_APP_UI_PREVIEW,
};
use crate::ui::tray::Tray;
use crate::ui::winutil;

const CONTROLLER_CLASS: PCWSTR = w!("DrcomNativeController");
const TIMER_POLL: usize = 1;
const TIMER_MS: u32 = 2000;
const STOP_POLL_MS: u32 = 50;
const WM_APP_SESSION: u32 = super::WM_APP_STATE + 2;
const WM_APP_INITIALIZE: u32 = super::WM_APP_STATE + 3;
const TIMER_PREVIEW: usize = 2;
const TIMER_PREVIEW_TRAY: usize = 3;
const TIMER_PREFERENCES: usize = 4;

type Cell = RefCell<Controller>;

/// Non-secret immutable snapshot handed to the UI thread.
#[derive(Clone, Debug)]
pub(super) struct ViewModel {
    pub preview: bool,
    pub link_state: LinkState,
    pub status_title: String,
    pub status_detail: String,
    pub active: bool,
    pub stopping: bool,
    pub connect_enabled: bool,
    /// auto_login, remember_password, start_with_windows, minimize_to_tray.
    pub toggles: [bool; 4],
    pub account: String,
    pub adapter_name: String,
    pub adapter_sel: i32,
    pub minimize_to_tray: bool,
    pub preview_theme: Option<bool>,
    pub preview_dpi: Option<u32>,
    pub preview_work: Option<(i32, i32)>,
}

/// Initial text for the two native EDIT controls. A non-remembered password is
/// deliberately not restored into the window even though the controller keeps
/// the runtime credential for an active session's reconnects.
pub(super) struct InitialFields {
    pub username: String,
    pub password: String,
}

#[derive(Clone, Default)]
pub(super) struct Draft {
    pub username: String,
    pub password: String,
    pub password_edited: bool,
}

impl Draft {
    fn missing_field(&self) -> Option<&'static str> {
        drcom_core::validate_credentials(self.username.trim(), &self.password).err()
    }
}

#[derive(PartialEq, Eq)]
enum StartGate {
    Ready,
    Blocked,
    Busy,
}

enum StartProbe {
    Ready(Option<Adapter>),
    WaitingNetwork,
    Blocked(&'static str),
    Cancelled,
    Stale,
}

fn check_start_network(chosen: Option<&Adapter>, current: &[Adapter]) -> StartProbe {
    if !adapters::connection_available(chosen, current) {
        return StartProbe::WaitingNetwork;
    }
    StartProbe::Ready(
        chosen
            .and_then(|a| adapters::match_identity(&a.id, &a.mac, current))
            .map(|index| current[index].clone()),
    )
}

fn session_config(
    credentials: Draft,
    adapter: Option<Adapter>,
    config_file: std::path::PathBuf,
    data_root: std::path::PathBuf,
) -> SessionConfig {
    let adapter_id = adapter
        .as_ref()
        .map(|a| a.id.clone())
        .filter(|id| !id.is_empty());
    let mac = adapter.map(|a| a.mac).filter(|mac| !mac.is_empty());
    SessionConfig {
        username: credentials.username,
        password: credentials.password,
        mac,
        adapter_id,
        config_file,
        data_root,
    }
}

const TRAY_RECOVERY_FAILURES: u8 = 3;

pub(super) struct Controller {
    preview: bool,
    preview_theme: Option<bool>,
    preview_dpi: Option<u32>,
    preview_work: Option<(i32, i32)>,
    preview_tray_unavailable: bool,
    preview_open_settings: bool,
    silent_start: bool,
    initializing: bool,
    init_job: Option<std::thread::JoinHandle<Initialization>>,
    init_cancel: Arc<AtomicBool>,
    settings_ready: bool,
    exiting: bool,
    exit_started: bool,
    exit_deadline: Option<Instant>,
    opening_ui: bool,
    ui: HWND,
    settings: Settings,
    pending_save: Option<PreferenceWrite>,
    pending_hide: Option<HWND>,
    // The EDITs own the draft. The session survives window destruction and
    // owns the credentials used by every retry until the user cancels it.
    session: Option<Draft>,
    adapters: Vec<Adapter>,
    adapter_sel: i32,
    link_state: LinkState,
    status_title: String,
    status_detail: String,
    starting: bool,
    start_probe: Option<std::thread::JoinHandle<StartProbe>>,
    probe_adapter: (String, String),
    next_network_probe: Option<Instant>,
    intent_revision: u64,
    probe_revision: u64,
    connect_enabled: bool,
    manager: SessionManager,
    stopping: Option<Instant>,
    session_wake: Arc<AtomicBool>,
    tray: Option<Tray>,
    tray_busy: bool,
    recover_tray: bool,
    tray_failures: u8,
    backoff: ReconnectBackoff,
    health: Option<HealthMonitor>,
}

impl Controller {
    fn new(preview: bool) -> Self {
        let mut c = Self {
            preview,
            preview_theme: None,
            preview_dpi: None,
            preview_work: None,
            preview_tray_unavailable: false,
            preview_open_settings: false,
            silent_start: false,
            initializing: !preview,
            init_job: None,
            init_cancel: Arc::new(AtomicBool::new(false)),
            settings_ready: preview,
            exiting: false,
            exit_started: false,
            exit_deadline: None,
            opening_ui: false,
            ui: HWND(std::ptr::null_mut()),
            settings: Settings::default(),
            pending_save: None,
            pending_hide: None,
            session: None,
            adapters: Vec::new(),
            adapter_sel: 0,
            link_state: LinkState::Offline,
            status_title: "未连接".into(),
            status_detail: "未连接".into(),
            starting: false,
            start_probe: None,
            probe_adapter: Default::default(),
            next_network_probe: None,
            intent_revision: 0,
            probe_revision: 0,
            connect_enabled: preview,
            manager: SessionManager::default(),
            stopping: None,
            session_wake: Arc::new(AtomicBool::new(false)),
            tray: None,
            tray_busy: false,
            recover_tray: false,
            tray_failures: 0,
            backoff: ReconnectBackoff::new(),
            health: None,
        };
        if preview {
            c.init_preview_options();
        } else {
            c.silent_start = platform::is_autostart_launch();
        }
        c
    }

    fn init_preview_options(&mut self) {
        let args: Vec<String> = std::env::args().collect();
        self.silent_start = args.iter().any(|a| a == "--preview-silent");
        self.preview_tray_unavailable = args.iter().any(|a| a == "--preview-no-tray");
        if args.iter().any(|a| a == "--preview-dark") {
            self.preview_theme = Some(true);
        } else if args.iter().any(|a| a == "--preview-light") {
            self.preview_theme = Some(false);
        }
        for arg in &args {
            if let Some(v) = arg.strip_prefix("--preview-theme=") {
                match v {
                    "dark" => self.preview_theme = Some(true),
                    "light" => self.preview_theme = Some(false),
                    "system" => self.preview_theme = None,
                    _ => {}
                }
            }
            if let Some(v) = arg.strip_prefix("--preview-dpi=") {
                if let Ok(dpi) = v.parse::<u32>() {
                    if (96..=288).contains(&dpi) {
                        self.preview_dpi = Some(dpi);
                    }
                }
            }
            if let Some(v) = arg.strip_prefix("--preview-work=") {
                if let Some((w, h)) = v.split_once(['x', 'X']) {
                    if let (Ok(w), Ok(h)) = (w.parse::<i32>(), h.parse::<i32>()) {
                        if w > 0 && h > 0 {
                            self.preview_work = Some((w, h));
                        }
                    }
                }
            }
        }

        self.adapters = vec![
            Adapter {
                id: "preview-eth0".into(),
                mac: "00:11:22:33:44:55".into(),
                name: "以太网".into(),
                is_up: true,
                has_ipv4_gateway: true,
            },
            Adapter {
                id: "preview-eth1".into(),
                mac: "00:11:22:33:44:66".into(),
                name: "以太网 2 · USB LAN".into(),
                is_up: false,
                has_ipv4_gateway: false,
            },
        ];
        self.settings = Settings {
            mac: self.adapters[0].mac.clone(),
            username: "202612345678".into(),
            password: "demo2026".into(),
            auto_login: false,
            remember_password: true,
            adapter_id: self.adapters[0].id.clone(),
            start_with_windows: false,
            minimize_to_tray: false,
        };
        self.adapter_sel = 1;
        self.link_state = LinkState::Offline;
        self.status_title = "未连接".into();
        self.status_detail = "未连接".into();
        self.connect_enabled = true;

        let state = args
            .iter()
            .find_map(|a| a.strip_prefix("--preview-state=").map(str::to_owned))
            .unwrap_or_else(|| "offline".into());
        match state.as_str() {
            "first" | "first-use" | "first_use" => {
                self.settings.username.clear();
                self.settings.password.clear();
                self.settings.adapter_id.clear();
                self.settings.mac.clear();
                self.adapter_sel = 0;
            }
            "settings" => {
                self.preview_open_settings = true;
            }
            "settings-first" => {
                self.preview_open_settings = true;
                self.settings.username.clear();
                self.settings.password.clear();
                self.settings.adapter_id.clear();
                self.settings.mac.clear();
                self.adapter_sel = 0;
            }
            "connecting" | "busy" => {
                self.link_state = LinkState::Connecting;
                self.status_title = "正在连接".into();
                self.status_detail = "正在认证校园网".into();
            }
            "online" => {
                self.link_state = LinkState::Online;
                self.status_title = "已连接".into();
                self.status_detail = "校园网认证成功".into();
            }
            "waiting" => {
                self.link_state = LinkState::Waiting;
                self.status_title = "等待网络".into();
                self.status_detail = "网络可用后自动连接".into();
            }
            "degraded" => {
                self.link_state = LinkState::Degraded;
                self.status_title = "正在恢复".into();
                self.status_detail = "正在自动重新连接".into();
            }
            "error" => {
                self.link_state = LinkState::Error;
                self.status_title = "连接失败".into();
                self.status_detail = "请检查学号和密码".into();
            }
            _ => {}
        }
        if matches!(self.link_state, LinkState::Connecting | LinkState::Online | LinkState::Waiting | LinkState::Degraded) {
            self.session = Some(self.saved_credentials());
        }
    }

    fn selected_adapter(&self) -> Option<&Adapter> {
        if self.adapter_sel <= 0 {
            None
        } else {
            self.adapters.get((self.adapter_sel - 1) as usize)
        }
    }

    fn refresh_adapters(&mut self, mut fresh: Vec<Adapter>) {
        let id = &self.settings.adapter_id;
        let mac = &self.settings.mac;
        self.adapter_sel = if id.is_empty() && mac.is_empty() {
            0
        } else if let Some(chosen) = adapters::match_identity(id, mac, &fresh) {
            chosen as i32 + 1
        } else {
            fresh.push(Adapter {
                id: id.clone(), mac: mac.clone(),
                name: self.selected_adapter().map(|a| a.name.clone()).unwrap_or_else(|| "已选网卡".into()),
                is_up: false, has_ipv4_gateway: false,
            });
            fresh.len() as i32
        };
        self.adapters = fresh;
    }

    fn adapter_name(&self) -> String {
        self.selected_adapter()
            .map(Adapter::display_name)
            .unwrap_or_else(|| "自动选择".into())
    }

    fn is_active(&self) -> bool {
        self.session.is_some()
    }

    fn start_gate(&self, retry: bool) -> StartGate {
        if self.exiting
            || self.starting
            || self.stopping.is_some()
            || self.is_active() != retry
            || self.manager.active().is_some()
        {
            StartGate::Busy
        } else if !self.connect_enabled || self.initializing || !self.settings_ready {
            StartGate::Blocked
        } else {
            StartGate::Ready
        }
    }

    fn saved_credentials(&self) -> Draft {
        Draft {
            username: self.settings.username.clone(),
            password: if self.settings.remember_password {
                self.settings.password.clone()
            } else {
                String::new()
            },
            password_edited: false,
        }
    }

    fn auto_login_credentials(&self) -> Option<Draft> {
        let draft = self.saved_credentials();
        (self.settings.auto_login && draft.missing_field().is_none()).then_some(draft)
    }

    fn begin_session(&mut self, draft: Draft) {
        self.session = Some(draft);
        self.backoff.reset();
        self.next_network_probe = None;
        self.intent_revision = self.intent_revision.wrapping_add(1);
    }

    fn waiting_for_network(&self, now: Instant) -> bool {
        self.probe_adapter == (self.settings.adapter_id.clone(), self.settings.mac.clone())
            && self
                .next_network_probe
                .is_some_and(|deadline| now < deadline)
    }

    fn network_probe_ready(&self, now: Instant) -> bool {
        self.start_gate(true) == StartGate::Ready
            && self.pending_save.is_none()
            && !self.waiting_for_network(now)
            && self.backoff.can_attempt(now)
    }

    fn network_probe_waiting(&mut self, now: Instant) {
        self.probe_adapter = (self.settings.adapter_id.clone(), self.settings.mac.clone());
        self.next_network_probe = Some(now + std::time::Duration::from_millis(TIMER_MS.into()));
    }

    fn start_probe_job(
        &mut self,
        now: Instant,
        work: impl FnOnce() -> StartProbe + Send + 'static,
    ) -> std::io::Result<bool> {
        self.start_probe_with(now, || std::thread::Builder::new().spawn(work))
    }

    fn start_probe_with(
        &mut self,
        now: Instant,
        spawn: impl FnOnce() -> std::io::Result<std::thread::JoinHandle<StartProbe>>,
    ) -> std::io::Result<bool> {
        if !self.network_probe_ready(now) {
            return Ok(false);
        }
        let job = match spawn() {
            Ok(job) => job,
            Err(error) => {
                self.session = None;
                self.next_network_probe = None;
                return Err(error);
            }
        };
        self.starting = true;
        self.next_network_probe = None;
        self.probe_adapter = (self.settings.adapter_id.clone(), self.settings.mac.clone());
        self.start_probe = Some(job);
        self.probe_revision = self.intent_revision;
        Ok(true)
    }

    fn take_start_probe(&mut self, now: Instant) -> Option<StartProbe> {
        if !self
            .start_probe
            .as_ref()
            .is_some_and(|job| job.is_finished())
        {
            return None;
        }
        self.starting = false;
        let result = self
            .start_probe
            .take()?
            .join()
            .unwrap_or(StartProbe::Blocked("网络检查线程意外退出"));
        if self.stopping.is_some() || self.exiting || !self.is_active() {
            self.stopping = None;
            return Some(StartProbe::Cancelled);
        }
        if self.probe_revision != self.intent_revision
            || self.probe_adapter != (self.settings.adapter_id.clone(), self.settings.mac.clone())
        {
            return Some(StartProbe::Stale);
        }
        if matches!(result, StartProbe::WaitingNetwork) {
            self.network_probe_waiting(now);
        }
        Some(result)
    }

    /// A manual disconnect cancels intent first. A live manager remains
    /// owned until its worker has actually completed, including during exit.
    fn cancel_intent(&mut self) -> bool {
        self.session = None;
        self.backoff.reset();
        self.health = None;
        self.next_network_probe = None;
        self.intent_revision = self.intent_revision.wrapping_add(1);
        if let Some(core) = self.manager.active() {
            core.request_stop();
            self.stopping.get_or_insert(Instant::now());
        }
        if self.start_probe.is_some() {
            self.stopping.get_or_insert(Instant::now());
        }
        self.stopping.is_some()
    }

    fn reap_session(&mut self, now: Instant) -> Option<(SessionOutcome, bool)> {
        let mut outcome = self.manager.reap()?;
        if self.stopping.is_some() && !self.is_active() {
            outcome = SessionOutcome::Stopped;
        }
        self.stopping = None;
        self.health = None;
        if matches!(
            outcome,
            SessionOutcome::ConfigurationError(_) | SessionOutcome::Rejected(_)
        ) {
            self.session = None;
        }
        let desired = self.is_active() && !self.exiting;
        if desired { self.backoff.record_failure(now); }
        Some((outcome, desired))
    }

    fn record_tray_result(&mut self, available: bool) -> bool {
        if available || !self.recover_tray {
            self.tray_failures = 0;
        } else {
            self.tray_failures = self.tray_failures.saturating_add(1);
        }
        self.tray_failures >= TRAY_RECOVERY_FAILURES
    }

    fn view_model(&self) -> ViewModel {
        ViewModel {
            preview: self.preview,
            link_state: self.link_state,
            status_title: self.status_title.clone(),
            status_detail: self.status_detail.clone(),
            active: self.is_active() || self.manager.active().is_some(),
            stopping: self.is_stopping(),
            connect_enabled: self.connect_enabled && !self.is_stopping() && !self.exiting,
            toggles: [
                self.settings.auto_login,
                self.settings.remember_password,
                self.settings.start_with_windows,
                self.settings.minimize_to_tray,
            ],
            account: self.session.as_ref().map(|s| s.username.clone()).unwrap_or_default(),
            adapter_name: self.adapter_name(),
            adapter_sel: self.adapter_sel,
            minimize_to_tray: self.settings.minimize_to_tray,
            preview_theme: self.preview_theme,
            preview_dpi: self.preview_dpi,
            preview_work: self.preview_work,
        }
    }

    fn initial_fields(&self) -> InitialFields {
        let saved = self.saved_credentials();
        InitialFields {
            username: self.session.as_ref().map_or(saved.username, |s| s.username.clone()),
            password: saved.password,
        }
    }

    fn is_stopping(&self) -> bool {
        self.stopping.is_some() || (!self.is_active() && self.manager.active().is_some())
    }

    fn discard_stale_password(&self, draft: &mut Draft) {
        if draft.username.trim() != self.settings.username && !draft.password_edited {
            draft.password.clear();
        }
    }

    /// Stage a settings write without mutating the session or the last saved
    /// settings. Only accept EDIT contents from the inactive form.
    fn capture(&self, draft: Option<&Draft>) -> Settings {
        let mut next = self.settings.for_persistence();
        if let Some(draft) = draft.filter(|draft| !self.is_active() && draft.username.trim().len() <= drcom_core::MAX_USERNAME_BYTES) {
            let changed_account = next.username != draft.username.trim();
            next.username = draft.username.trim().to_string();
            if next.remember_password {
                if changed_account && !draft.password_edited {
                    next.password.clear();
                } else if draft.password_edited || !draft.password.is_empty() {
                    next.password.clone_from(&draft.password);
                }
            }
        }
        next
    }

    fn settings_with_toggle(&self, index: usize, value: bool, draft: Option<&Draft>) -> Settings {
        let mut next = self.settings.for_persistence();
        match index {
            0 => next.auto_login = value,
            1 => {
                next.remember_password = value;
                if value {
                    if let Some(credentials) = self.session.as_ref() {
                        next.username.clone_from(&credentials.username);
                        next.password.clone_from(&credentials.password);
                    } else if let Some(draft) = draft.filter(|draft| draft.username.trim().len() <= drcom_core::MAX_USERNAME_BYTES) {
                        // A preference write must not rebind an unchanged password
                        // to a different account before the next submit.
                        if draft.password_edited || draft.username.trim() == self.settings.username {
                            next.username = draft.username.trim().to_string();
                            next.password.clone_from(&draft.password);
                        } else {
                            next.password.clear();
                        }
                    }
                } else {
                    next.password.clear();
                }
            }
            2 => next.start_with_windows = value,
            _ => next.minimize_to_tray = value,
        }
        next
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(core) = self.manager.active() { core.request_stop(); }
        self.tray.take();
    }
}

unsafe fn with_ctrl<R>(hwnd: HWND, f: impl FnOnce(&mut Controller) -> R) -> Option<R> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Cell;
    if p.is_null() {
        None
    } else {
        (*p).try_borrow_mut().ok().map(|mut c| f(&mut c))
    }
}

fn taskbar_created_message() -> u32 {
    static MESSAGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

pub(super) unsafe fn create(preview: bool) -> Option<HWND> {
    let instance = GetModuleHandleW(None).ok()?;
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(controller_proc),
            hInstance: instance.into(),
            lpszClassName: CONTROLLER_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    });
    // A non-visible top-level window receives Explorer's TaskbarCreated
    // broadcast, unlike HWND_MESSAGE, and never appears on the taskbar.
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        CONTROLLER_CLASS,
        w!(""),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(instance.into()),
        None,
    )
    .ok()?;
    let cell = Box::into_raw(Box::new(RefCell::new(Controller::new(preview))));
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cell as isize);

    if preview {
        if !with_ctrl(hwnd, |c| c.silent_start).unwrap_or(false) {
            show_ui(hwnd);
        }
    } else {
        // The single-instance guard registers its exit/wake callbacks before
        // the message loop dispatches initialization or automatic connection.
        let _ = PostMessageW(Some(hwnd), WM_APP_INITIALIZE, WPARAM(0), LPARAM(0));
        SetTimer(Some(hwnd), TIMER_POLL, TIMER_MS, None);
    }
    Some(hwnd)
}

// ---------------------------------------------------------------------------
// Window procedure and UI lifecycle
// ---------------------------------------------------------------------------

unsafe extern "system" fn controller_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == taskbar_created_message() {
        maintain_tray(hwnd, true);
        return LRESULT(0);
    }
    match msg {
        WM_TIMER => {
            if wp.0 == TIMER_PREFERENCES {
                finish_preferences(hwnd);
            } else if wp.0 == TIMER_POLL {
                on_timer(hwnd);
            } else if wp.0 == TIMER_PREVIEW {
                on_preview_timer(hwnd);
            } else if wp.0 == TIMER_PREVIEW_TRAY {
                maintain_tray(hwnd, false);
            }
            LRESULT(0)
        }
        WM_APP_SESSION => {
            with_ctrl(hwnd, |c| c.session_wake.store(false, Ordering::Release));
            on_timer(hwnd);
            LRESULT(0)
        }
        WM_APP_INITIALIZE => {
            if with_ctrl(hwnd, |c| c.initializing && !c.exiting) == Some(true) {
                initialize_real(hwnd);
            } else {
                with_ctrl(hwnd, |c| c.initializing = false);
                begin_exit(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_OPEN => {
            show_ui(hwnd);
            LRESULT(0)
        }
        WM_APP_CONNECT => {
            let existing = with_ctrl(hwnd, |c| c.ui).unwrap_or_default();
            // Hidden tray connections use only saved credentials.
            window::mask_password(existing);
            let draft = window::read_draft(existing);
            show_ui(hwnd);
            let _ = user_connect(hwnd, draft);
            LRESULT(0)
        }
        WM_APP_DISCONNECT => {
            disconnect(hwnd);
            LRESULT(0)
        }
        WM_APP_EXIT => {
            begin_exit(hwnd);
            LRESULT(0)
        }
        WM_APP_PREVIEW => {
            if with_ctrl(hwnd, |c| c.preview).unwrap_or(false) {
                preview_message(hwnd, wp.0, lp.0 as usize);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            begin_exit(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ui = with_ctrl(hwnd, |c| {
                let ui = c.ui;
                c.ui = HWND(std::ptr::null_mut());
                ui
            })
            .unwrap_or_default();
            if !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
                let _ = DestroyWindow(ui);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Cell;
            if !p.is_null() {
                drop(Box::from_raw(p));
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) unsafe fn ui_destroyed(ctrl: HWND, ui: HWND) {
    with_ctrl(ctrl, |c| {
        if c.ui == ui {
            c.ui = HWND(std::ptr::null_mut());
        }
    });
}

pub(super) unsafe fn notify_ui(ctrl: HWND) {
    let ui = with_ctrl(ctrl, |c| c.ui).unwrap_or_default();
    if !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
        let _ = PostMessageW(Some(ui), WM_APP_STATE, WPARAM(0), LPARAM(0));
    }
}

unsafe fn show_ui(ctrl: HWND) -> Option<HWND> {
    let existing = with_ctrl(ctrl, |c| {
        c.pending_hide = None;
        c.silent_start = false;
        if c.exiting || c.opening_ui || c.initializing { return None; }
        c.opening_ui = true;
        Some(c.ui)
    }).flatten()?;
    if !existing.0.is_null() && IsWindow(Some(existing)).as_bool() {
        window::activate_existing(existing);
        with_ctrl(ctrl, |c| c.opening_ui = false);
        return Some(existing);
    }
    let created = window::create_ui(ctrl);
    with_ctrl(ctrl, |c| {
        c.opening_ui = false;
        if let Some(ui) = created {
            c.ui = ui;
            c.recover_tray = false;
            c.tray_failures = 0;
        }
    });
    let ui = created?;
    window::reveal_ui(ui);
    if with_ctrl(ctrl, |c| c.preview).unwrap_or(false)
        && with_ctrl(ctrl, |c| c.preview_open_settings).unwrap_or(false)
    {
        with_ctrl(ctrl, |c| c.preview_open_settings = false);
        let _ = PostMessageW(
            Some(ui),
            WM_APP_UI_PREVIEW,
            WPARAM(PREVIEW_CMD_OPEN_SETTINGS),
            LPARAM(0),
        );
    }
    Some(ui)
}

// ---------------------------------------------------------------------------
// Snapshots and UI -> controller requests
// ---------------------------------------------------------------------------

pub(super) unsafe fn snapshot(ctrl: HWND) -> Option<ViewModel> {
    with_ctrl(ctrl, |c| c.view_model())
}

pub(crate) unsafe fn tray_stopping(ctrl: HWND) -> bool {
    with_ctrl(ctrl, |c| c.is_stopping() || c.exiting).unwrap_or(true)
}

pub(super) unsafe fn initial_fields(ctrl: HWND) -> Option<InitialFields> {
    with_ctrl(ctrl, |c| c.initial_fields())
}

/// At most one encrypted write / startup-task change can run at a time.
/// Further clicks update the displayed settings and coalesce into the next save.
struct PreferenceWrite {
    before: Settings,
    writing: Settings,
    job: std::thread::JoinHandle<Result<(), String>>,
}

fn persist_preferences(
    before: &Settings,
    next: &Settings,
    deadline: Instant,
) -> Result<(), String> {
    settings::save(next).map_err(|e| e.message().to_string())?;
    if next.start_with_windows != before.start_with_windows {
        let result = std::env::current_exe().map_err(|e| e.to_string())
            .and_then(|exe| {
                let budget = deadline.saturating_duration_since(Instant::now());
                platform::remove_legacy_run_value();
                if next.start_with_windows {
                    platform::install_with_budget(&exe.to_string_lossy(), budget)
                } else {
                    platform::remove_with_budget(budget)
                }
            });
        if let Err(e) = result {
            return match settings::save(before) {
                Ok(()) => Err(e),
                Err(rollback) => Err(format!("{e}\n恢复原设置失败：{}", rollback.message())),
            };
        }
    }
    Ok(())
}

impl Controller {
    fn prepare_exit(&mut self, draft: Option<&Draft>) -> Option<Settings> {
        // Capture before dropping the session, so hidden form fields cannot
        // overwrite live credentials. Adapter selection already mutated settings.
        let captured = self.settings_ready.then(|| self.capture(draft));
        self.cancel_intent();
        let before = std::mem::replace(&mut self.settings, captured?);
        // An in-flight writer will queue our latest snapshot in collect_save.
        self.pending_save.is_none().then_some(before)
    }

    fn start_save(&mut self, before: Settings, writing: Settings) -> Result<(), String> {
        let (old, new) = (before.clone(), writing.clone());
        let deadline = self
            .exit_deadline
            .unwrap_or_else(|| Instant::now() + std::time::Duration::from_secs(4));
        let job = std::thread::Builder::new()
            .spawn(move || persist_preferences(&old, &new, deadline))
            .map_err(|e| e.to_string())?;
        self.pending_save = Some(PreferenceWrite { before, writing, job });
        Ok(())
    }

    fn rollback_preferences(&mut self, mut saved: Settings) {
        // The user may have selected a different adapter while this write ran.
        saved.adapter_id.clone_from(&self.settings.adapter_id);
        saved.mac.clone_from(&self.settings.mac);
        self.settings = saved;
    }

    fn collect_save(&mut self, wait: bool) -> Result<bool, String> {
        let Some(pending) = &self.pending_save else { return Ok(true); };
        if !wait && !pending.job.is_finished() { return Ok(false); }
        let PreferenceWrite { before, writing, job } = self.pending_save.take().unwrap();
        let result = job.join().unwrap_or_else(|_| Err("设置保存线程意外退出。".into()));
        if let Err(e) = result {
            self.rollback_preferences(before);
            return Err(e);
        }
        if self.settings != writing {
            if let Err(e) = self.start_save(writing.clone(), self.settings.clone()) {
                self.rollback_preferences(writing);
                return Err(e);
            }
            return Ok(false);
        }
        Ok(true)
    }
}

/// Before another writer (connect, hide, exit), drain outstanding work so
/// an older preference snapshot can never overwrite newer credentials.
pub(super) unsafe fn finish_preferences(ctrl: HWND) -> bool {
    match with_ctrl(ctrl, |c| c.collect_save(false)) {
        Some(Ok(false)) => return false,
        Some(Ok(true)) => {
            let _ = KillTimer(Some(ctrl), TIMER_PREFERENCES);
            let hide = with_ctrl(ctrl, |c| c.pending_hide.take()).flatten();
            if let Some(ui) = hide {
                if IsWindow(Some(ui)).as_bool() {
                    let draft = window::read_draft(ui);
                    let unchanged = with_ctrl(ctrl, |c| {
                        !c.exiting && c.ui == ui && c.capture(draft.as_ref()) == c.settings
                    }) == Some(true);
                    if unchanged && update_tray(ctrl, true, false) {
                        with_ctrl(ctrl, |c| {
                            c.recover_tray = true;
                            c.tray_failures = 0;
                        });
                        let _ = DestroyWindow(ui);
                    }
                }
            }
            return true;
        }
        Some(Err(e)) => {
            let _ = KillTimer(Some(ctrl), TIMER_PREFERENCES);
            let connecting = with_ctrl(ctrl, |c| {
                c.pending_hide = None;
                let connecting = c.manager.active().is_none() && c.is_active();
                if connecting {
                    c.cancel_intent();
                }
                connecting
            })
            .unwrap_or(false);
            if connecting {
                set_status(ctrl, LinkState::Error, "保存失败", &e);
            }
            notify_ui(ctrl);
            let owner = with_ctrl(ctrl, |c| c.ui).filter(|h| !h.is_invalid());
            show_warning(owner, "无法保存设置", &format!("{e}\n未保存的偏好更改已撤回。"));
            false
        }
        None => false,
    }
}

pub(super) unsafe fn toggle_setting(
    ctrl: HWND, index: usize, value: bool, draft: Option<&Draft>,
) -> Result<(), String> {
    let start = with_ctrl(ctrl, |c| {
        if !c.settings_ready || c.exiting {
            return Err("设置尚未初始化或应用正在退出。".to_owned());
        }
        let next = c.settings_with_toggle(index, value, draft);
        let start = !c.preview && c.pending_save.is_none() && next != c.settings;
        if start {
            c.start_save(c.settings.clone(), next.clone())?;
        }
        c.settings = next;
        Ok(start)
    }).ok_or_else(|| "窗口已关闭。".to_owned())??;
    if start && SetTimer(Some(ctrl), TIMER_PREFERENCES, 32, None) == 0 {
        SetTimer(Some(ctrl), TIMER_PREFERENCES, 100, None);
    }
    Ok(())
}

pub(super) unsafe fn set_adapter(ctrl: HWND, sel: i32) {
    let changed = with_ctrl(ctrl, |c| {
        let next = sel.clamp(0, c.adapters.len() as i32);
        if next == c.adapter_sel {
            return false;
        }
        c.adapter_sel = next;
        let (id, mac) = c
            .selected_adapter()
            .map(|a| (a.id.clone(), a.mac.clone()))
            .unwrap_or_default();
        c.settings.adapter_id = id;
        c.settings.mac = mac;
        c.next_network_probe = None;
        c.intent_revision = c.intent_revision.wrapping_add(1);
        true
    })
    .unwrap_or(false);
    if changed {
        notify_ui(ctrl);
    }
}

/// The controller owns the slot-to-identity mapping. Enumeration runs off-thread.
pub(super) unsafe fn adapters_for_menu(
    ctrl: HWND, fresh: Option<Vec<Adapter>>,
) -> Option<(Vec<Adapter>, usize)> {
    with_ctrl(ctrl, |c| {
        if let Some(list) = fresh {
            c.refresh_adapters(list);
        }
        (c.adapters.clone(), c.adapter_sel as usize)
    })
}

pub(super) unsafe fn submit_connect(ctrl: HWND, draft: Option<Draft>) -> Option<String> {
    user_connect(ctrl, draft)
}

pub(super) unsafe fn disconnect_from_ui(ctrl: HWND) {
    disconnect(ctrl);
}

/// Called from WM_CLOSE. A failed tray registration or write leaves the UI up.
pub(super) unsafe fn request_close_to_tray(ctrl: HWND, ui: HWND, draft: Option<Draft>) -> bool {
    let Some((preview, available)) = with_ctrl(ctrl, |c| (c.preview, !c.preview_tray_unavailable)) else {
        return false;
    };
    if !(if preview { available } else { update_tray(ctrl, true, false) }) {
        show_warning(Some(ui), "无法隐藏到托盘", "系统托盘暂不可用，窗口会保持打开并自动重试。");
        return false;
    }
    let next = with_ctrl(ctrl, |c| c.settings_ready.then(|| c.capture(draft.as_ref()))).flatten();
    if let Some(next) = next {
        let result = with_ctrl(ctrl, |c| {
            if !preview && c.pending_save.is_none() {
                c.start_save(c.settings.clone(), next.clone())?;
            }
            c.settings = next;
            if c.pending_save.is_some() {
                c.pending_hide = Some(ui);
            }
            Ok::<bool, String>(c.pending_save.is_none())
        });
        match result {
            Some(Ok(true)) => {}
            Some(Ok(false)) => {
                SetTimer(Some(ctrl), TIMER_PREFERENCES, 32, None);
                return false;
            }
            Some(Err(error)) => {
                show_warning(Some(ui), "无法保存设置", &error);
                return false;
            }
            None => return false,
        }
    }
    with_ctrl(ctrl, |c| {
        c.recover_tray = true;
        c.tray_failures = 0;
    });
    true
}

// ---------------------------------------------------------------------------
// Preview-only simulation
// ---------------------------------------------------------------------------

unsafe fn preview_message(hwnd: HWND, code: usize, arg: usize) {
    if (0..=6).contains(&code) {
        preview_apply_state(hwnd, code);
    } else if code == PREVIEW_RETRY_SESSION {
        if with_ctrl(hwnd, |c| c.start_gate(true)) == Some(StartGate::Ready) {
            set_status(hwnd, LinkState::Waiting, "等待重连", "核心意外退出，将自动重试");
            attempt_start(hwnd);
        }
    } else if code == PREVIEW_TRAY_UNAVAILABLE {
        let retry = with_ctrl(hwnd, |c| {
            c.preview_tray_unavailable = arg != 0;
            c.recover_tray && c.preview_tray_unavailable
        }).unwrap_or(false);
        if retry {
            SetTimer(Some(hwnd), TIMER_PREVIEW_TRAY, TIMER_MS, None);
        } else {
            maintain_tray(hwnd, false);
        }
    } else if code == PREVIEW_BLOCK_CONNECT {
        let (title, detail) = match arg {
            1 => ("缺少 Npcap", "安装 Npcap 并启用 WinPcap 兼容模式后重新打开程序"),
            2 => ("需要修复安装", "认证组件不可用"),
            3 => ("配置初始化失败", "无法确定配置文件路径"),
            _ => ("未连接", "未连接"),
        };
        disconnect(hwnd);
        with_ctrl(hwnd, |c| c.connect_enabled = arg == 0);
        set_status(hwnd, if arg == 0 { LinkState::Offline } else { LinkState::Error }, title, detail);
    } else if code >= 10 {
        let ui = with_ctrl(hwnd, |c| c.ui).unwrap_or_default();
        if !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
            let _ = PostMessageW(
                Some(ui),
                WM_APP_UI_PREVIEW,
                WPARAM(code),
                LPARAM(arg as isize),
            );
        }
    }
}

unsafe fn preview_apply_state(hwnd: HWND, code: usize) {
    let Some(true) = with_ctrl(hwnd, |c| c.preview) else {
        return;
    };
    let clear_ui_fields = code == PREVIEW_STATE_FIRST_USE;
    with_ctrl(hwnd, |c| {
        let _ = KillTimer(Some(hwnd), TIMER_PREVIEW);
        match code {
            PREVIEW_STATE_OFFLINE => {
                c.session = None;
                c.link_state = LinkState::Offline;
                c.status_title = "未连接".into();
                c.status_detail = "未连接".into();
            }
            PREVIEW_STATE_FIRST_USE => {
                c.session = None;
                c.link_state = LinkState::Offline;
                c.status_title = "未连接".into();
                c.status_detail = "未连接".into();
                c.settings.username.clear();
                c.settings.password.clear();
                c.settings.adapter_id.clear();
                c.settings.mac.clear();
                c.adapter_sel = 0;
            }
            PREVIEW_STATE_CONNECTING => {
                if c.session.is_none() { c.session = Some(c.saved_credentials()); }
                c.link_state = LinkState::Connecting;
                c.status_title = "正在连接".into();
                c.status_detail = "正在认证校园网".into();
            }
            PREVIEW_STATE_ONLINE => {
                if c.session.is_none() { c.session = Some(c.saved_credentials()); }
                c.link_state = LinkState::Online;
                c.status_title = "已连接".into();
                c.status_detail = "校园网认证成功".into();
            }
            PREVIEW_STATE_WAITING => {
                if c.session.is_none() { c.session = Some(c.saved_credentials()); }
                c.link_state = LinkState::Waiting;
                c.status_title = "等待网络".into();
                c.status_detail = "网络可用后自动连接".into();
            }
            PREVIEW_STATE_DEGRADED => {
                if c.session.is_none() { c.session = Some(c.saved_credentials()); }
                c.link_state = LinkState::Degraded;
                c.status_title = "正在恢复".into();
                c.status_detail = "正在自动重新连接".into();
            }
            PREVIEW_STATE_ERROR => {
                c.session = None;
                c.link_state = LinkState::Error;
                c.status_title = "连接失败".into();
                c.status_detail = "请检查学号和密码".into();
            }
            _ => {}
        }
    });
    let ui = with_ctrl(hwnd, |c| c.ui).unwrap_or_default();
    if clear_ui_fields && !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
        let _ = PostMessageW(
            Some(ui),
            WM_APP_UI_PREVIEW,
            WPARAM(PREVIEW_CMD_CLEAR_FIELDS),
            LPARAM(0),
        );
    }
    notify_ui(hwnd);
}

unsafe fn on_preview_timer(hwnd: HWND) {
    let Some(true) = with_ctrl(hwnd, |c| c.preview) else {
        return;
    };
    let _ = KillTimer(Some(hwnd), TIMER_PREVIEW);
    let next = with_ctrl(hwnd, |c| {
        if c.link_state != LinkState::Connecting || !c.is_active() {
            return None;
        }
        let chosen = c.selected_adapter().cloned();
        let available = match chosen {
            None => c.adapters.iter().any(|a| a.is_up),
            Some(a) => c
                .adapters
                .iter()
                .find(|x| x.id == a.id)
                .is_some_and(|x| x.is_up),
        };
        Some(available)
    })
    .flatten();
    if let Some(available) = next {
        if available {
            set_status(hwnd, LinkState::Online, "已连接", "校园网认证成功");
        } else {
            set_status(hwnd, LinkState::Waiting, "等待网络", "网络可用后自动连接");
        }
    }
}

// ---------------------------------------------------------------------------
// Real background initialization and connection orchestration
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Initialization {
    settings: Option<Settings>,
    adapters: Vec<Adapter>,
    issue: Option<(&'static str, String, bool)>,
}

fn load_initialization(cancel: &AtomicBool) -> Initialization {
    let mut result = Initialization::default();
    if cancel.load(Ordering::Acquire) {
        return result;
    }
    if paths::is_installed() {
        match paths::ensure_dirs() {
            Ok(()) => {
                if let Some(root) = paths::root() {
                    let _ = paths::mark_user_data_ready(&root);
                }
                if let (Some(legacy), Some(dest)) =
                    (paths::legacy_local_app_data_root(), paths::root())
                {
                    if let Err(e) = crate::install::migrate::migrate_user_data(&legacy, &dest) {
                        result.issue = Some(("设置迁移失败", e.message().to_string(), false));
                        return result;
                    }
                }
            }
            Err(e) => {
                result.issue = Some(("需要初始化", format!("安装版不能把数据写到 LocalAppData。请重新运行安装包完成本用户初始化。\n{e}"), false));
                return result;
            }
        }
    }

    if cancel.load(Ordering::Acquire) {
        return result;
    }
    match settings::migrate_legacy() {
        Ok(s) => {
            result.settings = Some(s.for_persistence());
        }
        Err(e) => {
            result.issue = Some(("设置迁移失败", e.message().to_string(), false));
            return result;
        }
    }

    if cancel.load(Ordering::Acquire) {
        return result;
    }
    result.adapters = adapters::enumerate();
    if let Err(e) = paths::ensure_default_config() {
        result.issue = Some(("配置初始化失败", e.to_string(), false));
        return result;
    }

    if platform::npcap_status() != platform::NpcapStatus::Available {
        let detail = match drcom_core::driver_status() {
            Err(error) => error.to_string(),
            Ok(()) => "已找到 Packet.dll，但未检测到可用的 Npcap 或 WinPcap 驱动服务。".into(),
        };
        result.issue = Some(("缺少可用驱动", detail, true));
        return result;
    }
    if cancel.load(Ordering::Acquire) {
        return result;
    }

    platform::remove_legacy_run_value();
    let start_with_windows = result
        .settings
        .as_ref()
        .is_some_and(|s| s.start_with_windows);
    if start_with_windows {
        if let Ok(exe) = std::env::current_exe() {
            let _ = apply_startup(true, &exe);
        }
    }
    result
}

unsafe fn initialize_real(hwnd: HWND) {
    update_tray(hwnd, true, false);
    let Some(cancel) = with_ctrl(hwnd, |c| c.init_cancel.clone()) else {
        return;
    };
    match std::thread::Builder::new().spawn(move || load_initialization(&cancel)) {
        Ok(job) => {
            with_ctrl(hwnd, |c| c.init_job = Some(job));
            SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
        }
        Err(e) => complete_initialization(
            hwnd,
            Initialization {
                issue: Some(("初始化失败", e.to_string(), false)),
                ..Default::default()
            },
        ),
    }
}

unsafe fn complete_initialization(hwnd: HWND, result: Initialization) {
    let Initialization {
        settings,
        adapters,
        issue,
    } = result;
    let auto = with_ctrl(hwnd, |c| {
        c.initializing = false;
        if c.exiting {
            return None;
        }
        if let Some(settings) = settings {
            c.settings = settings;
            c.settings_ready = true;
        }
        c.refresh_adapters(adapters);
        c.connect_enabled = issue.is_none() && c.settings_ready;
        if c.connect_enabled {
            c.auto_login_credentials()
        } else {
            None
        }
    })
    .flatten();
    if with_ctrl(hwnd, |c| c.exiting) == Some(true) {
        begin_exit(hwnd);
        return;
    }
    SetTimer(Some(hwnd), TIMER_POLL, TIMER_MS, None);
    if let Some((title, detail, driver)) = issue {
        set_status(hwnd, LinkState::Error, title, &detail);
        if driver {
            let ask = winutil::wide(&format!("{detail}\n\n是否打开 Npcap 官方下载页？"));
            if startup_message(hwnd, PCWSTR(ask.as_ptr()), MB_YESNO | MB_ICONINFORMATION) == IDYES {
                let _ = ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://npcap.com/#download"),
                    None,
                    None,
                    SW_SHOW,
                );
            }
        } else {
            let _ = startup_message(
                hwnd,
                PCWSTR(winutil::wide(&detail).as_ptr()),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    if let Some(draft) = auto {
        let _ = begin_connection(hwnd, draft, false);
    } else if let Some(detail) = with_ctrl(hwnd, |c| {
        (c.connect_enabled && c.settings.auto_login)
            .then(|| c.saved_credentials().missing_field())
            .flatten()
    })
    .flatten()
    {
        set_status(hwnd, LinkState::Error, "配置错误", detail);
    }
    if with_ctrl(hwnd, |c| !c.silent_start) == Some(true) && show_ui(hwnd).is_none() {
        let _ = MessageBoxW(
            None,
            w!("无法创建主窗口。"),
            PCWSTR(winutil::wide(crate::install::APP_DISPLAY_NAME).as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
    refresh_tray(hwnd);
}

unsafe fn startup_message(hwnd: HWND, text: PCWSTR, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let silent = with_ctrl(hwnd, |c| c.silent_start).unwrap_or(true);
    if silent {
        return MESSAGEBOX_RESULT(0);
    }
    let owner = with_ctrl(hwnd, |c| {
        if !c.ui.0.is_null() && IsWindow(Some(c.ui)).as_bool() {
            Some(c.ui)
        } else {
            None
        }
    })
    .flatten();
    MessageBoxW(
        owner,
        text,
        PCWSTR(winutil::wide(crate::install::APP_DISPLAY_NAME).as_ptr()),
        style,
    )
}

unsafe fn show_warning(owner: Option<HWND>, title: &str, text: &str) {
    let title_w = winutil::wide(crate::install::APP_DISPLAY_NAME);
    let text_w = winutil::wide(&format!("{title}\n{text}"));
    let _ = MessageBoxW(
        owner,
        PCWSTR(text_w.as_ptr()),
        PCWSTR(title_w.as_ptr()),
        MB_OK | MB_ICONWARNING,
    );
}

fn apply_startup(enable: bool, exe: &std::path::Path) -> Result<(), String> {
    platform::remove_legacy_run_value();
    if enable {
        // Always overwrite with /F so an upgrade updates the autostart command.
        platform::install(&exe.to_string_lossy())
    } else {
        platform::remove()
    }
}

unsafe fn user_connect(hwnd: HWND, draft: Option<Draft>) -> Option<String> {
    let draft = draft.or_else(|| with_ctrl(hwnd, |c| c.saved_credentials()))?;
    begin_connection(hwnd, draft, true)
}

unsafe fn begin_connection(hwnd: HWND, mut draft: Draft, persist: bool) -> Option<String> {
    let (gate, preview) = with_ctrl(hwnd, |c| (c.start_gate(false), c.preview))?;
    match gate {
        StartGate::Busy => return None,
        StartGate::Blocked => return with_ctrl(hwnd, |c| c.status_detail.clone()),
        StartGate::Ready => {}
    }
    draft.username = draft.username.trim().to_string();
    with_ctrl(hwnd, |c| c.discard_stale_password(&mut draft));
    if let Some(detail) = draft.missing_field() {
        set_status(hwnd, LinkState::Error, "连接失败", detail);
        return None;
    }
    if persist {
        let next = with_ctrl(hwnd, |c| c.capture(Some(&draft)))?;
        let result = with_ctrl(hwnd, |c| {
            if !preview && c.pending_save.is_none() {
                c.start_save(c.settings.clone(), next.clone())?;
            }
            c.settings = next;
            Ok::<(), String>(())
        })?;
        if let Err(error) = result {
            set_status(hwnd, LinkState::Error, "保存失败", &error);
            return None;
        }
    }
    with_ctrl(hwnd, |c| c.begin_session(draft));
    if with_ctrl(hwnd, |c| c.pending_save.is_some()) == Some(true) {
        set_status(
            hwnd,
            LinkState::Connecting,
            "正在保存设置",
            "保存成功后开始认证",
        );
        SetTimer(Some(hwnd), TIMER_PREFERENCES, 32, None);
        return None;
    }
    attempt_start(hwnd);
    None
}

unsafe fn attempt_start(hwnd: HWND) {
    let Some((ready, preview, credentials)) = with_ctrl(hwnd, |c| {
        (
            c.network_probe_ready(Instant::now()),
            c.preview,
            c.session.clone(),
        )
    }) else {
        return;
    };
    if !ready {
        return;
    }
    let Some(credentials) = credentials else { return };
    if let Some(detail) = credentials.missing_field() {
        with_ctrl(hwnd, |c| c.session = None);
        set_status(hwnd, LinkState::Error, "连接失败", detail);
        return;
    }
    if preview {
        let _ = KillTimer(Some(hwnd), TIMER_PREVIEW);
        SetTimer(Some(hwnd), TIMER_PREVIEW, 1300, None);
        set_status(hwnd, LinkState::Connecting, "正在连接", "正在认证校园网");
        return;
    }
    let chosen = with_ctrl(hwnd, |c| c.selected_adapter().cloned()).flatten();
    #[cfg(test)]
    let test_enumerator = TEST_START_ENUMERATOR.with(|hook| hook.borrow().clone());
    let job = with_ctrl(hwnd, |c| {
        c.start_probe_job(Instant::now(), move || {
            #[cfg(test)]
            let current = test_enumerator.map_or_else(adapters::enumerate, |enumerate| enumerate());
            #[cfg(not(test))]
            let current = adapters::enumerate();
            let outcome = check_start_network(chosen.as_ref(), &current);
            if matches!(outcome, StartProbe::Ready(_)) && legacy_core::same_name_running() {
                return StartProbe::Blocked("检测到另一认证核心正在运行，请先自行关闭");
            }
            outcome
        })
    });
    match job {
        Some(Ok(true)) => {
            if with_ctrl(hwnd, |c| c.status_title != "等待网络") == Some(true) { set_status(
                hwnd,
                LinkState::Connecting,
                "正在连接",
                "正在检查网络和认证组件",
            ); }
            SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
        }
        Some(Err(error)) => {
            set_status(hwnd, LinkState::Error, "启动失败", &error.to_string());
        }
        _ => {}
    }
}

#[cfg(test)]
thread_local! {
    static TEST_START_ENUMERATOR: RefCell<Option<std::sync::Arc<dyn Fn() -> Vec<Adapter> + Send + Sync>>> = RefCell::new(None);
}

unsafe fn finish_start_probe(hwnd: HWND) {
    let Some(result) = with_ctrl(hwnd, |c| c.take_start_probe(Instant::now())).flatten() else {
        return;
    };
    let interval = if with_ctrl(hwnd, |c| c.exiting && c.pending_save.is_some()) == Some(true) {
        STOP_POLL_MS
    } else {
        TIMER_MS
    };
    SetTimer(Some(hwnd), TIMER_POLL, interval, None);
    let adapter = match result {
        StartProbe::Ready(adapter) => adapter,
        StartProbe::WaitingNetwork => {
            set_status(hwnd, LinkState::Waiting, "等待网络", "网络可用后将自动连接");
            return;
        }
        StartProbe::Blocked(detail) => {
            with_ctrl(hwnd, |c| c.session = None);
            set_status(hwnd, LinkState::Error, "启动失败", detail);
            return;
        }
        StartProbe::Stale => return,
        StartProbe::Cancelled => {
            if with_ctrl(hwnd, |c| !c.exiting) == Some(true) {
                set_status(hwnd, LinkState::Offline, "未连接", "已手动断开");
            }
            return;
        }
    };
    let Some(credentials) = with_ctrl(hwnd, |c| c.session.clone()).flatten() else {
        return;
    };
    let Some(config_path) = paths::config_file() else {
        with_ctrl(hwnd, |c| { c.session = None; c.starting = false; });
        set_status(hwnd, LinkState::Error, "启动失败", "无法确定配置路径");
        return;
    };
    let now = Instant::now();
    let Some(data_root) = paths::root() else {
        with_ctrl(hwnd, |c| c.session = None);
        set_status(hwnd, LinkState::Error, "启动失败", "无法确定数据目录");
        return;
    };
    let config = session_config(credentials, adapter, config_path, data_root);
    let addr = hwnd.0 as usize;
    let result = with_ctrl(hwnd, |c| {
        c.backoff.record_launch(now);
        let pending = c.session_wake.clone();
        let result = c.manager.start(config, move || {
            if !pending.swap(true, Ordering::AcqRel) {
                unsafe { if PostMessageW(Some(HWND(addr as *mut _)), WM_APP_SESSION, WPARAM(0), LPARAM(0)).is_err() { pending.store(false, Ordering::Release); } }
            }
        });
        c.starting = false;
        result
    });
    let Some(result) = result else { return; };
    match result {
        Ok(_) => {
            with_ctrl(hwnd, |c| c.health = Some(HealthMonitor::new(now)));
            set_status(hwnd, LinkState::Connecting, "正在连接", "正在进行校园网认证");
        }
        Err(e) => {
            let msg = e.to_string();
            let (desired, delay) = with_ctrl(hwnd, |c| {
                let delay = c.backoff.record_failure(now);
                if msg.contains("另一个校园网核心") {
                    c.session = None;
                }
                c.starting = false;
                (c.is_active(), delay)
            })
            .unwrap_or((false, std::time::Duration::from_secs(1)));
            if desired {
                let detail = format!("{msg}\n{} 秒后重试", delay.as_secs().max(1));
                set_status(hwnd, LinkState::Error, "启动失败", &detail);
            } else {
                set_status(hwnd, LinkState::Error, "启动失败", &msg);
            }
        }
    }
}

unsafe fn disconnect(hwnd: HWND) {
    let Some((preview, stopping)) = with_ctrl(hwnd, |c| {
        if c.exiting || !c.is_active() { return None; }
        let stopping = c.cancel_intent();
        Some((c.preview, stopping))
    }).flatten() else { return; };
    if preview { let _ = KillTimer(Some(hwnd), TIMER_PREVIEW); }
    if stopping {
        SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
        set_status(hwnd, LinkState::Waiting, "正在断开", "正在下线并回收认证资源");
    }
    else { set_status(hwnd, LinkState::Offline, "未连接", "已手动断开"); }
}

unsafe fn begin_exit(hwnd: HWND) {
    let Some((preview, ui, initializing)) = with_ctrl(hwnd, |c| {
        if c.exit_started { return None; }
        c.exiting = true;
        c.init_cancel.store(true, Ordering::Release);
        c.exit_deadline
            .get_or_insert_with(|| Instant::now() + std::time::Duration::from_secs(5));
        c.pending_hide = None;
        c.exit_started = !c.initializing;
        Some((c.preview, c.ui, c.initializing))
    }).flatten() else { return; };
    if initializing { return; }
    if preview { let _ = DestroyWindow(hwnd); return; }
    let draft = if !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
        window::mask_password(ui); window::read_draft(ui)
    } else { None };
    let save_result = with_ctrl(hwnd, |c| {
        if let Some(before) = c.prepare_exit(draft.as_ref()) {
            c.start_save(before, c.settings.clone())?;
        }
        Ok::<(), String>(())
    });
    if let Some(Err(e)) = save_result {
        show_warning(Some(ui), "无法保存设置", &e);
    }
    if with_ctrl(hwnd, |c| {
        c.manager.active().is_none() && c.pending_save.is_none() && c.start_probe.is_none()
    }) == Some(true)
    {
        let _ = DestroyWindow(hwnd);
    } else {
        SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
        set_status(hwnd, LinkState::Waiting, "正在退出", "正在下线并回收认证资源");
    }
}

// ---------------------------------------------------------------------------
// Background timer, tray and status
// ---------------------------------------------------------------------------

unsafe fn on_timer(hwnd: HWND) {
    let init = with_ctrl(hwnd, |c| {
        if c.init_job.as_ref().is_some_and(|job| job.is_finished()) {
            c.init_job.take()
        } else {
            None
        }
    })
    .flatten();
    if let Some(job) = init {
        let result = job.join().unwrap_or_else(|_| Initialization {
            issue: Some(("初始化失败", "初始化线程意外退出".into(), false)),
            ..Default::default()
        });
        complete_initialization(hwnd, result);
    }
    finish_start_probe(hwnd);
    let Some((preview, starting, exiting)) =
        with_ctrl(hwnd, |c| (c.preview, c.starting, c.exiting))
    else {
        return;
    };
    if preview || starting || with_ctrl(hwnd, |c| c.initializing).unwrap_or(true) { return; }
    if exiting {
        finish_preferences(hwnd);
        with_ctrl(hwnd, |c| {
            let _ = c.reap_session(Instant::now());
        });
        if with_ctrl(hwnd, |c| {
            c.manager.active().is_none() && c.pending_save.is_none() && c.start_probe.is_none()
        }) == Some(true)
        {
            let _ = DestroyWindow(hwnd);
            return;
        }
    }
    if !exiting { maintain_tray(hwnd, false); }
    let now = Instant::now();
    let outcome = with_ctrl(hwnd, |c| c.reap_session(now)).flatten();
    if let Some((outcome, desired)) = outcome {
        if exiting { return; }
        SetTimer(Some(hwnd), TIMER_POLL, TIMER_MS, None);
        if let SessionOutcome::ConfigurationError(detail) = outcome {
            set_status(hwnd, LinkState::Error, "配置错误", detail);
        } else if let SessionOutcome::Rejected(reason) = outcome {
            set_status(hwnd, LinkState::Error, "认证失败", reason.message());
        } else if desired {
            set_status(hwnd, LinkState::Waiting, "等待重连", "认证会话已回收，将自动重试");
        } else {
            set_status(hwnd, LinkState::Offline, "未连接", "已手动断开");
        }
        notify_ui(hwnd);
    }
    if let Some(stopping) = with_ctrl(hwnd, |c| c.stopping).flatten() {
        if stopping.elapsed().as_secs() >= 3 { set_status(hwnd, LinkState::Waiting, "正在等待资源释放", "驱动或网络操作仍在结束，请稍候"); }
        return;
    }
    if exiting {
        return;
    }
    if with_ctrl(hwnd, |c| {
        c.pending_save.is_some() && c.manager.active().is_none()
    }) == Some(true)
    {
        return;
    }
    let snapshot = with_ctrl(hwnd, |c| c.manager.active().map(|core| core.snapshot())).flatten();
    if let Some(snapshot) = snapshot {
        if let Some(SessionOutcome::Rejected(reason)) = snapshot.outcome {
            with_ctrl(hwnd, |c| {
                c.session = None;
                c.backoff.reset();
                c.health = None;
            });
            set_status(hwnd, LinkState::Error, "认证失败", reason.message());
            return;
        }
        let decision = with_ctrl(hwnd, |c| {
            let decision = c.health.get_or_insert_with(|| HealthMonitor::new(now)).observe_snapshot(now, Some(&snapshot));
            if decision.stable { c.backoff.reset(); }
            decision
        });
        if let Some(decision) = decision {
            let view = status_view(&decision);
            set_status(hwnd, view.state, view.title, view.detail);
            if decision.restart_stalled {
                with_ctrl(hwnd, |c| {
                    if let Some(core) = c.manager.active() { core.request_stop(); c.stopping = Some(now); }
                });
                set_status(hwnd, LinkState::Waiting, "正在恢复", "认证会话长时间未恢复，正在停止旧会话");
                SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
            }
        }
        return;
    }

    if with_ctrl(hwnd, |c| c.start_gate(true)) != Some(StartGate::Ready) {
        return;
    }
    let now = Instant::now();
    if with_ctrl(hwnd, |c| c.waiting_for_network(now)) == Some(true) {
        return;
    }
    let Some((can, cooling, secs)) = with_ctrl(hwnd, |c| {
        (
            c.network_probe_ready(now),
            c.backoff.in_cooldown(now),
            c.backoff.seconds_until_next_attempt(now),
        )
    }) else {
        return;
    };
    if !can {
        let secs = secs.unwrap_or(1);
        let title = if cooling {
            "暂停重试"
        } else {
            "等待重连"
        };
        let detail = format!("约 {secs} 秒后重试");
        set_status(hwnd, LinkState::Waiting, title, &detail);
        return;
    }
    attempt_start(hwnd);
}

unsafe fn set_status(hwnd: HWND, state: LinkState, title: &str, detail: &str) {
    let changed = with_ctrl(hwnd, |c| {
        if c.link_state == state && c.status_title == title && c.status_detail == detail {
            false
        } else {
            c.link_state = state;
            c.status_title = title.to_string();
            c.status_detail = detail.to_string();
            true
        }
    })
    .unwrap_or(false);
    if changed {
        refresh_tray(hwnd);
        notify_ui(hwnd);
    }
}

unsafe fn refresh_tray(hwnd: HWND) {
    update_tray(hwnd, false, false);
}

// Shell calls can dispatch messages. Move the registration out of the borrow
// and let only the outer update add/delete an icon.
unsafe fn update_tray(hwnd: HWND, allow_create: bool, reset: bool) -> bool {
    let Some((mut tray, tip)) = with_ctrl(hwnd, |c| {
        if c.preview || c.exiting || c.tray_busy || (!allow_create && c.tray.is_none()) {
            return None;
        }
        c.tray_busy = true;
        Some((
            c.tray.take(),
            format!("{} · {}", crate::install::APP_DISPLAY_NAME, c.status_title),
        ))
    })
    .flatten() else {
        return false;
    };
    let taskbar = FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or(hwnd);
    let size = winutil::icon_size(winutil::window_dpi(taskbar), true);
    if reset
        || tray
            .as_mut()
            .is_some_and(|t| !t.set_tooltip(&tip) || !t.refresh_icon(size))
    {
        tray = None;
    }
    if allow_create && tray.is_none() {
        if with_ctrl(hwnd, |c| !c.exiting) == Some(true) {
            tray = winutil::app_icon(size).and_then(|icon| Tray::create(hwnd, icon, &tip));
        }
    }
    with_ctrl(hwnd, |c| {
        c.tray_busy = false;
        if !c.exiting {
            c.tray = tray;
            c.tray.is_some()
        } else { false }
    }).unwrap_or(false)
}

unsafe fn maintain_tray(hwnd: HWND, reset: bool) {
    let Some((preview, simulated)) = with_ctrl(hwnd, |c| {
        (!c.tray_busy && !c.exiting).then_some((c.preview, !c.preview_tray_unavailable))
    }).flatten() else { return };
    let available = if preview { simulated } else { update_tray(hwnd, true, reset) };
    let restore = with_ctrl(hwnd, |c| c.record_tray_result(available)).unwrap_or(false);
    if restore {
        show_ui(hwnd);
    }
    if preview && (available || with_ctrl(hwnd, |c| !c.recover_tray).unwrap_or(true)) {
        let _ = KillTimer(Some(hwnd), TIMER_PREVIEW_TRAY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_saves_adapter_only_changes_and_serializes_pending_writes() {
        let mut c = Controller::new(true);
        c.settings_ready = false;
        assert!(c.prepare_exit(None).is_none());
        c.settings_ready = true;
        c.settings.adapter_id = "new-adapter".into();
        assert_eq!(c.capture(None), c.settings);
        assert!(c.prepare_exit(None).is_some());
        assert_eq!(c.settings.adapter_id, "new-adapter");
        c.pending_save = Some(PreferenceWrite {
            before: c.settings.clone(), writing: c.settings.clone(),
            job: std::thread::spawn(|| Ok(())),
        });
        assert!(c.prepare_exit(Some(&draft("edited", ""))).is_none());
        assert_eq!(c.settings.username, "edited");
        c.pending_save.take().unwrap().job.join().unwrap().unwrap();
    }

    #[test]
    fn failed_preference_write_restores_preferences_and_keeps_adapter() {
        let mut c = Controller::new(true);
        let before = c.settings.clone();
        c.settings = c.settings_with_toggle(1, false, None);
        c.pending_save = Some(PreferenceWrite {
            before: before.clone(), writing: c.settings.clone(),
            job: std::thread::spawn(|| Err("test".into())),
        });
        c.settings.adapter_id = "other".into();
        assert!(c.collect_save(true).is_err());
        assert!(c.pending_save.is_none());
        assert_eq!(c.settings.adapter_id, "other");
        assert_eq!(c.settings.password, before.password);
        assert_eq!(c.settings.remember_password, before.remember_password);
    }

    fn draft(username: &str, password: &str) -> Draft {
        Draft { username: username.into(), password: password.into(), password_edited: true }
    }

    #[test]
    fn hidden_draft_cannot_replace_session_or_save_unremembered_password() {
        for remember in [false, true] {
            let mut c = Controller::new(true);
            let sent = draft("synthetic-a", "synthetic-password");
            c.settings.remember_password = remember;
            c.settings = c.capture(Some(&sent));
            c.begin_session(sent);
            for _ in 0..2 {
                let fields = c.initial_fields();
                assert_eq!(fields.password.is_empty(), !remember);
                c.settings = c.capture(Some(&Draft { username: fields.username, ..Default::default() }));
            }
            assert!(c.session.as_ref().is_some_and(|s| s.password == "synthetic-password"));
            assert_eq!(c.settings.password.is_empty(), !remember);
            assert!(c.start_gate(true) == StartGate::Ready);
        }
    }

    #[test]
    fn remember_toggle_does_not_end_session_and_account_switch_is_explicit() {
        let mut c = Controller::new(true);
        c.begin_session(c.saved_credentials());
        c.settings = c.settings_with_toggle(1, false, None);
        assert!(c.settings.password.is_empty());
        assert!(c.initial_fields().password.is_empty());
        assert!(c.session.as_ref().is_some_and(|s| s.missing_field().is_none()));
        let blank = Draft { username: c.settings.username.clone(), ..Default::default() };
        c.settings = c.settings_with_toggle(1, true, Some(&blank));
        assert!(!c.settings.password.is_empty());
        c.session = None;
        assert!(c.start_gate(true) == StartGate::Busy);
        assert!(!c.capture(Some(&blank)).password.is_empty());
        assert!(c.capture(Some(&draft("synthetic-b", ""))).password.is_empty());
        let mut stale = Draft {
            username: "synthetic-b".into(),
            password: c.settings.password.clone(),
            password_edited: false,
        };
        assert!(c.capture(Some(&stale)).password.is_empty());
        c.discard_stale_password(&mut stale);
        assert!(stale.password.is_empty());
        let replacement = draft("synthetic-b", "other-synthetic-password");
        c.settings = c.capture(Some(&replacement));
        c.begin_session(replacement);
        assert!(c.session.as_ref().is_some_and(|s| s.username == "synthetic-b"));
    }

    #[test]
    fn toggling_remember_cannot_rebind_an_old_password_before_submit() {
        let mut c = Controller::new(true);
        let mut stale = c.saved_credentials();
        stale.username = "synthetic-other".into();
        c.settings = c.settings_with_toggle(1, false, None);
        c.settings = c.settings_with_toggle(1, true, Some(&stale));
        assert!(c.settings.password.is_empty());
        assert!(c.capture(Some(&stale)).password.is_empty());
        c.discard_stale_password(&mut stale);
        assert!(stale.missing_field().is_some());
        let fresh = draft("synthetic-other", "synthetic-replacement");
        c.settings = c.capture(Some(&fresh));
        assert_eq!(c.settings.username, fresh.username);
        assert!(c.saved_credentials().password == fresh.password);
    }

    #[test]
    fn start_gate_blocks_initialization_duplicates_exit_and_retry_without_intent() {
        let mut c = Controller::new(true);
        c.preview = false;
        c.settings_ready = false;
        assert!(c.start_gate(false) == StartGate::Blocked);
        c.settings_ready = true;
        c.connect_enabled = false;
        assert!(c.start_gate(false) == StartGate::Blocked);
        c.connect_enabled = true;
        c.initializing = true;
        assert!(c.start_gate(false) == StartGate::Blocked);
        c.initializing = false;
        c.settings.auto_login = true;
        c.settings.remember_password = false;
        assert!(c.auto_login_credentials().is_none());
        c.begin_session(draft("synthetic", "synthetic"));
        assert!(c.start_gate(false) == StartGate::Busy);
        assert!(c.start_gate(true) == StartGate::Ready);
        c.starting = true;
        assert!(c.start_gate(true) == StartGate::Busy);
        c.starting = false;
        c.exiting = true;
        assert!(c.start_gate(true) == StartGate::Busy);
    }

    #[test]
    fn round2_no_network_probe_respects_poll_interval() {
        let mut c = Controller::new(true);
        c.preview = false;
        c.begin_session(draft("synthetic", "synthetic"));
        let now = Instant::now();
        assert!(c.network_probe_ready(now));
        c.network_probe_waiting(now);
        for ms in [0, 50, 100, 150, 200, 250, 300, 1999] {
            assert!(
                !c.network_probe_ready(now + std::time::Duration::from_millis(ms)),
                "probe repeated at {ms} ms"
            );
        }
        assert!(c.network_probe_ready(now + std::time::Duration::from_millis(2000)));
    }

    #[test]
    fn round3_actual_timer_and_session_wake_share_network_deadline() {
        use std::sync::atomic::AtomicUsize;
        use std::time::Duration;
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        TEST_START_ENUMERATOR.with(|hook| {
            *hook.borrow_mut() = Some(std::sync::Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                Vec::new()
            }))
        });
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let mut controller = Controller::new(true);
            controller.preview = false;
            controller.tray_busy = true;
            controller.begin_session(draft("offline-only", "synthetic"));
            let cell = RefCell::new(controller);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&cell as *const Cell) as isize);
            attempt_start(hwnd);
            let wait = Instant::now();
            while !cell
                .borrow()
                .start_probe
                .as_ref()
                .is_some_and(|job| job.is_finished())
            {
                assert!(wait.elapsed() < Duration::from_secs(2));
                std::thread::yield_now();
            }
            for _ in 0..6 {
                on_timer(hwnd);
                controller_proc(hwnd, WM_APP_SESSION, WPARAM(0), LPARAM(0));
                assert_eq!(cell.borrow().status_title, "等待网络");
                assert!(!cell.borrow().starting);
                assert!(cell.borrow().manager.active().is_none());
                std::thread::sleep(Duration::from_millis(50));
            }
            cell.borrow_mut().cancel_intent();
            on_timer(hwnd);
            controller_proc(hwnd, WM_APP_SESSION, WPARAM(0), LPARAM(0));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
            assert!(cell.borrow().start_probe.is_none());
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        }
        TEST_START_ENUMERATOR.with(|hook| hook.borrow_mut().take());
    }

    #[test]
    fn round2_controller_probe_threads_wait_and_cancel() {
        use std::time::Duration;
        let mut c = Controller::new(true);
        c.preview = false;
        c.begin_session(draft("synthetic", "synthetic"));
        let start = Instant::now();
        let starts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut completions = 0;
        for ms in (0..=60_000).step_by(50) {
            let now = start + Duration::from_millis(ms);
            let count = starts.clone();
            let launched = c
                .start_probe_job(now, move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    check_start_network(None, &[])
                })
                .unwrap();
            if launched {
                assert!(!c
                    .start_probe_job(now, || panic!("duplicate probe"))
                    .unwrap());
                let limit = Instant::now() + Duration::from_secs(2);
                loop {
                    if let Some(result) = c.take_start_probe(now) {
                        assert!(matches!(result, StartProbe::WaitingNetwork));
                        completions += 1;
                        break;
                    }
                    assert!(Instant::now() < limit);
                    std::thread::yield_now();
                }
            }
            assert!(!c.network_probe_ready(now));
            assert!(c.manager.active().is_none());
        }
        assert_eq!(starts.load(Ordering::SeqCst), 31);
        assert_eq!(completions, 31);
        assert_eq!(c.backoff.state(), (0, 0));
        assert!(!c.backoff.in_cooldown(start + Duration::from_secs(60)));
        let resumed = start + Duration::from_secs(3600);
        let (release, wait) = std::sync::mpsc::channel();
        assert!(c
            .start_probe_job(resumed, move || {
                wait.recv().unwrap();
                StartProbe::Ready(None)
            })
            .unwrap());
        assert!(!c
            .start_probe_job(resumed, || panic!("catch-up probe"))
            .unwrap());
        assert!(c.cancel_intent());
        release.send(()).unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = c.take_start_probe(resumed) {
                assert!(matches!(result, StartProbe::Cancelled));
                break;
            }
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        assert!(c.manager.active().is_none());
        assert!(c.start_gate(false) == StartGate::Ready);
        c.begin_session(draft("new-account", "synthetic"));
        assert!(c.network_probe_ready(resumed));
    }

    #[test]
    fn round2_network_deadline_preserves_backoff_and_discards_stale_work() {
        use std::time::Duration;
        let mut c = Controller::new(true);
        c.preview = false;
        c.begin_session(draft("synthetic", "synthetic"));
        let now = Instant::now();
        c.backoff.record_launch(now);
        assert_eq!(c.backoff.record_failure(now), Duration::from_secs(2));
        assert_eq!(c.backoff.record_failure(now), Duration::from_secs(5));
        c.network_probe_waiting(now);
        assert!(!c.network_probe_ready(now + Duration::from_secs(2)));
        assert_eq!(c.backoff.state(), (2, 1));
        let due = now + Duration::from_secs(5);
        let (release, wait) = std::sync::mpsc::channel();
        assert!(c
            .start_probe_job(due, move || {
                wait.recv().unwrap();
                StartProbe::Ready(None)
            })
            .unwrap());
        c.settings.adapter_id = "synthetic-other".into();
        c.intent_revision = c.intent_revision.wrapping_add(1);
        release.send(()).unwrap();
        let limit = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(result) = c.take_start_probe(due) {
                assert!(matches!(result, StartProbe::Stale));
                break;
            }
            assert!(Instant::now() < limit);
            std::thread::yield_now();
        }
        assert!(c.manager.active().is_none());
        assert!(c.network_probe_ready(due));
        c.exiting = true;
        assert!(!c.network_probe_ready(due));
        c.exiting = false;
        c.begin_session(draft("synthetic", "synthetic"));
        assert!(c
            .start_probe_with(due, || Err(std::io::Error::other(
                "injected thread creation failure"
            )))
            .is_err());
        assert!(!c.starting && c.start_probe.is_none() && !c.is_active());
        assert!(c.start_gate(false) == StartGate::Ready);
    }

    #[test]
    fn round2_probe_keeps_selected_guid_with_duplicate_mac() {
        let mut c = Controller::new(true);
        let a = c.adapters[0].clone();
        let mut b = c.adapters[1].clone();
        b.mac = a.mac.clone();
        b.is_up = true;
        c.settings.adapter_id = b.id.clone();
        c.settings.mac = b.mac.clone();
        c.refresh_adapters(vec![a.clone(), b.clone()]);
        for current in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
            match check_start_network(c.selected_adapter(), &current) {
                StartProbe::Ready(Some(selected)) => assert_eq!(selected.id, b.id),
                _ => panic!("selected adapter not found"),
            }
        }
        assert!(matches!(
            check_start_network(c.selected_adapter(), &[a]),
            StartProbe::WaitingNetwork
        ));
    }

    #[test]
    fn tray_recovery_requires_user_close_and_consecutive_failures() {
        let mut c = Controller::new(true);
        for _ in 0..5 { assert!(!c.record_tray_result(false)); }
        c.recover_tray = true;
        assert!(!c.record_tray_result(false));
        assert!(!c.record_tray_result(true));
        for _ in 1..TRAY_RECOVERY_FAILURES { assert!(!c.record_tray_result(false)); }
        assert!(c.record_tray_result(false));
    }

    #[test]
    fn adapter_refresh_keeps_explicit_identity_until_it_returns() {
        let mut c = Controller::new(true);
        let mut selected = c.selected_adapter().unwrap().clone();
        let other = c.adapters[1].clone();
        c.refresh_adapters(vec![other.clone()]);
        assert!(!adapters::connection_available(c.selected_adapter(), &[other.clone()]));
        assert_eq!(c.settings.adapter_id, selected.id);
        selected.mac = "00:11:22:33:44:99".into();
        c.refresh_adapters(vec![other, selected.clone()]);
        assert_eq!(c.selected_adapter().unwrap().mac, selected.mac);
    }

    #[cfg(feature = "offline-tests")]
    #[test]
    fn controller_owns_real_offline_session_through_disconnect_and_reconnect() {
        use drcom_core::{offline::start_controller_peer_with_adapters, SessionStatus};
        use std::time::Duration;
        let root = std::env::temp_dir().join(format!("drcom-controller-session-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let config_file = root.join("config.yml");
        std::fs::write(&config_file, "log:\n  enable_console: false\n  enable_file: false\n").unwrap();
        let mut c = Controller::new(true);
        c.preview = false;
        let mut previous_id = 0;
        for (username, password, mac) in [
            ("controller-account-a", "synthetic-password-a", "02:00:00:00:00:01"),
            ("controller-account-b", "synthetic-password-b", "02:00:00:00:00:02"),
        ] {
            assert!(c.start_gate(false) == StartGate::Ready);
            c.begin_session(draft(username, password));
            assert!(c.start_gate(true) == StartGate::Ready);
            let now = Instant::now();
            let mut a = c.adapters[0].clone();
            let mut b = c.adapters[1].clone();
            a.mac = mac.into(); b.mac = mac.into(); b.is_up = true;
            a.id = "{11111111-1111-1111-1111-111111111111}".into();
            b.id = "{22222222-2222-2222-2222-222222222222}".into();
            c.settings.adapter_id = b.id.clone(); c.settings.mac = mac.into();
            let mut current = vec![a.clone(), b.clone()];
            if previous_id != 0 { current.reverse(); }
            c.refresh_adapters(current.clone());
            let StartProbe::Ready(selected) = check_start_network(c.selected_adapter(), &current) else { panic!("selected adapter unavailable"); };
            let config = session_config(c.session.clone().unwrap(), selected, config_file.clone(), root.clone());
            let names = current.iter().map(|adapter| format!(r"\Device\NPF_{}", adapter.id)).collect();
            let (id, opened) = start_controller_peer_with_adapters(&mut c.manager, config, names).unwrap();
            assert!(id > previous_id);
            previous_id = id;
            c.health = Some(HealthMonitor::new(now));
            assert!(c.start_gate(false) == StartGate::Busy);
            loop {
                let snapshot = c.manager.active().unwrap().snapshot();
                if snapshot.status == SessionStatus::Healthy {
                    let decision = c.health.as_mut().unwrap().observe_snapshot(Instant::now(), Some(&snapshot));
                    assert_eq!(status_view(&decision).state, LinkState::Online);
                    assert_eq!(opened(), vec![format!(r"\Device\NPF_{}", b.id)]);
                    break;
                }
                assert!(now.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(c.cancel_intent());
            assert!(!c.is_active());
            assert!(c.start_gate(false) == StartGate::Busy);
            let stopped = Instant::now();
            loop {
                if let Some((outcome, retry)) = c.reap_session(Instant::now()) {
                    assert_eq!(outcome, SessionOutcome::Stopped);
                    assert!(!retry);
                    break;
                }
                assert!(stopped.elapsed() < Duration::from_secs(3));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(c.start_gate(false) == StartGate::Ready);
            assert!(c.reap_session(Instant::now()).is_none());
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
