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
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetSystemMetrics, GetWindowLongPtrW, IsWindow,
    KillTimer, LoadIconW, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SetTimer, SetWindowLongPtrW, GWLP_USERDATA, IDI_APPLICATION, IDYES,
    MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE,
    SM_CXSMICON, SM_CYSMICON, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_NCDESTROY, WM_TIMER, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_POPUP,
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
type IconHandle = windows::Win32::UI::WindowsAndMessaging::HICON;

/// Non-secret immutable snapshot handed to the UI thread.
#[derive(Clone, Debug)]
pub(super) struct ViewModel {
    pub preview: bool,
    pub link_state: LinkState,
    pub status_title: String,
    pub status_detail: String,
    pub active: bool,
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
        if self.username.trim().is_empty() {
            Some("请填写学号")
        } else if self.password.trim().is_empty() {
            Some("请填写密码")
        } else {
            None
        }
    }
}

#[derive(PartialEq, Eq)]
enum StartGate {
    Ready,
    Blocked,
    Busy,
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
    settings_ready: bool,
    exiting: bool,
    exit_started: bool,
    opening_ui: bool,
    ui: HWND,
    settings: Settings,
    pending_save: Option<PreferenceWrite>,
    // The EDITs own the draft. The session survives window destruction and
    // owns the credentials used by every retry until the user cancels it.
    session: Option<Draft>,
    adapters: Vec<Adapter>,
    adapter_sel: i32,
    link_state: LinkState,
    status_title: String,
    status_detail: String,
    starting: bool,
    connect_enabled: bool,
    manager: SessionManager,
    stopping: Option<Instant>,
    session_wake: Arc<AtomicBool>,
    tray: Option<Tray>,
    tray_busy: bool,
    recover_tray: bool,
    tray_failures: u8,
    icon_small: IconHandle,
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
            settings_ready: preview,
            exiting: false,
            exit_started: false,
            opening_ui: false,
            ui: HWND(std::ptr::null_mut()),
            settings: Settings::default(),
            pending_save: None,
            session: None,
            adapters: Vec::new(),
            adapter_sel: 0,
            link_state: LinkState::Offline,
            status_title: "未连接".into(),
            status_detail: "未连接".into(),
            starting: false,
            connect_enabled: preview,
            manager: SessionManager::default(),
            stopping: None,
            session_wake: Arc::new(AtomicBool::new(false)),
            tray: None,
            tray_busy: false,
            recover_tray: false,
            tray_failures: 0,
            icon_small: windows::Win32::UI::WindowsAndMessaging::HICON(std::ptr::null_mut()),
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
        if self.exiting || self.starting || self.is_active() != retry || self.manager.active().is_some() {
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
    }

    /// A manual disconnect cancels intent first. A live manager remains
    /// owned until its worker has actually completed, including during exit.
    fn cancel_intent(&mut self) -> bool {
        self.session = None;
        self.backoff.reset();
        self.health = None;
        if let Some(core) = self.manager.active() {
            core.request_stop();
            self.stopping.get_or_insert(Instant::now());
        }
        self.stopping.is_some()
    }

