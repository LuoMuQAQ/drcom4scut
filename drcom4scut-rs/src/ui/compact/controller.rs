//! Hidden, lightweight controller. It owns every piece of background state and
//! never allocates painting resources. All OS calls that can re-enter a window
//! procedure run without holding a `RefCell` borrow.

use std::cell::RefCell;
use std::path::PathBuf;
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
use crate::coreproc::{self, OwnedCore};
use crate::health::{status_view, HealthMonitor};
use crate::logtail::LogTail;
use crate::model::{normalize_mac, Adapter, LinkState, Settings};
use crate::platform::{self, NpcapStatus};
use crate::{adapters, paths, settings};

use super::{
    window, PREVIEW_CMD_CLEAR_FIELDS, PREVIEW_CMD_OPEN_SETTINGS, PREVIEW_STATE_CONNECTING,
    PREVIEW_STATE_DEGRADED, PREVIEW_STATE_ERROR, PREVIEW_STATE_FIRST_USE, PREVIEW_STATE_OFFLINE,
    PREVIEW_STATE_ONLINE, PREVIEW_STATE_WAITING, WM_APP_CONNECT, WM_APP_DISCONNECT, WM_APP_EXIT,
    WM_APP_OPEN, WM_APP_PREVIEW, WM_APP_STATE, WM_APP_UI_PREVIEW,
};
use crate::ui::tray::Tray;
use crate::ui::winutil;

const CONTROLLER_CLASS: PCWSTR = w!("DrcomNativeController");
const TIMER_POLL: usize = 1;
const TIMER_MS: u32 = 2000;
const TIMER_PREVIEW: usize = 2;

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

#[derive(Clone, Debug, Default)]
pub(super) struct Draft {
    pub username: String,
    pub password: String,
}