    fn reap_session(&mut self, now: Instant) -> Option<(SessionOutcome, bool)> {
        let outcome = self.manager.reap()?;
        self.stopping = None;
        self.health = None;
        if matches!(outcome, SessionOutcome::ConfigurationError(_)) { self.session = None; }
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
            connect_enabled: self.connect_enabled && self.stopping.is_none() && !self.exiting,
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

    fn discard_stale_password(&self, draft: &mut Draft) {
        if draft.username.trim() != self.settings.username && !draft.password_edited {
            draft.password.clear();
        }
    }

    /// Stage a settings write without mutating the session or the last saved
    /// settings. Only accept EDIT contents from the inactive form.
    fn capture(&self, draft: Option<&Draft>) -> Settings {
        let mut next = self.settings.for_persistence();
        if let Some(draft) = draft.filter(|_| !self.is_active()) {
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
                    } else if let Some(draft) = draft {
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
        if !self.icon_small.0.is_null() {
            winutil::destroy_icon(self.icon_small);
            self.icon_small = windows::Win32::UI::WindowsAndMessaging::HICON(std::ptr::null_mut());
        }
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
                finish_preferences(hwnd, false);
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
            }
            let auto = with_ctrl(hwnd, |c| {
                c.initializing = false;
                if c.exiting { None } else { c.auto_login_credentials() }
            }).flatten();
            if with_ctrl(hwnd, |c| c.exiting) == Some(true) {
                begin_exit(hwnd);
            } else {
                if let Some(draft) = auto { let _ = begin_connection(hwnd, draft, false); }
                if with_ctrl(hwnd, |c| !c.silent_start) == Some(true) && show_ui(hwnd).is_none() {
                    let _ = MessageBoxW(None, w!("无法创建主窗口。"), w!("校园网"), MB_OK | MB_ICONWARNING);
                }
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

fn persist_preferences(before: &Settings, next: &Settings) -> Result<(), String> {
    settings::save(next).map_err(|e| e.message().to_string())?;
    if next.start_with_windows != before.start_with_windows {
        let result = std::env::current_exe().map_err(|e| e.to_string())
            .and_then(|exe| apply_startup(next.start_with_windows, &exe));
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
        let job = std::thread::Builder::new().spawn(move || persist_preferences(&old, &new))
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
pub(super) unsafe fn finish_preferences(ctrl: HWND, wait: bool) -> bool {
    loop {
        match with_ctrl(ctrl, |c| c.collect_save(wait)) {
            Some(Ok(false)) if wait => continue,
            Some(Ok(false)) => return false,
            Some(Ok(true)) => {
                let _ = KillTimer(Some(ctrl), TIMER_PREFERENCES);
                return true;
            }
            Some(Err(e)) => {
                let _ = KillTimer(Some(ctrl), TIMER_PREFERENCES);
                notify_ui(ctrl);
                let owner = with_ctrl(ctrl, |c| c.ui).filter(|h| !h.is_invalid());
                show_warning(owner, "无法保存设置", &format!("{e}\n未保存的偏好更改已撤回。"));
                return false;
            }
            None => return false,
        }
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
        finish_preferences(ctrl, true);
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
        if !preview {
            if let Err(e) = settings::save(&next) {
                show_warning(Some(ui), "无法保存设置", &format!("{}\n窗口将保持打开，避免丢失当前设置。", e.message()));
                return false;
            }
        }
        with_ctrl(ctrl, |c| c.settings = next);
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

unsafe fn initialize_real(hwnd: HWND) {
    update_tray(hwnd, true, false);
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
                        let detail = e.message().to_string();
                        set_status(hwnd, LinkState::Error, "设置迁移失败", &detail);
                        let text = winutil::wide(&detail);
                        let _ = startup_message(
                            hwnd,
                            PCWSTR(text.as_ptr()),
                            w!("设置迁移失败"),
                            MB_OK | MB_ICONWARNING,
                        );
                        return;
                    }
                }
            }
            Err(e) => {
                with_ctrl(hwnd, |c| {
                    c.connect_enabled = false;
                    c.link_state = LinkState::Error;
                    c.status_title = "需要初始化".into();
                    c.status_detail = "当前用户数据目录无法创建。请重新运行安装包以初始化此账户，不要回落到 LocalAppData。".into();
                });
                let text = winutil::wide(&format!(
                    "安装版不能把数据写到 LocalAppData。请重新运行安装包完成本用户初始化。\n{e}"
                ));
                let _ = startup_message(
                    hwnd,
                    PCWSTR(text.as_ptr()),
                    w!("用户数据未初始化"),
                    MB_OK | MB_ICONWARNING,
                );
                refresh_tray(hwnd);
                notify_ui(hwnd);
                return;
            }
        }
    }

    match settings::migrate_legacy() {
        Ok(s) => {
            with_ctrl(hwnd, |c| {
                c.settings = s.for_persistence();
                c.settings_ready = true;
            });
        }
        Err(e) => {
            let detail = e.message().to_string();
            with_ctrl(hwnd, |c| {
                c.link_state = LinkState::Error;
                c.status_title = "设置迁移失败".into();
                c.status_detail = detail.clone();
            });
            let text = winutil::wide(&detail);
            let _ = startup_message(
                hwnd,
                PCWSTR(text.as_ptr()),
                w!("设置迁移失败"),
                MB_OK | MB_ICONWARNING,
            );
            return;
        }
    }

    let list = adapters::enumerate();
    with_ctrl(hwnd, |c| {
        if c.settings.adapter_id.is_empty() && c.settings.mac.is_empty() {
            if let Some(i) = adapters::select("", "", &list) {
                c.settings.adapter_id.clone_from(&list[i].id);
                c.settings.mac.clone_from(&list[i].mac);
            }
        }
        c.refresh_adapters(list);
    });
    if let Err(e) = paths::ensure_default_config() {
        set_status(hwnd, LinkState::Error, "配置初始化失败", &e.to_string());
        return;
    }

    if platform::npcap_status() != platform::NpcapStatus::Available {
        let detail = match drcom_core::driver_status() {
            Err(error) => error.to_string(),
            Ok(()) => "已找到 Packet.dll，但未检测到可用的 Npcap 或 WinPcap 驱动服务。".into(),
        };
        with_ctrl(hwnd, |c| c.connect_enabled = false);
        set_status(hwnd, LinkState::Error, "缺少可用驱动", &detail);
        let ask = winutil::wide(&format!("{detail}\n\n是否打开 Npcap 官方下载页？"));
        if startup_message(hwnd, PCWSTR(ask.as_ptr()), w!("需要安装 Npcap"), MB_YESNO | MB_ICONINFORMATION) == IDYES {
            let _ = ShellExecuteW(None, w!("open"), w!("https://npcap.com/#download"), None, None, SW_SHOW);
        }
        return;
    }
    if with_ctrl(hwnd, |c| c.exiting) == Some(true) { return; }

    platform::remove_legacy_run_value();
    let start_with_windows = with_ctrl(hwnd, |c| c.settings.start_with_windows).unwrap_or(false);
    if start_with_windows {
        if let Ok(exe) = std::env::current_exe() {
            let _ = apply_startup(true, &exe);
        }
    }

    with_ctrl(hwnd, |c| c.connect_enabled = true);
    refresh_tray(hwnd);
    notify_ui(hwnd);
}

unsafe fn startup_message(
    hwnd: HWND,
    text: PCWSTR,
    caption: PCWSTR,
    style: MESSAGEBOX_STYLE,
) -> MESSAGEBOX_RESULT {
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
    MessageBoxW(owner, text, caption, style)
}

unsafe fn show_warning(owner: Option<HWND>, title: &str, text: &str) {
    let title_w = winutil::wide(title);
    let text_w = winutil::wide(text);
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
    if !finish_preferences(hwnd, true) { return None; }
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
        if !preview {
            if let Err(e) = settings::save(&next) {
                set_status(hwnd, LinkState::Error, "保存失败", e.message());
                return None;
            }
        }
        with_ctrl(hwnd, |c| c.settings = next);
    }
    with_ctrl(hwnd, |c| c.begin_session(draft));
    attempt_start(hwnd);
    None
}

unsafe fn attempt_start(hwnd: HWND) {
    let Some((gate, preview, credentials)) = with_ctrl(hwnd, |c| {
        (c.start_gate(true), c.preview, c.session.clone())
    }) else {
        return;
    };
    if gate != StartGate::Ready {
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
    with_ctrl(hwnd, |c| c.starting = true);

    let chosen = with_ctrl(hwnd, |c| c.selected_adapter().cloned()).flatten();
    let current = adapters::enumerate();
    if !adapters::connection_available(chosen.as_ref(), &current) {
        with_ctrl(hwnd, |c| c.starting = false);
        set_status(hwnd, LinkState::Waiting, "等待网络", "网络可用后将自动连接");
        return;
    }
    if legacy_core::same_name_running() {
        with_ctrl(hwnd, |c| { c.session = None; c.starting = false; });
        set_status(
            hwnd,
            LinkState::Error,
            "启动失败",
            "检测到另一个校园网核心正在运行。为避免中断现有连接，本应用不会接管或关闭它。",
        );
        return;
    }
    let Some(config_path) = paths::config_file() else {
        with_ctrl(hwnd, |c| { c.session = None; c.starting = false; });
        set_status(hwnd, LinkState::Error, "启动失败", "无法确定配置路径");
        return;
    };
    let mac = chosen.as_ref()
        .and_then(|a| adapters::match_identity(&a.id, &a.mac, &current))
        .map(|i| current[i].mac.clone()).filter(|mac| !mac.is_empty());
    let now = Instant::now();
    let Some(data_root) = paths::root() else { return; };
    let config = SessionConfig { username: credentials.username, password: credentials.password,
        mac, config_file: config_path, data_root };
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
    if let Some(Err(e)) = save_result { show_warning(Some(ui), "无法保存设置", &e); }
    if with_ctrl(hwnd, |c| c.manager.active().is_none() && c.pending_save.is_none()) == Some(true) { let _ = DestroyWindow(hwnd); }
    else {
        SetTimer(Some(hwnd), TIMER_POLL, STOP_POLL_MS, None);
        set_status(hwnd, LinkState::Waiting, "正在退出", "正在下线并回收认证资源");
    }
}

// ---------------------------------------------------------------------------
// Background timer, tray and status
// ---------------------------------------------------------------------------

unsafe fn on_timer(hwnd: HWND) {
    let Some((preview, starting, exiting)) =
        with_ctrl(hwnd, |c| (c.preview, c.starting, c.exiting))
    else {
        return;
    };
    if preview || starting || with_ctrl(hwnd, |c| c.initializing).unwrap_or(true) { return; }
    if exiting {
        finish_preferences(hwnd, false);
        with_ctrl(hwnd, |c| { let _ = c.reap_session(Instant::now()); });
        if with_ctrl(hwnd, |c| c.manager.active().is_none() && c.pending_save.is_none()) == Some(true) {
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
    if exiting { return; }
    let snapshot = with_ctrl(hwnd, |c| c.manager.active().map(|core| core.snapshot())).flatten();
    if let Some(snapshot) = snapshot {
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
    let Some((can, cooling, secs)) = with_ctrl(hwnd, |c| {
        (
            c.backoff.can_attempt(now),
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
    let Some((mut tray, tip, icon)) = with_ctrl(hwnd, |c| {
        if c.preview || c.exiting || c.tray_busy || (!allow_create && c.tray.is_none()) {
            return None;
        }
        c.tray_busy = true;
        Some((c.tray.take(), format!("校园网 · {}", c.status_title), c.icon_small))
    }).flatten() else { return false };
    if reset || tray.as_ref().is_some_and(|t| !t.set_tooltip(&tip)) {
        tray = None;
    }
    if allow_create && tray.is_none() {
        let icon = if icon.is_invalid() {
            let owned = winutil::ensure_icon_file().and_then(|path| {
                let cx = GetSystemMetrics(SM_CXSMICON).max(16);
                let cy = GetSystemMetrics(SM_CYSMICON).max(16);
                winutil::load_icon(&path, cx, cy)
            });
            if let Some(owned) = owned {
                if with_ctrl(hwnd, |c| c.icon_small = owned).is_none() {
                    winutil::destroy_icon(owned);
                    return false;
                }
                owned
            } else {
                LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
            }
        } else { icon };
        if with_ctrl(hwnd, |c| !c.exiting) == Some(true) {
            tray = Tray::create(hwnd, icon, &tip);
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
        use drcom_core::{SessionStatus, offline::start_controller_peer};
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
            let id = start_controller_peer(&mut c.manager, SessionConfig {
                username: username.into(), password: password.into(), mac: Some(mac.into()),
                config_file: config_file.clone(), data_root: root.clone(),
            }).unwrap();
            assert!(id > previous_id);
            previous_id = id;
            c.health = Some(HealthMonitor::new(now));
            assert!(c.start_gate(false) == StartGate::Busy);
            loop {
                let snapshot = c.manager.active().unwrap().snapshot();
                if snapshot.status == SessionStatus::Healthy {
                    let decision = c.health.as_mut().unwrap().observe_snapshot(Instant::now(), Some(&snapshot));
                    assert_eq!(status_view(&decision).state, LinkState::Online);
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