pub(super) struct Controller {
    preview: bool,
    preview_theme: Option<bool>,
    preview_dpi: Option<u32>,
    preview_work: Option<(i32, i32)>,
    preview_tray_unavailable: bool,
    preview_open_settings: bool,
    silent_start: bool,
    exiting: bool,
    ui: HWND,
    settings: Settings,
    adapters: Vec<Adapter>,
    adapter_sel: i32,
    link_state: LinkState,
    status_title: String,
    status_detail: String,
    desired_running: bool,
    manual_pause: bool,
    starting: bool,
    connect_enabled: bool,
    core_path: Option<PathBuf>,
    core: Option<OwnedCore>,
    tray: Option<Tray>,
    icon_small: IconHandle,
    backoff: ReconnectBackoff,
    health: Option<HealthMonitor>,
    log_tail: LogTail,
    suppress_exit_failure: bool,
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
            exiting: false,
            ui: HWND(std::ptr::null_mut()),
            settings: Settings::default(),
            adapters: Vec::new(),
            adapter_sel: 0,
            link_state: LinkState::Offline,
            status_title: "未连接".into(),
            status_detail: "未连接".into(),
            desired_running: false,
            manual_pause: true,
            starting: false,
            connect_enabled: true,
            core_path: None,
            core: None,
            tray: None,
            icon_small: windows::Win32::UI::WindowsAndMessaging::HICON(std::ptr::null_mut()),
            backoff: ReconnectBackoff::new(),
            health: None,
            log_tail: LogTail::default(),
            suppress_exit_failure: false,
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
                self.desired_running = true;
                self.manual_pause = false;
                self.link_state = LinkState::Connecting;
                self.status_title = "正在连接".into();
                self.status_detail = "正在认证校园网".into();
            }
            "online" => {
                self.desired_running = true;
                self.manual_pause = false;
                self.link_state = LinkState::Online;
                self.status_title = "已连接".into();
                self.status_detail = "校园网认证成功".into();
            }
            "waiting" => {
                self.desired_running = true;
                self.manual_pause = false;
                self.link_state = LinkState::Waiting;
                self.status_title = "等待网络".into();
                self.status_detail = "网络可用后自动连接".into();
            }
            "degraded" => {
                self.desired_running = true;
                self.manual_pause = false;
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
    }

    fn selected_adapter(&self) -> Option<&Adapter> {
        if self.adapter_sel <= 0 {
            None
        } else {
            self.adapters.get((self.adapter_sel - 1) as usize)
        }
    }

    fn adapter_name(&self) -> String {
        self.selected_adapter()
            .map(Adapter::display_name)
            .unwrap_or_else(|| "自动选择".into())
    }

    fn is_active(&self) -> bool {
        self.desired_running
            || matches!(
                self.link_state,
                LinkState::Online
                    | LinkState::Connecting
                    | LinkState::Waiting
                    | LinkState::Degraded
            )
    }

    fn view_model(&self) -> ViewModel {
        ViewModel {
            preview: self.preview,
            link_state: self.link_state,
            status_title: self.status_title.clone(),
            status_detail: self.status_detail.clone(),
            active: self.is_active(),
            connect_enabled: self.connect_enabled,
            toggles: [
                self.settings.auto_login,
                self.settings.remember_password,
                self.settings.start_with_windows,
                self.settings.minimize_to_tray,
            ],
            adapter_name: self.adapter_name(),
            adapter_sel: self.adapter_sel,
            minimize_to_tray: self.settings.minimize_to_tray,
            preview_theme: self.preview_theme,
            preview_dpi: self.preview_dpi,
            preview_work: self.preview_work,
        }
    }

    fn initial_fields(&self) -> InitialFields {
        InitialFields {
            username: self.settings.username.clone(),
            password: if self.settings.remember_password {
                self.settings.password.clone()
            } else {
                String::new()
            },
        }
    }

    /// Capture the two editable fields and the selected adapter into settings.
    fn capture(&mut self, draft: Option<Draft>) -> Settings {
        if let Some(draft) = draft {
            self.settings.username = draft.username.trim().to_string();
            self.settings.password = draft.password;
        }
        let (id, mac) = self
            .selected_adapter()
            .map(|a| (a.id.clone(), a.mac.clone()))
            .unwrap_or_default();
        self.settings.adapter_id = id;
        self.settings.mac = mac;
        self.settings.clone()
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(mut core) = self.core.take() {
            let _ = core.stop();
        }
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
        Some(f(&mut (*p).borrow_mut()))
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
        initialize_real(hwnd);
        let silent = with_ctrl(hwnd, |c| c.silent_start).unwrap_or(true);
        if !silent && show_ui(hwnd).is_none() && !preview {
            let _ = MessageBoxW(
                None,
                w!("无法创建主窗口。"),
                w!("校园网"),
                MB_OK | MB_ICONWARNING,
            );
        }
        SetTimer(Some(hwnd), TIMER_POLL, TIMER_MS, None);
    }
    Some(hwnd)
}

// ---------------------------------------------------------------------------
// Window procedure and UI lifecycle
// ---------------------------------------------------------------------------

unsafe extern "system" fn controller_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != 0 && msg == taskbar_created_message() {
        let old = with_ctrl(hwnd, |c| c.tray.take());
        drop(old);
        maintain_tray(hwnd);
        return LRESULT(0);
    }
    match msg {
        WM_TIMER => {
            if wp.0 == TIMER_POLL {
                on_timer(hwnd);
            } else if wp.0 == TIMER_PREVIEW {
                on_preview_timer(hwnd);
            }
            LRESULT(0)
        }
        WM_APP_OPEN => {
            show_ui(hwnd);
            LRESULT(0)
        }
        WM_APP_CONNECT => {
            let existing = with_ctrl(hwnd, |c| {
                c.silent_start = false;
                (c.is_active(), c.ui)
            });
            show_ui(hwnd);
            let (active, old_ui) = existing.unwrap_or((false, HWND(std::ptr::null_mut())));
            if !active {
                let draft = if !old_ui.0.is_null() && IsWindow(Some(old_ui)).as_bool() {
                    window::read_draft(old_ui)
                } else {
                    None
                };
                user_connect(hwnd, draft);
            }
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
        c.ui
    })?;
    if !existing.0.is_null() && IsWindow(Some(existing)).as_bool() {
        window::activate_existing(existing);
        return Some(existing);
    }
    let ui = window::create_ui(ctrl)?;
    with_ctrl(ctrl, |c| c.ui = ui);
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

pub(super) unsafe fn toggle_setting(ctrl: HWND, index: usize, value: bool) -> Result<(), String> {
    let Some((preview, previous)) = with_ctrl(ctrl, |c| {
        let previous = c.settings.clone();
        match index {
            0 => c.settings.auto_login = value,
            1 => c.settings.remember_password = value,
            2 => c.settings.start_with_windows = value,
            _ => c.settings.minimize_to_tray = value,
        }
        (c.preview, previous)
    }) else {
        return Err("控制器不可用。".into());
    };
    if preview {
        notify_ui(ctrl);
        return Ok(());
    }
    let next = with_ctrl(ctrl, |c| c.settings.clone()).unwrap_or_default();
    let mut result = settings::save(&next).map_err(|e| e.message().to_string());
    if result.is_ok() && index == 2 {
        if let Ok(exe) = std::env::current_exe() {
            result = apply_startup(next.start_with_windows, &exe);
        }
    }
    if let Err(e) = result {
        let restored = with_ctrl(ctrl, |c| {
            c.settings.auto_login = previous.auto_login;
            c.settings.remember_password = previous.remember_password;
            c.settings.start_with_windows = previous.start_with_windows;
            c.settings.minimize_to_tray = previous.minimize_to_tray;
            c.settings.clone()
        })
        .unwrap_or_default();
        let _ = settings::save(&restored);
        notify_ui(ctrl);
        return Err(e);
    }
    notify_ui(ctrl);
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

/// Refresh the real adapter list when a menu opens and return the current list
/// and selection for the native popup menu.
pub(super) unsafe fn adapters_for_menu(ctrl: HWND) -> Option<(Vec<Adapter>, i32)> {
    let preview = with_ctrl(ctrl, |c| c.preview)?;
    if preview {
        return with_ctrl(ctrl, |c| (c.adapters.clone(), c.adapter_sel));
    }
    let fresh = adapters::enumerate();
    let result = with_ctrl(ctrl, |c| {
        let chosen = c.selected_adapter().cloned();
        let chosen_mac = chosen
            .as_ref()
            .map(|a| normalize_mac(&a.mac))
            .unwrap_or_default();
        let new_sel = chosen
            .as_ref()
            .and_then(|chosen| {
                fresh.iter().position(|a| {
                    a.id.eq_ignore_ascii_case(&chosen.id)
                        || (!chosen_mac.is_empty() && normalize_mac(&a.mac) == chosen_mac)
                })
            })
            .map(|i| i as i32 + 1)
            .unwrap_or(0);
        c.adapters = fresh;
        c.adapter_sel = new_sel;
        let (id, mac) = c
            .selected_adapter()
            .map(|a| (a.id.clone(), a.mac.clone()))
            .unwrap_or_default();
        c.settings.adapter_id = id;
        c.settings.mac = mac;
        (c.adapters.clone(), c.adapter_sel)
    });
    notify_ui(ctrl);
    result
}

pub(super) unsafe fn submit_connect(ctrl: HWND, draft: Option<Draft>) {
    user_connect(ctrl, draft);
}

pub(super) unsafe fn disconnect_from_ui(ctrl: HWND) {
    disconnect(ctrl);
}

/// Called from the UI's WM_CLOSE. Returns true when the UI may destroy itself
/// into the tray; false keeps the window visible (tray unavailable / save fail).
pub(super) unsafe fn request_close_to_tray(ctrl: HWND, ui: HWND, draft: Draft) -> bool {
    let Some(preview) = with_ctrl(ctrl, |c| c.preview) else {
        return false;
    };
    if preview {
        with_ctrl(ctrl, |c| {
            c.capture(Some(draft));
        });
        if with_ctrl(ctrl, |c| c.preview_tray_unavailable).unwrap_or(false) {
            show_warning(
                Some(ui),
                "无法隐藏到托盘",
                "系统托盘暂不可用，窗口将保持打开。",
            );
            return false;
        }
        return true;
    }
    ensure_tray(ctrl);
    let has_tray = with_ctrl(ctrl, |c| c.tray.is_some()).unwrap_or(false);
    if !has_tray {
        show_warning(
            Some(ui),
            "无法隐藏到托盘",
            "系统托盘暂不可用，窗口会保持打开并自动重试。",
        );
        return false;
    }
    let captured = with_ctrl(ctrl, |c| c.capture(Some(draft))).unwrap_or_default();
    if let Err(e) = settings::save(&captured) {
        show_warning(
            Some(ui),
            "无法保存设置",
            &format!("{}\n窗口将保持打开，避免丢失当前设置。", e.message()),
        );
        return false;
    }
    true
}

// ---------------------------------------------------------------------------
// Preview-only simulation
// ---------------------------------------------------------------------------

unsafe fn preview_message(hwnd: HWND, code: usize, arg: usize) {
    if (0..=6).contains(&code) {
        preview_apply_state(hwnd, code);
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
                c.desired_running = false;
                c.manual_pause = true;
                c.link_state = LinkState::Offline;
                c.status_title = "未连接".into();
                c.status_detail = "未连接".into();
            }
            PREVIEW_STATE_FIRST_USE => {
                c.desired_running = false;
                c.manual_pause = true;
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
                c.desired_running = true;
                c.manual_pause = false;
                c.link_state = LinkState::Connecting;
                c.status_title = "正在连接".into();
                c.status_detail = "正在认证校园网".into();
            }
            PREVIEW_STATE_ONLINE => {
                c.desired_running = true;
                c.manual_pause = false;
                c.link_state = LinkState::Online;
                c.status_title = "已连接".into();
                c.status_detail = "校园网认证成功".into();
            }
            PREVIEW_STATE_WAITING => {
                c.desired_running = true;
                c.manual_pause = false;
                c.link_state = LinkState::Waiting;
                c.status_title = "等待网络".into();
                c.status_detail = "网络可用后自动连接".into();
            }
            PREVIEW_STATE_DEGRADED => {
                c.desired_running = true;
                c.manual_pause = false;
                c.link_state = LinkState::Degraded;
                c.status_title = "正在恢复".into();
                c.status_detail = "正在自动重新连接".into();
            }
            PREVIEW_STATE_ERROR => {
                c.desired_running = false;
                c.manual_pause = true;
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
        if c.link_state != LinkState::Connecting || !c.desired_running {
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
    ensure_tray(hwnd);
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
                        let detail = format!("{}\n将使用默认设置。", e.message());
                        set_status(hwnd, LinkState::Error, "设置迁移失败", &detail);
                        let text = winutil::wide(&detail);
                        let _ = startup_message(
                            hwnd,
                            PCWSTR(text.as_ptr()),
                            w!("设置迁移失败"),
                            MB_OK | MB_ICONWARNING,
                        );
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
            with_ctrl(hwnd, |c| c.settings = s);
        }
        Err(e) => {
            let detail = format!("{}\n将使用默认设置。", e.message());
            with_ctrl(hwnd, |c| {
                c.link_state = LinkState::Error;
                c.status_title = "设置迁移失败".into();
                c.status_detail = detail.clone();
                c.settings = Settings::default();
            });
            let text = winutil::wide(&detail);
            let _ = startup_message(
                hwnd,
                PCWSTR(text.as_ptr()),
                w!("设置迁移失败"),
                MB_OK | MB_ICONWARNING,
            );
        }
    }

    let list = adapters::enumerate();
    with_ctrl(hwnd, |c| {
        c.adapter_sel = adapters::select(&c.settings.adapter_id, &c.settings.mac, &list)
            .map(|i| i as i32 + 1)
            .unwrap_or(0);
        c.adapters = list;
    });
    let _ = paths::ensure_default_config();

    match platform::npcap_status() {
        NpcapStatus::Available => {}
        other => {
            with_ctrl(hwnd, |c| {
                c.connect_enabled = false;
                c.link_state = LinkState::Error;
                c.status_title = "缺少 Npcap".into();
                c.status_detail = "安装 Npcap 并启用 WinPcap 兼容模式后重新打开程序".into();
            });
            let ask = if other == NpcapStatus::FoundButNotX64 {
                "检测到 Npcap，但缺少 x64 的 wpcap.dll。请重新安装并启用 WinPcap API 兼容模式。\n\n是否打开官方下载页？"
            } else {
                "校园网核心需要 Npcap 驱动。安装时请启用 WinPcap API 兼容模式。\n\n是否打开 Npcap 官方下载页？"
            };
            let ask_w = winutil::wide(ask);
            let r = startup_message(
                hwnd,
                PCWSTR(ask_w.as_ptr()),
                w!("需要安装 Npcap"),
                MB_YESNO | MB_ICONINFORMATION,
            );
            if r == IDYES {
                let _ = ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://npcap.com/#download"),
                    None,
                    None,
                    SW_SHOW,
                );
            }
            refresh_tray(hwnd);
            notify_ui(hwnd);
            return;
        }
    }

    match coreproc::ensure_core_extracted() {
        Ok(p) => {
            with_ctrl(hwnd, |c| c.core_path = Some(p));
        }
        Err(e) => {
            let detail = e.to_string();
            with_ctrl(hwnd, |c| {
                c.connect_enabled = false;
                c.link_state = LinkState::Error;
                c.status_title = "需要修复安装".into();
                c.status_detail = detail.clone();
            });
            let text = winutil::wide(&format!(
                "{detail}\n\n安装版核心位于受保护目录，当前用户不能重写。请重新运行安装包修复。"
            ));
            let _ = startup_message(
                hwnd,
                PCWSTR(text.as_ptr()),
                w!("核心缺失或损坏"),
                MB_OK | MB_ICONWARNING,
            );
            refresh_tray(hwnd);
            notify_ui(hwnd);
            return;
        }
    }

    platform::remove_legacy_run_value();
    let start_with_windows = with_ctrl(hwnd, |c| c.settings.start_with_windows).unwrap_or(false);
    if start_with_windows {
        if let Ok(exe) = std::env::current_exe() {
            let _ = apply_startup(true, &exe);
        }
    }

    let desired = with_ctrl(hwnd, |c| {
        let complete =
            !c.settings.username.trim().is_empty() && !c.settings.password.trim().is_empty();
        c.desired_running = c.settings.auto_login && complete;
        c.manual_pause = !c.desired_running;
        c.desired_running
    })
    .unwrap_or(false);
    if desired {
        attempt_start(hwnd);
    } else {
        refresh_tray(hwnd);
        notify_ui(hwnd);
    }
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

unsafe fn user_connect(hwnd: HWND, draft: Option<Draft>) {
    let preview = with_ctrl(hwnd, |c| c.preview).unwrap_or(false);
    if preview {
        with_ctrl(hwnd, |c| {
            let draft = draft.clone().unwrap_or_else(|| Draft {
                username: c.settings.username.clone(),
                password: c.settings.password.clone(),
            });
            c.settings.username = draft.username.trim().to_string();
            c.settings.password = draft.password;
        });
        let (user, pass) = with_ctrl(hwnd, |c| {
            (c.settings.username.clone(), c.settings.password.clone())
        })
        .unwrap_or_default();
        if user.trim().is_empty() {
            set_status(hwnd, LinkState::Error, "连接失败", "请填写学号");
            return;
        }
        if pass.trim().is_empty() {
            set_status(hwnd, LinkState::Error, "连接失败", "请填写密码");
            return;
        }
        with_ctrl(hwnd, |c| {
            c.desired_running = true;
            c.manual_pause = false;
        });
        set_status(hwnd, LinkState::Connecting, "正在连接", "正在认证校园网");
        let _ = KillTimer(Some(hwnd), TIMER_PREVIEW);
        SetTimer(Some(hwnd), TIMER_PREVIEW, 1300, None);
        return;
    }

    let captured = with_ctrl(hwnd, |c| c.capture(draft)).unwrap_or_default();
    if captured.username.trim().is_empty() {
        set_status(hwnd, LinkState::Error, "连接失败", "请填写学号");
        return;
    }
    if captured.password.trim().is_empty() {
        set_status(hwnd, LinkState::Error, "连接失败", "请填写密码");
        return;
    }
    if let Err(e) = settings::save(&captured) {
        set_status(hwnd, LinkState::Error, "保存失败", e.message());
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Err(e) = apply_startup(captured.start_with_windows, &exe) {
            let owner = with_ctrl(hwnd, |c| {
                if !c.ui.0.is_null() && IsWindow(Some(c.ui)).as_bool() {
                    Some(c.ui)
                } else {
                    None
                }
            })
            .flatten();
            show_warning(owner, "开机启动", &e);
        }
    }
    with_ctrl(hwnd, |c| {
        c.settings = captured;
        c.manual_pause = false;
        c.desired_running = true;
        c.backoff.reset();
    });
    attempt_start(hwnd);
}

unsafe fn attempt_start(hwnd: HWND) {
    let Some((starting, exiting, desired, core_running)) = with_ctrl(hwnd, |c| {
        (
            c.starting,
            c.exiting,
            c.desired_running,
            c.core
                .as_ref()
                .map(|core| core.is_running())
                .unwrap_or(false),
        )
    }) else {
        return;
    };
    if starting || exiting || !desired || core_running {
        return;
    }

    let chosen = with_ctrl(hwnd, |c| c.selected_adapter().cloned()).flatten();
    let current = adapters::enumerate();
    if !adapters::connection_available(chosen.as_ref(), &current) {
        set_status(hwnd, LinkState::Waiting, "等待网络", "网络可用后将自动连接");
        return;
    }
    if coreproc::same_name_running() {
        with_ctrl(hwnd, |c| c.desired_running = false);
        set_status(
            hwnd,
            LinkState::Error,
            "启动失败",
            "检测到另一个校园网核心正在运行。为避免中断现有连接，本应用不会接管或关闭它。",
        );
        return;
    }
    let Some(core_path) = with_ctrl(hwnd, |c| c.core_path.clone()).flatten() else {
        set_status(hwnd, LinkState::Error, "启动失败", "核心尚未释放");
        return;
    };
    let Some(config_path) = paths::config_file() else {
        set_status(hwnd, LinkState::Error, "启动失败", "无法确定配置路径");
        return;
    };
    let (username, password, extra) = with_ctrl(hwnd, |c| {
        let username = c.settings.username.trim().to_string();
        let password = c.settings.password.clone();
        let extra: Vec<String> = c
            .selected_adapter()
            .filter(|a| !a.mac.is_empty())
            .map(|a| vec!["--mac".into(), a.mac.clone()])
            .unwrap_or_default();
        (username, password, extra)
    })
    .unwrap_or_default();

    with_ctrl(hwnd, |c| c.starting = true);
    let now = Instant::now();
    let log_tail = paths::core_log_file()
        .map(|p| LogTail::before_launch(&p))
        .unwrap_or_default();
    with_ctrl(hwnd, |c| c.backoff.record_launch(now));
    match coreproc::spawn_with_args(&core_path, &config_path, &username, &password, &extra) {
        Ok(core) => {
            with_ctrl(hwnd, |c| {
                c.core = Some(core);
                c.health = Some(HealthMonitor::new(now));
                c.log_tail = log_tail;
                c.starting = false;
            });
            set_status(
                hwnd,
                LinkState::Connecting,
                "正在连接",
                "正在进行校园网认证",
            );
        }
        Err(e) => {
            let msg = e.to_string();
            let (desired, delay) = with_ctrl(hwnd, |c| {
                let delay = c.backoff.record_failure(now);
                if msg.contains("另一个校园网核心") {
                    c.desired_running = false;
                }
                c.starting = false;
                (c.desired_running, delay)
            })
            .unwrap_or((false, std::time::Duration::from_secs(1)));
            if desired {
                let detail = format!("{} 秒后重试", delay.as_secs().max(1));
                set_status(hwnd, LinkState::Error, "启动失败", &detail);
            } else {
                set_status(hwnd, LinkState::Error, "启动失败", &msg);
            }
        }
    }
}

unsafe fn disconnect(hwnd: HWND) {
    let Some((preview, core)) = with_ctrl(hwnd, |c| {
        c.desired_running = false;
        c.manual_pause = true;
        c.backoff.reset();
        c.health = None;
        if c.preview {
            let _ = KillTimer(Some(hwnd), TIMER_PREVIEW);
            (true, c.core.take())
        } else {
            c.suppress_exit_failure = true;
            (false, c.core.take())
        }
    }) else {
        return;
    };
    if let Some(mut core) = core {
        let _ = core.stop();
    }
    if !preview {
        with_ctrl(hwnd, |c| c.suppress_exit_failure = false);
    }
    set_status(hwnd, LinkState::Offline, "未连接", "已手动断开");
}

unsafe fn begin_exit(hwnd: HWND) {
    let info = with_ctrl(hwnd, |c| {
        if c.exiting {
            return None;
        }
        c.exiting = true;
        Some((c.preview, c.ui))
    })
    .flatten();
    let Some((preview, ui)) = info else {
        return;
    };
    if preview {
        if !ui.0.is_null() && IsWindow(Some(ui)).as_bool() {
            let _ = DestroyWindow(ui);
        }
        let _ = DestroyWindow(hwnd);
        return;
    }

    let ui_alive = !ui.0.is_null() && IsWindow(Some(ui)).as_bool();
    let draft = if ui_alive {
        window::read_draft(ui)
    } else {
        None
    };
    let captured = with_ctrl(hwnd, |c| {
        c.desired_running = false;
        c.manual_pause = true;
        c.capture(draft)
    })
    .unwrap_or_default();
    let owner = if ui_alive { Some(ui) } else { None };
    if let Err(e) = settings::save(&captured) {
        show_warning(owner, "无法保存设置", e.message());
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = apply_startup(captured.start_with_windows, &exe);
    }
    let core = with_ctrl(hwnd, |c| {
        c.suppress_exit_failure = true;
        c.core.take()
    })
    .flatten();
    if let Some(mut core) = core {
        let _ = core.stop();
    }
    with_ctrl(hwnd, |c| c.suppress_exit_failure = false);
    let tray = with_ctrl(hwnd, |c| c.tray.take()).flatten();
    drop(tray);
    if ui_alive {
        let _ = DestroyWindow(ui);
    }
    let _ = DestroyWindow(hwnd);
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
    if preview || starting || exiting {
        return;
    }
    maintain_tray(hwnd);

    let Some((core_present, running, suppress)) = with_ctrl(hwnd, |c| {
        (
            c.core.is_some(),
            c.core
                .as_ref()
                .map(|core| core.is_running())
                .unwrap_or(false),
            c.suppress_exit_failure,
        )
    }) else {
        return;
    };
    if core_present && !running && !suppress {
        let retry = with_ctrl(hwnd, |c| {
            c.core = None;
            c.health = None;
            let retry = c.desired_running && !c.manual_pause;
            if retry {
                c.backoff.record_failure(Instant::now());
            }
            retry
        })
        .unwrap_or(false);
        if retry {
            set_status(
                hwnd,
                LinkState::Waiting,
                "等待重连",
                "核心意外退出，将自动重试",
            );
        }
    }

    let running = with_ctrl(hwnd, |c| {
        c.core
            .as_ref()
            .map(|core| core.is_running())
            .unwrap_or(false)
    })
    .unwrap_or(false);
    if running {
        let now = Instant::now();
        let log_path = paths::core_log_file();
        let observed = with_ctrl(hwnd, |c| {
            let lines = log_path.as_ref().and_then(|p| c.log_tail.poll(p).ok());
            let decision = c
                .health
                .get_or_insert_with(|| HealthMonitor::new(now))
                .observe(now, lines.as_deref());
            if decision.stable {
                c.backoff.reset();
            }
            let view = status_view(&decision);
            (
                view.state,
                view.title,
                view.detail,
                decision.restart_stalled,
                decision.monitoring_unavailable,
                c.desired_running,
                c.manual_pause,
            )
        });
        let Some((state, title, detail, restart_stalled, monitoring_unavailable, desired, manual)) =
            observed
        else {
            return;
        };
        set_status(hwnd, state, title, detail);
        if monitoring_unavailable {
            set_status(
                hwnd,
                LinkState::Degraded,
                "连接状态未知",
                "暂时无法读取认证日志，保留当前连接并等待监控恢复",
            );
        }
        if desired && !manual && restart_stalled {
            let core = with_ctrl(hwnd, |c| {
                c.suppress_exit_failure = true;
                c.core.take()
            })
            .flatten();
            if let Some(mut core) = core {
                let _ = core.stop();
            }
            with_ctrl(hwnd, |c| {
                c.suppress_exit_failure = false;
                c.backoff.record_failure(now);
                c.health = None;
            });
            set_status(
                hwnd,
                LinkState::Waiting,
                "等待重连",
                "认证核心长时间未恢复，正在重新连接",
            );
        }
        return;
    }

    let Some((desired, manual, enabled)) = with_ctrl(hwnd, |c| {
        (c.desired_running, c.manual_pause, c.connect_enabled)
    }) else {
        return;
    };
    if !desired || manual || !enabled {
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
    let dropped = with_ctrl(hwnd, |c| {
        if let Some(tray) = &c.tray {
            let tip = format!("校园网 · {}", c.status_title);
            if !tray.set_tooltip(&tip) {
                return c.tray.take();
            }
        }
        None
    });
    drop(dropped.flatten());
}

unsafe fn ensure_tray(hwnd: HWND) {
    let Some((preview, exiting, has_tray, icon_invalid)) = with_ctrl(hwnd, |c| {
        (
            c.preview,
            c.exiting,
            c.tray.is_some(),
            c.icon_small.0.is_null(),
        )
    }) else {
        return;
    };
    if preview || exiting || has_tray {
        return;
    }
    if icon_invalid {
        if let Some(path) = winutil::ensure_icon_file() {
            let cx = GetSystemMetrics(SM_CXSMICON).max(16);
            let cy = GetSystemMetrics(SM_CYSMICON).max(16);
            if let Some(icon) = winutil::load_icon(&path, cx, cy) {
                with_ctrl(hwnd, |c| {
                    if c.icon_small.0.is_null() {
                        c.icon_small = icon;
                    }
                });
            }
        }
    }
    let icon_opt = with_ctrl(hwnd, |c| {
        if !c.icon_small.0.is_null() {
            Some(c.icon_small)
        } else {
            LoadIconW(None, IDI_APPLICATION).ok()
        }
    })
    .flatten();
    let Some(icon) = icon_opt else {
        return;
    };
    let Some(tray) = Tray::create(hwnd, icon) else {
        return;
    };
    with_ctrl(hwnd, |c| {
        if c.tray.is_none() && !c.exiting {
            c.tray = Some(tray);
        } else {
            drop(tray);
        }
    });
    refresh_tray(hwnd);
}

unsafe fn maintain_tray(hwnd: HWND) {
    refresh_tray(hwnd);
    ensure_tray(hwnd);
}
