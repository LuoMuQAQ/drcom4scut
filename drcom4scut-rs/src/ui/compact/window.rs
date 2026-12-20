//! On-demand native main window. Everything visual (window, native EDITs,
//! fonts, GDI+ state, cached DIBs, trailing animation timers) lives here and is
//! released by destroying the window; background work stays in controller.rs.

use std::cell::RefCell;
use std::sync::Once;
use std::time::Instant;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, EndPaint, GdiFlush, GetStockObject, InvalidateRect,
    RedrawWindow, ScreenToClient, SetBkColor, SetBkMode, SetDCBrushColor, SetTextColor, DC_BRUSH, HDC, PAINTSTRUCT,
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, SRCCOPY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::SetWindowTheme;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::model::LinkState;
use crate::ui::textfield;
use crate::ui::winutil;

use super::controller::{self, Draft, ViewModel};
use super::dropdown::Dropdown;
use super::paint::{self, dip, Gfx, Layout, Theme, HEIGHT, WIDTH};
use super::{
    PREVIEW_CMD_ACTION, PREVIEW_CMD_CLEAR_FIELDS, PREVIEW_CMD_CLOSE_SETTINGS,
    PREVIEW_CMD_DISCONNECT, PREVIEW_CMD_FOCUS_PASS, PREVIEW_CMD_FOCUS_USER,
    PREVIEW_CMD_MENU_AUTOCLOSE, PREVIEW_CMD_OPEN_SETTINGS, PREVIEW_CMD_QUERY,
    PREVIEW_CMD_SET_ADAPTER, PREVIEW_CMD_SET_DPI, PREVIEW_CMD_THEME_DARK, PREVIEW_CMD_THEME_LIGHT,
    PREVIEW_CMD_THEME_SYSTEM, PREVIEW_CMD_TOGGLE_EYE, PREVIEW_CMD_TOGGLE_SETTING, WM_APP_CONNECT,
    WM_APP_FIELD_LEAVE, WM_APP_FOCUS_NEXT, WM_APP_LAYOUT, WM_APP_STATE, WM_APP_UI_PREVIEW,
    WM_MOUSELEAVE_LOCAL,
};

const MAIN_CLASS: PCWSTR = w!("DrcomNativeMainWnd");
const WINDOW_TITLE: &str = crate::install::APP_DISPLAY_NAME;
const TIMER_ANIM: usize = 1;
const TIMER_MENU_CLOSE: usize = 2;
const TIMER_ADAPTERS: usize = 3;
const SPINNER_MS: u32 = 33;
const SWITCH_MS: u32 = 10;
const TOGGLE_MS: f32 = 180.0;
const ID_USER: isize = 1001;
const ID_PASS: isize = 1002;
const ES_AUTOHSCROLL: i32 = 0x0080;
const ES_PASSWORD: i32 = 0x0020;
const EM_SETPASSWORDCHAR: u32 = 0x00CC;
const EM_GETPASSWORDCHAR: u32 = 0x00D2;
const PASSWORD_MASK: usize = 0x2022;
const EM_SETLIMITTEXT: u32 = 0x00C5;
const EM_SETCUEBANNER: u32 = 0x1501;
const HTCAPTION_LOCAL: usize = 2;
const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;
const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_CLOAK: u32 = 13;
const DWMWCP_ROUND: i32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hit {
    None,
    Drag,
    Settings,
    Min,
    Close,
    UserField,
    PassField,
    Eye,
    Adapter,
    OptionRow(usize),
    Remember,
    Auto,
    Action,
    Toggle(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Focus {
    None,
    User,
    Pass,
    Eye,
    Adapter,
    Remember,
    Auto,
    Action,
    Settings,
    Min,
    Close,
    Toggle(usize),
}

#[derive(Clone, Copy, Debug)]
enum Cmd {
    MoveFocus { forward: bool },
    ToggleSetting(usize),
    SetSetting { index: usize, value: bool },
    ToggleEye,
    Action,
    OpenAdapterMenu,
    OpenSettings(bool),
    Minimize,
    Close,
}

pub(super) struct Ui {
    pub controller: HWND,
    pub hwnd: HWND,
    pub preview: bool,
    pub dpi: u32,
    pub display_dpi: u32,
    pub dark: bool,
    pub theme_override: Option<bool>,
    pub preview_dpi: Option<u32>,
    pub preview_work: Option<(i32, i32)>,
    pub reduced_motion: bool,
    pub page_settings: bool,
    pub hwnd_user: HWND,
    pub hwnd_pass: HWND,
    pub pass_revealed: bool,
    // Owner of the native EDIT contents, independent of any preference writes.
    password_owner: String,
    password_edited: bool,
    closing: bool,
    pub focus: Focus,
    pub keyboard: bool,
    pub hover: Hit,
    pub pressed: Option<Hit>,
    pub layout: Layout,
    pub gfx: Option<Gfx>,
    pub vm: ViewModel,
    pub scene_dirty: bool,
    /// Presented positions of the four preference switches (0..1).
    pub switch_val: [f32; 4],
    switch_from: [f32; 4],
    switch_to: [f32; 4],
    switch_start: [Instant; 4],
    switch_frames: u32,
    pub spinner_angle: f32,
    spinner_last: Instant,
    timer_ms: u32,
    tracking_mouse: HWND,
    layout_pending: bool,
    layout_in_progress: bool,
    pub dropdown: Option<Dropdown>,
    scan: Option<std::thread::JoinHandle<Vec<crate::model::Adapter>>>,
    icons: [Option<winutil::AppIcon>; 2],
}

type UiCell = RefCell<Ui>;

unsafe fn with_ui<R>(hwnd: HWND, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const UiCell;
    if p.is_null() {
        None
    } else {
        (*p).try_borrow_mut().ok().map(|mut ui| f(&mut ui))
    }
}

// ---------------------------------------------------------------------------
// Win32 helpers shared with textfield.rs
// ---------------------------------------------------------------------------

pub(crate) unsafe fn parent_paper(child: HWND) -> COLORREF {
    let parent = GetParent(child).ok();
    let dark = parent
        .and_then(|p| with_ui(p, |ui| ui.dark))
        .unwrap_or_else(winutil::is_system_dark_mode);
    Theme::for_dark(dark).paper
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: HWND,
        attribute: u32,
        value: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
    fn DwmFlush() -> i32;
}

#[repr(C)]
struct MonitorInfoLocal {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
}

#[link(name = "user32")]
extern "system" {
    fn MonitorFromPoint(pt: POINT, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfoLocal) -> i32;
}

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(monitor: isize, dpi_type: i32, x: *mut u32, y: *mut u32) -> i32;
}

pub(super) unsafe fn monitor_at_cursor(hwnd: HWND) -> (u32, RECT) {
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let monitor = MonitorFromPoint(pt, 2);
    let mut info = MonitorInfoLocal {
        cb_size: std::mem::size_of::<MonitorInfoLocal>() as u32,
        rc_monitor: RECT::default(),
        rc_work: RECT::default(),
        dw_flags: 0,
    };
    let work = if monitor != 0 && GetMonitorInfoW(monitor, &mut info) != 0 {
        info.rc_work
    } else {
        winutil::work_area()
    };
    let mut dpi = 0u32;
    let mut dpi_y = 0u32;
    let dpi =
        if monitor != 0 && GetDpiForMonitor(monitor, 0, &mut dpi, &mut dpi_y) == 0 && dpi >= 96 {
            dpi
        } else {
            let w = winutil::window_dpi(hwnd);
            if w >= 96 {
                w
            } else {
                winutil::screen_dpi()
            }
        };
    (dpi, work)
}

fn effective_dpi(display_dpi: u32, work: RECT) -> u32 {
    let avail_w = (work.right - work.left).max(1);
    let avail_h = (work.bottom - work.top).max(1);
    display_dpi
        .max(96)
        .min((avail_w as u64 * 96 / paint::WIDTH as u64).max(1) as u32)
        .min((avail_h as u64 * 96 / paint::HEIGHT as u64).max(1) as u32)
}

pub(super) fn placement(display_dpi: u32, anchor: Option<RECT>, work: RECT) -> (u32, RECT) {
    let eff = effective_dpi(display_dpi, work);
    let w = dip(eff, WIDTH).max(1);
    let h = dip(eff, HEIGHT).max(1);
    let (x, y) = match anchor {
        Some(a) => (
            a.left.clamp(work.left, (work.right - w).max(work.left)),
            a.top.clamp(work.top, (work.bottom - h).max(work.top)),
        ),
        None => (
            work.left + (work.right - work.left - w).max(0) / 2,
            work.top + (work.bottom - work.top - h).max(0) / 2,
        ),
    };
    (
        eff,
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
    )
}

fn system_animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && enabled != 0
}

unsafe fn apply_window_frame(hwnd: HWND, dark: bool) {
    let pref = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        (&pref as *const i32).cast(),
        4,
    );
    let val: i32 = if dark { 1 } else { 0 };
    if DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&val as *const i32).cast(),
        4,
    ) != 0
    {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
            (&val as *const i32).cast(),
            4,
        );
    }
}

unsafe fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn set_window_text(hwnd: HWND, text: &str) {
    let w = wide(text);
    let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
}

unsafe fn edit_text(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

// ---------------------------------------------------------------------------
// Public lifecycle API used by controller.rs
// ---------------------------------------------------------------------------

pub(super) unsafe fn create_ui(ctrl: HWND) -> Option<HWND> {
    let instance = GetModuleHandleW(None).ok()?;
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(main_proc),
            hInstance: instance.into(),
            lpszClassName: MAIN_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
    });
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        MAIN_CLASS,
        PCWSTR(wide(WINDOW_TITLE).as_ptr()),
        WS_POPUP | WS_SYSMENU | WS_CLIPCHILDREN,
        0,
        0,
        1,
        1,
        None,
        None,
        Some(instance.into()),
        None,
    )
    .ok()?;
    if !build_ui(hwnd, ctrl, instance.into()) {
        let _ = DestroyWindow(hwnd);
        return None;
    }
    Some(hwnd)
}

unsafe fn build_ui(
    hwnd: HWND,
    ctrl: HWND,
    instance: windows::Win32::Foundation::HINSTANCE,
) -> bool {
    let Some(vm) = controller::snapshot(ctrl) else {
        return false;
    };
    let Some(fields) = controller::initial_fields(ctrl) else {
        return false;
    };
    let (monitor_dpi, actual_work) = monitor_at_cursor(hwnd);
    let work = vm.preview_work.map_or(actual_work, |(w, h)| RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    });
    let display_dpi = vm.preview_dpi.unwrap_or(monitor_dpi);
    let (eff, bounds) = placement(display_dpi, None, work);
    let theme_override = if vm.preview { vm.preview_theme } else { None };
    let dark = theme_override.unwrap_or_else(winutil::is_system_dark_mode);
    let reduced_motion = !system_animations_enabled();
    let gfx = Gfx::new(eff);
    let line_h = winutil::measure_line_height(gfx.fonts.edit);
    let layout = Layout::new(eff, line_h);

    let child_style = |extra: u32| WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | extra);
    let user = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("EDIT"),
        w!(""),
        child_style(ES_AUTOHSCROLL as u32),
        layout.edit_user.left,
        layout.edit_user.top,
        paint::rect_w(layout.edit_user),
        paint::rect_h(layout.edit_user),
        Some(hwnd),
        Some(HMENU(ID_USER as *mut core::ffi::c_void)),
        Some(instance),
        None,
    )
    .unwrap_or_default();
    let pass = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("EDIT"),
        w!(""),
        child_style((ES_AUTOHSCROLL | ES_PASSWORD) as u32),
        layout.edit_pass.left,
        layout.edit_pass.top,
        paint::rect_w(layout.edit_pass),
        paint::rect_h(layout.edit_pass),
        Some(hwnd),
        Some(HMENU(ID_PASS as *mut core::ffi::c_void)),
        Some(instance),
        None,
    )
    .unwrap_or_default();
    if user.0.is_null() || pass.0.is_null() {
        let _ = DestroyWindow(user);
        let _ = DestroyWindow(pass);
        return false;
    }
    let _ = SetWindowTheme(user, w!(""), w!(""));
    let _ = SetWindowTheme(pass, w!(""), w!(""));
    for edit in [user, pass] {
        let _ = SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(511)), None);
        let _ = SendMessageW(
            edit,
            WM_SETFONT,
            Some(WPARAM(gfx.fonts.edit.0 as usize)),
            Some(LPARAM(0)),
        );
    }
    let cue_user = wide("请输入学号");
    let cue_pass = wide("请输入密码");
    let _ = SendMessageW(
        user,
        EM_SETCUEBANNER,
        Some(WPARAM(1)),
        Some(LPARAM(cue_user.as_ptr() as isize)),
    );
    let _ = SendMessageW(
        pass,
        EM_SETCUEBANNER,
        Some(WPARAM(1)),
        Some(LPARAM(cue_pass.as_ptr() as isize)),
    );
    let _ = SendMessageW(pass, EM_SETPASSWORDCHAR, Some(WPARAM(0x2022)), None);
    textfield::attach(user, 0);
    textfield::attach(pass, 1);
    set_window_text(user, &fields.username);
    set_window_text(pass, &fields.password);
    let _ = SetWindowPos(
        hwnd,
        None,
        bounds.left,
        bounds.top,
        bounds.right - bounds.left,
        bounds.bottom - bounds.top,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    let toggles = vm.toggles;
    let switches = [
        if toggles[0] { 1.0 } else { 0.0 },
        if toggles[1] { 1.0 } else { 0.0 },
        if toggles[2] { 1.0 } else { 0.0 },
        if toggles[3] { 1.0 } else { 0.0 },
    ];
    let ui = Ui {
        controller: ctrl,
        hwnd,
        preview: vm.preview,
        dpi: eff,
        display_dpi,
        dark,
        theme_override,
        preview_dpi: vm.preview_dpi,
        preview_work: vm.preview_work,
        reduced_motion,
        page_settings: false,
        hwnd_user: user,
        hwnd_pass: pass,
        pass_revealed: false,
        password_owner: fields.username.trim().to_owned(),
        password_edited: false,
        closing: false,
        focus: Focus::None,
        keyboard: false,
        hover: Hit::None,
        pressed: None,
        layout,
        gfx: Some(gfx),
        vm,
        scene_dirty: true,
        switch_val: switches,
        switch_from: switches,
        switch_to: switches,
        switch_start: [Instant::now(); 4],
        switch_frames: 0,
        spinner_angle: 0.0,
        spinner_last: Instant::now(),
        timer_ms: 0,
        tracking_mouse: HWND::default(),
        layout_pending: false,
        layout_in_progress: false,
        dropdown: None,
        scan: None,
        icons: [None, None],
    };
    apply_window_frame(hwnd, dark);
    // Native controls start hidden until visibility is synchronized below.
    let _ = ShowWindow(user, SW_HIDE);
    let _ = ShowWindow(pass, SW_HIDE);
    SetWindowLongPtrW(
        hwnd,
        GWLP_USERDATA,
        Box::into_raw(Box::new(RefCell::new(ui))) as isize,
    );
    refresh_window_icons(hwnd, display_dpi);
    sync_ui(hwnd);
    true
}

unsafe fn refresh_window_icons(hwnd: HWND, dpi: u32) {
    for (index, small) in [true, false].into_iter().enumerate() {
        let size = winutil::icon_size(dpi, small);
        if with_ui(hwnd, |ui| {
            ui.icons[index]
                .as_ref()
                .is_some_and(|icon| icon.size == size && icon.from_resource)
        }) != Some(false)
        {
            continue;
        }
        if let Some(icon) = winutil::app_icon(size) {
            SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(if small {
                    ICON_SMALL as usize
                } else {
                    ICON_BIG as usize
                })),
                Some(LPARAM(icon.handle.0 as isize)),
            );
            with_ui(hwnd, |ui| ui.icons[index] = Some(icon));
        }
    }
}

/// Reveal the window only after a complete first frame has been composed.
pub(super) unsafe fn reveal_ui(hwnd: HWND) {
    let cloak: i32 = 1;
    let cloaked = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&cloak as *const i32).cast(), 4) == 0;
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = RedrawWindow(
        Some(hwnd),
        None,
        None,
        RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN | RDW_UPDATENOW,
    );
    let _ = GdiFlush();
    if cloaked {
        let _ = DwmFlush();
        let uncloak: i32 = 0;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&uncloak as *const i32).cast(), 4);
    }
    let _ = SetForegroundWindow(hwnd);
    refresh_pointer(hwnd);
    eval_anim_timer(hwnd);
}

pub(super) unsafe fn activate_existing(hwnd: HWND) {
    if IsIconic(hwnd).as_bool() {
        let _ = ShowWindow(hwnd, SW_RESTORE);
    } else {
        let _ = ShowWindow(hwnd, SW_SHOW);
    }
    let _ = SetForegroundWindow(hwnd);
    refresh_pointer(hwnd);
    eval_anim_timer(hwnd);
}

pub(super) unsafe fn read_draft(hwnd: HWND) -> Option<Draft> {
    let (user, pass, owner, edited) = with_ui(hwnd, |ui| {
        (!ui.vm.active).then(|| {
            (ui.hwnd_user, ui.hwnd_pass, ui.password_owner.clone(), ui.password_edited)
        })
    }).flatten()?;
    let username = edit_text(user);
    let matches = owner.is_empty() || owner == username.trim();
    Some(Draft {
        username,
        password: if matches { edit_text(pass) } else { String::new() },
        password_edited: edited && matches,
    })
}

// ---------------------------------------------------------------------------
// Window procedure
// ---------------------------------------------------------------------------

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            handle_paint(hwnd);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            handle_printclient(hwnd, HDC(wp.0 as *mut _));
            LRESULT(0)
        }
        WM_SIZE => {
            if wp.0 != SIZE_MINIMIZED as usize {
                schedule_layout(hwnd);
            }
            eval_anim_timer(hwnd);
            LRESULT(0)
        }
        WM_SHOWWINDOW => {
            update_anim_timer(hwnd, wp.0 != 0 && !IsIconic(hwnd).as_bool());
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DPICHANGED => {
            if lp.0 != 0 {
                let suggested = *(lp.0 as *const RECT);
                let new_dpi = (wp.0 & 0xffff) as u32;
                let work = winutil::rect_work_area(suggested);
                relayout_window(hwnd, new_dpi, Some(suggested), work);
                refresh_window_icons(hwnd, new_dpi);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            handle_setting_change(hwnd);
            if msg == WM_SETTINGCHANGE {
                refresh_window_icons(hwnd, winutil::window_dpi(hwnd));
                schedule_layout(hwnd);
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_EXITSIZEMOVE => {
            schedule_layout(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_APP_LAYOUT => {
            refresh_layout(hwnd);
            LRESULT(0)
        }
        WM_SETCURSOR if lp.0 & 0xffff == HTCLIENT as isize && refresh_pointer(hwnd) => LRESULT(1),
        WM_MOUSEWHEEL if menu_open(hwnd) => {
            let delta = (wp.0 >> 16) as i16;
            with_ui(hwnd, |ui| {
                if let Some(menu) = ui.dropdown.as_mut() {
                    menu.wheel(delta);
                    ui.pressed = None;
                }
            });
            refresh_pointer(hwnd);
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            // Windows suppresses WM_SETCURSOR during capture.
            if GetCapture() == hwnd {
                with_ui(hwnd, |ui| {
                    if let Some(menu) = &mut ui.dropdown {
                        menu.dirty |= menu.keyboard;
                        menu.keyboard = false;
                    }
                });
                refresh_pointer(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_LOCAL | WM_APP_FIELD_LEAVE => {
            let source = if msg == WM_MOUSELEAVE_LOCAL { hwnd } else { HWND(wp.0 as *mut _) };
            with_ui(hwnd, |ui| {
                if ui.tracking_mouse == source {
                    ui.tracking_mouse = HWND::default();
                }
            });
            refresh_pointer(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            handle_lbutton_down(hwnd, lp);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            handle_lbutton_up(hwnd, lp);
            LRESULT(0)
        }
        WM_CANCELMODE | WM_RBUTTONDOWN if menu_open(hwnd) => {
            close_dropdown(hwnd);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            close_dropdown(hwnd);
            let dirty = with_ui(hwnd, |ui| ui.pressed.take().is_some()).unwrap_or(false);
            if dirty {
                with_ui(hwnd, |ui| ui.scene_dirty = true);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            refresh_pointer(hwnd);
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if !matches!(wp.0, 0x0d | 0x20) || lp.0 & (1 << 30) == 0 {
                handle_keydown(hwnd, wp);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            handle_command(hwnd, wp, lp);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => handle_ctlcolor(hwnd, HDC(wp.0 as *mut _)),
        WM_APP_STATE => {
            sync_ui(hwnd);
            LRESULT(0)
        }
        WM_APP_FOCUS_NEXT => {
            execute(hwnd, Cmd::MoveFocus { forward: wp.0 == 0 });
            LRESULT(0)
        }
        WM_APP_CONNECT => {
            connect_command(hwnd);
            LRESULT(0)
        }
        WM_APP_UI_PREVIEW => {
            handle_preview_ui(hwnd, wp.0, lp.0 as usize);
            LRESULT(0)
        }
        WM_TIMER => {
            if wp.0 == TIMER_MENU_CLOSE {
                let _ = KillTimer(Some(hwnd), TIMER_MENU_CLOSE);
                close_dropdown(hwnd);
            } else if wp.0 == TIMER_ADAPTERS {
                finish_scan(hwnd);
            } else if wp.0 == TIMER_ANIM {
                handle_anim_timer(hwnd);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            handle_close(hwnd);
            LRESULT(0)
        }
        WM_ACTIVATE => {
            if wp.0 & 0xffff == 0 {
                close_dropdown(hwnd);
            }
            with_ui(hwnd, |ui| ui.scene_dirty = true);
            let _ = InvalidateRect(Some(hwnd), None, false);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DESTROY => {
            let ctrl = with_ui(hwnd, |ui| {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                let _ = KillTimer(Some(hwnd), TIMER_MENU_CLOSE);
                let _ = KillTimer(Some(hwnd), TIMER_ADAPTERS);
                ui.timer_ms = 0;
                ui.controller
            });
            if let Some(ctrl) = ctrl {
                controller::ui_destroyed(ctrl, hwnd);
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let p = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut UiCell;
            let result = DefWindowProcW(hwnd, msg, wp, lp);
            if !p.is_null() {
                drop(Box::from_raw(p));
            }
            result
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------------------
// Painting, controller synchronization and animation timers
// ---------------------------------------------------------------------------

unsafe fn render_if_needed(hwnd: HWND) {
    with_ui(hwnd, |ui| {
        let missing = ui.gfx.as_ref().and_then(|g| g.surface.as_ref())
            .is_none_or(|s| s.w != ui.layout.w || s.h != ui.layout.h);
        if ui.scene_dirty || missing {
            paint::render_scene(ui);
            ui.scene_dirty = false;
        } else if let (Some(menu), Some(gfx)) = (&ui.dropdown, &mut ui.gfx) {
            if menu.dirty {
                if let Some(dc) = gfx.surface.as_ref().map(|s| s.hdc) {
                    paint::draw_dropdown(gfx, dc, menu, Theme::for_dark(ui.dark), ui.hover, ui.pressed);
                }
            }
        }
        if let Some(menu) = &mut ui.dropdown { menu.dirty = false; }
    });
}

unsafe fn handle_paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let r = ps.rcPaint;
    if r.right > r.left && r.bottom > r.top {
        render_if_needed(hwnd);
        let mem = with_ui(hwnd, |ui| {
            ui.gfx
                .as_ref()
                .and_then(|g| g.surface.as_ref().map(|s| s.hdc))
        })
        .flatten();
        if let Some(mem) = mem {
            let _ = BitBlt(
                hdc,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                Some(mem),
                r.left,
                r.top,
                SRCCOPY,
            );
            let _ = GdiFlush();
        }
    }
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn handle_printclient(hwnd: HWND, hdc: HDC) {
    render_if_needed(hwnd);
    let mut rc = RECT::default();
    if GetClientRect(hwnd, &mut rc).is_ok() {
        let mem = with_ui(hwnd, |ui| {
            ui.gfx
                .as_ref()
                .and_then(|g| g.surface.as_ref().map(|s| s.hdc))
        })
        .flatten();
        if let Some(mem) = mem {
            let _ = BitBlt(
                hdc,
                rc.left,
                rc.top,
                rc.right - rc.left,
                rc.bottom - rc.top,
                Some(mem),
                rc.left,
                rc.top,
                SRCCOPY,
            );
            let _ = GdiFlush();
        }
    }
}

unsafe fn handle_ctlcolor(hwnd: HWND, hdc: HDC) -> LRESULT {
    let dark = with_ui(hwnd, |ui| ui.dark).unwrap_or(false);
    let theme = Theme::for_dark(dark);
    let _ = SetTextColor(hdc, theme.text);
    let _ = SetBkColor(hdc, theme.paper);
    let _ = SetDCBrushColor(hdc, theme.paper);
    let _ = SetBkMode(hdc, windows::Win32::Graphics::Gdi::OPAQUE);
    LRESULT(GetStockObject(DC_BRUSH).0 as isize)
}

unsafe fn handle_command(hwnd: HWND, wp: WPARAM, lp: LPARAM) {
    let code = (wp.0 >> 16) & 0xffff;
    let ctl = HWND(lp.0 as *mut core::ffi::c_void);
    match code {
        0x0100 => {
            // EN_SETFOCUS: keep the logical focus and the painted field border
            // in sync with mouse-driven focus inside the native EDITs.
            let target = with_ui(hwnd, |ui| {
                if ctl == ui.hwnd_user {
                    Some(Focus::User)
                } else if ctl == ui.hwnd_pass {
                    Some(Focus::Pass)
                } else {
                    None
                }
            })
            .flatten();
            if let Some(target) = target {
                with_ui(hwnd, |ui| {
                    ui.focus = target;
                    ui.keyboard = false;
                    ui.scene_dirty = true;
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        0x0200 => {
            // EN_KILLFOCUS
            with_ui(hwnd, |ui| ui.scene_dirty = true);
            let _ = InvalidateRect(Some(hwnd), None, false);
        }
        0x0300 => {
            // EN_CHANGE is synchronous. Read/write the native controls outside
            // the borrow, including the nested notification when clearing a password.
            let Some((user, pass)) = with_ui(hwnd, |ui| (ui.hwnd_user, ui.hwnd_pass)) else {
                return;
            };
            let account = edit_text(user);
            if ctl == pass {
                with_ui(hwnd, |ui| {
                    ui.password_owner = account.trim().to_owned();
                    ui.password_edited = true;
                });
            } else if ctl == user && with_ui(hwnd, |ui| {
                !ui.password_owner.is_empty() && ui.password_owner != account.trim()
            }) == Some(true) {
                mask_password(hwnd);
                set_window_text(pass, "");
            }
        }
        _ => {}
    }
}

struct SyncEffects {
    show_edits: bool,
    focus_main: bool,
    mask_password: bool,
    restore_password: bool,
}

fn bool01(v: bool) -> f32 {
    if v {
        1.0
    } else {
        0.0
    }
}

fn apply_vm(ui: &mut Ui, vm: ViewModel, now: Instant) -> SyncEffects {
    let prev_toggles = ui.vm.toggles;
    let prev_active = ui.vm.active;
    let prev_state = ui.vm.link_state;
    ui.vm = vm;
    let toggles = ui.vm.toggles;
    let active = ui.vm.active;
    if active && !prev_active {
        ui.password_owner.clone_from(&ui.vm.account);
        ui.password_edited = false;
    }

    if ui.page_settings {
        for i in 0..4 {
            if toggles[i] != prev_toggles[i] {
                ui.switch_to[i] = bool01(toggles[i]);
                if ui.reduced_motion { ui.switch_val[i] = ui.switch_to[i]; }
                ui.switch_from[i] = ui.switch_val[i];
                ui.switch_start[i] = now;
                ui.switch_frames = 0;
            }
        }
    } else {
        for i in 0..4 {
            let v = bool01(toggles[i]);
            ui.switch_val[i] = v;
            ui.switch_from[i] = v;
            ui.switch_to[i] = v;
        }
    }
    if ui.vm.link_state == LinkState::Connecting && prev_state != LinkState::Connecting {
        ui.spinner_angle = 0.0;
        ui.spinner_last = now;
    }

    let show_edits = !ui.page_settings && !active;
    let mut focus_main = false;
    if ui.page_settings {
        if !matches!(
            ui.focus,
            Focus::Toggle(_) | Focus::Settings | Focus::Min | Focus::Close
        ) {
            ui.focus = Focus::Settings;
            ui.keyboard = false;
            focus_main = true;
        }
    } else if active {
        if !matches!(ui.focus, Focus::Settings | Focus::Min | Focus::Close) {
            if !prev_active
                || matches!(
                    ui.focus,
                    Focus::User
                        | Focus::Pass
                        | Focus::Eye
                        | Focus::Adapter
                        | Focus::Remember
                        | Focus::Auto
                        | Focus::Toggle(_)
                        | Focus::None
                )
            {
                if !matches!(ui.focus, Focus::Action) || !prev_active {
                    ui.focus = Focus::Action;
                    ui.keyboard = false;
                    focus_main = true;
                }
            }
        }
    } else if matches!(ui.focus, Focus::Toggle(_)) {
        ui.focus = Focus::None;
        focus_main = true;
        ui.keyboard = false;
    }
    if !show_edits {
        let actual = unsafe { GetFocus() };
        if actual == ui.hwnd_user || actual == ui.hwnd_pass {
            focus_main = true;
        }
    }
    ui.scene_dirty = true;
    SyncEffects {
        show_edits,
        focus_main,
        mask_password: active || prev_active || ui.page_settings,
        restore_password: prev_active && !active && toggles[1] && !ui.password_edited,
    }
}

unsafe fn sync_ui(hwnd: HWND) {
    let Some(ctrl) = with_ui(hwnd, |ui| ui.controller) else {
        return;
    };
    let Some(vm) = controller::snapshot(ctrl) else {
        return;
    };
    if vm.active {
        close_dropdown(hwnd);
    }
    let now = Instant::now();
    let effects = with_ui(hwnd, |ui| apply_vm(ui, vm, now));
    let Some(effects) = effects else {
        return;
    };
    let (user, pass) = with_ui(hwnd, |ui| (ui.hwnd_user, ui.hwnd_pass))
        .unwrap_or((HWND(std::ptr::null_mut()), HWND(std::ptr::null_mut())));
    if effects.mask_password {
        mask_password(hwnd);
    }
    // The UI may have been recreated while "remember" was off. Restore a
    // newly remembered session only on return to the form, before showing it.
    if effects.restore_password && GetWindowTextLengthW(pass) == 0 {
        if let Some(saved) = controller::initial_fields(ctrl) {
            if !saved.password.is_empty() && saved.username.trim() == edit_text(user).trim() {
                set_window_text(pass, &saved.password);
                with_ui(hwnd, |ui| ui.password_edited = false);
            }
        }
    }
    if effects.focus_main {
        let _ = SetFocus(Some(hwnd));
    }
    if !user.0.is_null() && !pass.0.is_null() {
        let cmd = if effects.show_edits {
            SW_SHOWNA
        } else {
            SW_HIDE
        };
        let _ = ShowWindow(user, cmd);
        let _ = ShowWindow(pass, cmd);
        if effects.show_edits {
            let _ = InvalidateRect(Some(user), None, false);
            let _ = InvalidateRect(Some(pass), None, false);
        }
    }
    let _ = InvalidateRect(Some(hwnd), None, false);
    refresh_pointer(hwnd);
    eval_anim_timer(hwnd);
}

unsafe fn handle_setting_change(hwnd: HWND) {
    let Some((override_theme, dark)) = with_ui(hwnd, |ui| (ui.theme_override, ui.dark)) else {
        return;
    };
    let new_dark = override_theme.unwrap_or_else(winutil::is_system_dark_mode);
    let new_reduced = !system_animations_enabled();
    let mut invalidate = false;
    with_ui(hwnd, |ui| {
        if ui.dark != new_dark {
            ui.dark = new_dark;
            if let Some(gfx) = ui.gfx.as_mut() {
                gfx.clear_theme_caches();
            }
            ui.scene_dirty = true;
            invalidate = true;
        }
        if ui.reduced_motion != new_reduced {
            ui.reduced_motion = new_reduced;
            if new_reduced && ui.page_settings {
                for i in 0..4 {
                    ui.switch_val[i] = ui.switch_to[i];
                }
            }
            ui.scene_dirty = true;
            invalidate = true;
        }
    });
    if invalidate || dark != new_dark {
        apply_window_frame(hwnd, new_dark);
        let _ = RedrawWindow(Some(hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN);
    }
    eval_anim_timer(hwnd);
}

pub(super) fn spinner_patch_rect(center: (i32, i32), dpi: u32, w: i32, h: i32) -> RECT {
    let half = dip(dpi, 9.0).max(4);
    RECT {
        left: (center.0 - half).clamp(0, (w - 1).max(0)),
        top: (center.1 - half).clamp(0, (h - 1).max(0)),
        right: (center.0 + half + 1).clamp(1, w.max(1)),
        bottom: (center.1 + half + 1).clamp(1, h.max(1)),
    }
}

fn spinner_eligible(page: bool, state: LinkState, reduced: bool, visible: bool) -> bool {
    !page && state == LinkState::Connecting && !reduced && visible
}

unsafe fn tick_spinner(hwnd: HWND) {
    let mut patch_rect = None;
    with_ui(hwnd, |ui| {
        if !spinner_eligible(ui.page_settings, ui.vm.link_state, ui.reduced_motion, true) { return; }
        let dpi = ui.dpi;
        let center = ui.layout.spinner_center;
        let w = ui.layout.w;
        let h = ui.layout.h;
        let angle = ui.spinner_angle;
        let color = Theme::for_dark(ui.dark).accent;
        let pr = spinner_patch_rect(center, dpi, w, h);
        patch_rect = Some(pr);
        if ui.scene_dirty { return; }
        let Some(gfx) = ui.gfx.as_mut() else {
            return;
        };
        let Some(surface_dc) = gfx.surface.as_ref().map(|s| s.hdc) else {
            ui.scene_dirty = true;
            return;
        };
        let Some(patch_dc) = gfx.spinner_patch.as_ref().map(|s| s.hdc) else {
            ui.scene_dirty = true;
            return;
        };
        let (pw, ph) = (paint::rect_w(pr), paint::rect_h(pr));
        let _ = BitBlt(
            surface_dc,
            pr.left,
            pr.top,
            pw,
            ph,
            Some(patch_dc),
            0,
            0,
            SRCCOPY,
        );
        let _ = GdiFlush();
        paint::draw_spinner_angle(surface_dc, center, dpi, color, angle);
    });
    if let Some(pr) = patch_rect {
        let _ = InvalidateRect(Some(hwnd), Some(&pr), false);
    }
}

unsafe fn eval_anim_timer(hwnd: HWND) {
    update_anim_timer(hwnd, IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool());
}

unsafe fn update_anim_timer(hwnd: HWND, visible: bool) {
    let Some((need, running, dirty)) = with_ui(hwnd, |ui| {
        let spinner = spinner_eligible(ui.page_settings, ui.vm.link_state, ui.reduced_motion, visible);
        if !spinner {
            if let Some(gfx) = ui.gfx.as_mut() { gfx.spinner_patch = None; }
        }
        let toggling = visible && ui.page_settings && !ui.reduced_motion && ui.switch_val != ui.switch_to;
        let dirty = !visible && ui.switch_val != ui.switch_to;
        if dirty {
            ui.switch_val = ui.switch_to;
            ui.scene_dirty = true;
        }
        let interval = if toggling { SWITCH_MS } else if spinner { SPINNER_MS } else { 0 };
        (interval, ui.timer_ms, dirty)
    }) else { return };
    if dirty {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    if need == running { return; }
    if running != 0 { let _ = KillTimer(Some(hwnd), TIMER_ANIM); }
    let ok = need != 0 && SetTimer(Some(hwnd), TIMER_ANIM, need, None) != 0;
    with_ui(hwnd, |ui| {
        ui.timer_ms = if ok { need } else { 0 };
        ui.spinner_last = Instant::now();
        if !ok && need == SWITCH_MS {
            ui.switch_val = ui.switch_to;
            ui.scene_dirty = true;
        }
    });
    if !ok && need == SWITCH_MS { let _ = InvalidateRect(Some(hwnd), None, false); }
}

fn switch_position(from: f32, to: f32, elapsed_ms: f32) -> f32 {
    let duration = TOGGLE_MS * (to - from).abs().sqrt();
    if elapsed_ms >= duration { return to; }
    let t = elapsed_ms / duration;
    // Smooth start and finish without jumping half the track in the first frame.
    from + (to - from) * t * t * (3.0 - 2.0 * t)
}

unsafe fn handle_anim_timer(hwnd: HWND) {
    let now = Instant::now();
    let visible = IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool();
    if !visible {
        update_anim_timer(hwnd, false);
        return;
    }
    let state = with_ui(hwnd, |ui| {
        if ui.timer_ms == 0 { return (false, false, None); }
        let mut changed = [false; 4];
        if ui.page_settings && !ui.reduced_motion {
            for (i, moving) in changed.iter_mut().enumerate() {
                if ui.switch_val[i] != ui.switch_to[i] {
                    let elapsed = now.saturating_duration_since(ui.switch_start[i]).as_secs_f32() * 1000.0;
                    ui.switch_val[i] = switch_position(ui.switch_from[i], ui.switch_to[i], elapsed);
                    *moving = true;
                }
            }
        }
        let connecting = spinner_eligible(ui.page_settings, ui.vm.link_state, ui.reduced_motion, visible);
        if connecting {
            let dt = now.saturating_duration_since(ui.spinner_last).as_secs_f32().min(0.25);
            ui.spinner_last = now;
            ui.spinner_angle = (ui.spinner_angle + dt / 0.8 * 360.0) % 360.0;
        }
        let moving = changed.contains(&true);
        let patch = if moving {
            ui.switch_frames += 1;
            paint::update_switches(ui, changed)
        } else { None };
        (moving, connecting, patch)
    });
    if let Some((moving, connecting, patch)) = state {
        if moving {
            let _ = InvalidateRect(Some(hwnd), patch.as_ref().map(|r| r as *const RECT), false);
        } else if connecting {
            tick_spinner(hwnd);
        }
    }
    eval_anim_timer(hwnd);
}

// ---------------------------------------------------------------------------
// DPI / work-area layout
// ---------------------------------------------------------------------------

unsafe fn schedule_layout(hwnd: HWND) {
    with_ui(hwnd, |ui| {
        if !ui.layout_pending && !ui.layout_in_progress {
            ui.layout_pending =
                PostMessageW(Some(hwnd), WM_APP_LAYOUT, WPARAM(0), LPARAM(0)).is_ok();
        }
    });
}

unsafe fn refresh_layout(hwnd: HWND) {
    with_ui(hwnd, |ui| ui.layout_pending = false);
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_ok() {
        let dpi = winutil::window_dpi(hwnd);
        let work = winutil::rect_work_area(rect);
        relayout_window(hwnd, dpi, Some(rect), work);
    }
}

unsafe fn relayout_window(hwnd: HWND, display_dpi: u32, anchor: Option<RECT>, work: RECT) {
    let Some((in_progress, forced_dpi, old_dpi, preview_work)) = with_ui(hwnd, |ui| {
        (
            ui.layout_in_progress,
            ui.preview_dpi,
            ui.dpi,
            ui.preview_work,
        )
    }) else {
        return;
    };
    if in_progress || IsIconic(hwnd).as_bool() {
        return;
    }
    let work = preview_work.map_or(work, |(w, h)| RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    });
    let target_display = forced_dpi.unwrap_or(display_dpi);
    let (eff, bounds) = placement(target_display, anchor, work);
    let mut current = RECT::default();
    let _ = GetWindowRect(hwnd, &mut current);
    if eff == old_dpi && current == bounds {
        return;
    }
    with_ui(hwnd, |ui| ui.layout_in_progress = true);

    let mut old_fonts = None;
    if eff != old_dpi {
        let new_fonts = paint::Fonts::new(eff);
        let line_h = winutil::measure_line_height(new_fonts.edit);
        let new_layout = Layout::new(eff, line_h);
        let new_body = new_fonts.edit;
        let swapped = with_ui(hwnd, |ui| {
            ui.dpi = eff;
            ui.display_dpi = target_display;
            ui.layout = new_layout;
            if !ui.page_settings {
                let sw = [
                    bool01(ui.vm.toggles[0]),
                    bool01(ui.vm.toggles[1]),
                    bool01(ui.vm.toggles[2]),
                    bool01(ui.vm.toggles[3]),
                ];
                ui.switch_val = sw;
                ui.switch_from = sw;
                ui.switch_to = sw;
            }
            ui.scene_dirty = true;
            if let Some(gfx) = ui.gfx.as_mut() {
                Some(gfx.replace_fonts(eff, new_fonts))
            } else {
                // No graphics object existed: release the freshly created one.
                drop(new_fonts);
                None
            }
        });
        let swapped = swapped.flatten();
        if let Some(fonts) = swapped {
            old_fonts = Some(fonts);
            let edits = with_ui(hwnd, |ui| (ui.hwnd_user, ui.hwnd_pass))
                .unwrap_or((HWND(std::ptr::null_mut()), HWND(std::ptr::null_mut())));
            for edit in [edits.0, edits.1] {
                if !edit.0.is_null() {
                    let _ = SendMessageW(
                        edit,
                        WM_SETFONT,
                        Some(WPARAM(new_body.0 as usize)),
                        Some(LPARAM(0)),
                    );
                }
            }
        }
    } else {
        with_ui(hwnd, |ui| ui.display_dpi = target_display);
    }
    drop(old_fonts);

    let info = with_ui(hwnd, |ui| {
        (
            ui.layout.edit_user,
            ui.layout.edit_pass,
            ui.hwnd_user,
            ui.hwnd_pass,
            !ui.page_settings && !ui.vm.active,
            ui.dark,
        )
    });
    if let Some((edit_user, edit_pass, user, pass, show_edits, dark)) = info {
        let _ = SetWindowPos(
            hwnd,
            None,
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
        for (edit, r) in [(user, edit_user), (pass, edit_pass)] {
            if !edit.0.is_null() {
                let _ = SetWindowPos(
                    edit,
                    None,
                    r.left,
                    r.top,
                    paint::rect_w(r),
                    paint::rect_h(r),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let _ = ShowWindow(edit, if show_edits { SW_SHOWNA } else { SW_HIDE });
                let _ = InvalidateRect(Some(edit), None, false);
            }
        }
        apply_window_frame(hwnd, dark);
    }
    with_ui(hwnd, |ui| {
        ui.layout_in_progress = false;
        ui.scene_dirty = true;
    });
    refresh_pointer(hwnd);
    let _ = InvalidateRect(Some(hwnd), None, false);
    eval_anim_timer(hwnd);
}

// ---------------------------------------------------------------------------
// Input: hit testing, mouse, keyboard and focus
// ---------------------------------------------------------------------------

fn lparam_xy(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 as u32 & 0xffff) as i16 as i32;
    let y = ((lp.0 as u32) >> 16) as i16 as i32;
    (x, y)
}

fn hit_test(l: &Layout, page_settings: bool, active: bool, x: i32, y: i32) -> Hit {
    if paint::contains(l.btn_close, x, y) {
        return Hit::Close;
    }
    if y >= 0 && y < l.title_h {
        if paint::contains(l.btn_min, x, y) {
            return Hit::Min;
        }
        if page_settings {
            if paint::contains(l.btn_back, x, y) {
                return Hit::Settings;
            }
            return if x >= 0 && x < l.w {
                Hit::Drag
            } else {
                Hit::None
            };
        }
        if paint::contains(l.btn_settings, x, y) {
            return Hit::Settings;
        }
        if x >= 0 && x < l.w {
            return Hit::Drag;
        }
    }
    if page_settings {
        return l.switch_at(x, y).map_or(Hit::None, Hit::Toggle);
    }
    if paint::contains_round(l.action, l.dpi, 8.0, x, y) {
        return Hit::Action;
    }
    if active {
        return Hit::None;
    }
    if paint::contains_round(l.field_user, l.dpi, 8.0, x, y) {
        return Hit::UserField;
    }
    if paint::contains_round(l.field_pass, l.dpi, 8.0, x, y) {
        return if paint::contains_round(l.eye, l.dpi, 6.0, x, y) {
            Hit::Eye
        } else {
            Hit::PassField
        };
    }
    if paint::contains_round(l.field_adapter, l.dpi, 8.0, x, y) {
        return Hit::Adapter;
    }
    if paint::contains(l.remember_hit, x, y) {
        return Hit::Remember;
    }
    if paint::contains(l.auto_hit, x, y) {
        return Hit::Auto;
    }
    Hit::None
}

fn hit_focus(hit: Hit) -> Focus {
    match hit {
        Hit::Settings => Focus::Settings,
        Hit::Min => Focus::Min,
        Hit::Close => Focus::Close,
        Hit::UserField => Focus::User,
        Hit::PassField => Focus::Pass,
        Hit::Eye => Focus::Eye,
        Hit::Adapter | Hit::OptionRow(_) => Focus::Adapter,
        Hit::Remember => Focus::Remember,
        Hit::Auto => Focus::Auto,
        Hit::Action => Focus::Action,
        Hit::Toggle(i) => Focus::Toggle(i),
        Hit::None | Hit::Drag => Focus::None,
    }
}

fn focus_order(ui: &Ui) -> Vec<Focus> {
    if ui.page_settings {
        vec![
            Focus::Settings,
            Focus::Toggle(0),
            Focus::Toggle(1),
            Focus::Toggle(2),
            Focus::Toggle(3),
            Focus::Min,
            Focus::Close,
        ]
    } else if ui.vm.active {
        vec![Focus::Action, Focus::Settings, Focus::Min, Focus::Close]
    } else {
        vec![
            Focus::User,
            Focus::Pass,
            Focus::Eye,
            Focus::Adapter,
            Focus::Remember,
            Focus::Auto,
            Focus::Action,
            Focus::Settings,
            Focus::Min,
            Focus::Close,
        ]
    }
}

unsafe fn set_focus(hwnd: HWND, focus: Focus, keyboard: bool) {
    let info = with_ui(hwnd, |ui| {
        let page = ui.page_settings;
        let live = ui.vm.active;
        let valid = match focus {
            Focus::None => true,
            Focus::User
            | Focus::Pass
            | Focus::Eye
            | Focus::Adapter
            | Focus::Remember
            | Focus::Auto => !page && !live,
            Focus::Action => !page,
            Focus::Toggle(i) => page && i < 4,
            Focus::Settings | Focus::Min | Focus::Close => true,
        };
        let focus = if valid { focus } else { Focus::None };
        ui.focus = focus;
        ui.keyboard = keyboard;
        ui.scene_dirty = true;
        let target = if matches!(focus, Focus::User | Focus::Pass) && !page && !live {
            if focus == Focus::User {
                ui.hwnd_user
            } else {
                ui.hwnd_pass
            }
        } else {
            hwnd
        };
        (target, ui.hwnd_user, ui.hwnd_pass)
    });
    if let Some((target, user, pass)) = info {
        let _ = SetFocus(Some(target));
        let _ = InvalidateRect(Some(hwnd), None, false);
        if !user.0.is_null() {
            let _ = InvalidateRect(Some(user), None, false);
        }
        if !pass.0.is_null() {
            let _ = InvalidateRect(Some(pass), None, false);
        }
    }
}

unsafe fn move_focus(hwnd: HWND, forward: bool) {
    let info = with_ui(hwnd, |ui| {
        let order = focus_order(ui);
        let current = ui.focus;
        let idx = order.iter().position(|f| *f == current);
        let next = match idx {
            Some(i) => {
                if forward {
                    (i + 1) % order.len()
                } else {
                    (i + order.len() - 1) % order.len()
                }
            }
            None => {
                if forward {
                    0
                } else {
                    order.len().saturating_sub(1)
                }
            }
        };
        order.get(next).copied()
    })
    .flatten();
    if let Some(focus) = info {
        set_focus(hwnd, focus, true);
    }
}

fn cursor_for(layout: &Layout, hit: Hit, x: i32, y: i32) -> PCWSTR {
    match hit {
        Hit::UserField if paint::contains(layout.edit_user, x, y) => IDC_IBEAM,
        Hit::PassField if paint::contains(layout.edit_pass, x, y) => IDC_IBEAM,
        Hit::UserField | Hit::PassField | Hit::None | Hit::Drag => IDC_ARROW,
        _ => IDC_HAND,
    }
}

// A queued leave from one HWND may arrive after entry into another. Resolve
// the current point in main-client pixels, even when the EDIT sent the event.
unsafe fn refresh_pointer(hwnd: HWND) -> bool {
    let capture = GetCapture();
    if !capture.is_invalid() && capture != hwnd {
        // Native EDIT owns the cursor while dragging a text selection.
        return false;
    }
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt).is_err() {
        return false;
    }
    let source = WindowFromPoint(pt);
    if !ScreenToClient(hwnd, &mut pt).as_bool() {
        return false;
    }
    let Some((cursor, changed, track)) = with_ui(hwnd, |ui| {
        let inside = source == hwnd || source == ui.hwnd_user || source == ui.hwnd_pass;
        let hit = if inside {
            pointer_hit(ui, pt.x, pt.y)
        } else {
            Hit::None
        };
        let mut changed = ui.hover != hit;
        ui.hover = hit;
        if let Some(menu) = &mut ui.dropdown {
            menu.dirty |= changed;
            changed = menu.dirty;
        } else {
            ui.scene_dirty |= changed;
        }
        let track = inside && capture.is_invalid() && ui.tracking_mouse != source;
        if !inside {
            ui.tracking_mouse = HWND::default();
        }
        let cursor = (inside || capture == hwnd).then(|| cursor_for(&ui.layout, hit, pt.x, pt.y));
        (cursor, changed, track)
    }) else {
        return false;
    };
    if track {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: source,
            dwHoverTime: 0,
        };
        if TrackMouseEvent(&mut tme).is_ok() {
            with_ui(hwnd, |ui| ui.tracking_mouse = source);
        }
    }
    if changed {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    if let Some(cursor) = cursor.and_then(|id| LoadCursorW(None, id).ok()) {
        let _ = SetCursor(Some(cursor));
        return true;
    }
    false
}

unsafe fn handle_lbutton_down(hwnd: HWND, lp: LPARAM) {
    let (x, y) = lparam_xy(lp);
    if menu_open(hwnd) {
        let outside = with_ui(hwnd, |ui| {
            let hit = pointer_hit(ui, x, y);
            ui.pressed = Some(hit);
            let Some(menu) = ui.dropdown.as_mut() else { return true; };
            menu.dirty = true;
            !paint::contains(menu.panel(ui.dpi), x, y)
        });
        if outside == Some(true) {
            close_dropdown(hwnd);
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
        return;
    }
    let info = with_ui(hwnd, |ui| {
        let hit = hit_test(&ui.layout, ui.page_settings, ui.vm.active, x, y);
        let actual_pass = GetFocus() == ui.hwnd_pass;
        (hit, actual_pass)
    });
    let Some((hit, actual_pass)) = info else {
        return;
    };
    match hit {
        Hit::Drag => {
            let _ = ReleaseCapture();
            let _ = SendMessageW(
                hwnd,
                WM_NCLBUTTONDOWN,
                Some(WPARAM(HTCAPTION_LOCAL)),
                Some(LPARAM(0)),
            );
            return;
        }
        Hit::None => {
            with_ui(hwnd, |ui| ui.pressed = None);
            set_focus(hwnd, Focus::None, false);
            return;
        }
        Hit::UserField | Hit::PassField => {
            let target = if hit == Hit::UserField {
                Focus::User
            } else {
                Focus::Pass
            };
            set_focus(hwnd, target, false);
            return;
        }
        _ => {}
    }
    with_ui(hwnd, |ui| {
        ui.pressed = Some(hit);
        ui.hover = hit;
        ui.scene_dirty = true;
        if hit == Hit::Eye && actual_pass {
            ui.focus = Focus::Pass;
        }
    });
    let _ = SetCapture(hwnd);
    if !(hit == Hit::Eye && actual_pass) {
        set_focus(hwnd, hit_focus(hit), false);
    }
    let _ = InvalidateRect(Some(hwnd), None, false);
}

unsafe fn handle_lbutton_up(hwnd: HWND, lp: LPARAM) {
    let (x, y) = lparam_xy(lp);
    if menu_open(hwnd) {
        let choice = with_ui(hwnd, |ui| {
            let hit = pointer_hit(ui, x, y);
            if let Some(menu) = &mut ui.dropdown { menu.dirty = true; }
            (ui.pressed.take() == Some(hit)).then_some(hit)
        });
        if let Some(Some(Hit::OptionRow(slot))) = choice {
            choose_adapter(hwnd, slot);
        }
        let _ = InvalidateRect(Some(hwnd), None, false);
        return;
    }
    let info = with_ui(hwnd, |ui| {
        let hit = hit_test(&ui.layout, ui.page_settings, ui.vm.active, x, y);
        let pressed = ui.pressed.take();
        let page = ui.page_settings;
        (hit, pressed, page)
    });
    if GetCapture() == hwnd {
        let _ = ReleaseCapture();
    }
    let Some((hit, pressed, page)) = info else {
        return;
    };
    if pressed.is_some() {
        with_ui(hwnd, |ui| ui.scene_dirty = true);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    if pressed != Some(hit) || matches!(hit, Hit::None | Hit::Drag) {
        return;
    }
    let cmd = match hit {
        Hit::Settings => Cmd::OpenSettings(!page),
        Hit::Min => Cmd::Minimize,
        Hit::Close => Cmd::Close,
        Hit::Eye => Cmd::ToggleEye,
        Hit::Adapter => Cmd::OpenAdapterMenu,
        Hit::Remember => Cmd::ToggleSetting(1),
        Hit::Auto => Cmd::ToggleSetting(0),
        Hit::Action => Cmd::Action,
        Hit::Toggle(i) => Cmd::ToggleSetting(i),
        Hit::None | Hit::Drag | Hit::UserField | Hit::PassField | Hit::OptionRow(_) => return,
    };
    execute(hwnd, cmd);
}

unsafe fn handle_keydown(hwnd: HWND, wp: WPARAM) {
    let key = wp.0 as u32;
    if menu_open(hwnd) {
        match key {
            0x1b => close_dropdown(hwnd),
            0x09 => close_dropdown(hwnd),
            0x0d | 0x20 => {
                if let Some(Some(slot)) = with_ui(hwnd, |ui| ui.dropdown.as_ref().map(|m| m.current)) {
                    choose_adapter(hwnd, slot);
                }
            }
            _ => {
                with_ui(hwnd, |ui| {
                    if let Some(menu) = &mut ui.dropdown {
                        menu.navigate(key);
                        ui.pressed = None;
                    }
                });
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
        }
        if key != 0x09 { return; }
    }
    match key {
        0x09 => {
            // Tab / Shift+Tab
            let shift = GetKeyState(0x10) < 0;
            execute(hwnd, Cmd::MoveFocus { forward: !shift });
        }
        0x1b => {
            // Escape returns from preferences; elsewhere it requests window close.
            let page = with_ui(hwnd, |ui| ui.page_settings).unwrap_or(false);
            if page {
                execute(hwnd, Cmd::OpenSettings(false));
            } else {
                execute(hwnd, Cmd::Close);
            }
        }
        0x0d | 0x20 => {
            // Enter / Space on custom controls.
            let info = with_ui(hwnd, |ui| (ui.focus, ui.page_settings));
            if let Some((focus, page)) = info {
                let cmd = match focus {
                    Focus::Action => Some(Cmd::Action),
                    Focus::Eye => Some(Cmd::ToggleEye),
                    Focus::Adapter => Some(Cmd::OpenAdapterMenu),
                    Focus::Remember => Some(Cmd::ToggleSetting(1)),
                    Focus::Auto => Some(Cmd::ToggleSetting(0)),
                    Focus::Toggle(i) => Some(Cmd::ToggleSetting(i)),
                    Focus::Settings => Some(Cmd::OpenSettings(!page)),
                    Focus::Min => Some(Cmd::Minimize),
                    Focus::Close => Some(Cmd::Close),
                    Focus::None | Focus::User | Focus::Pass => None,
                };
                if let Some(cmd) = cmd {
                    execute(hwnd, cmd);
                }
            }
        }
        0x25 | 0x26 | 0x27 | 0x28 => {
            // Arrows: Left/Right adjust switches, otherwise move focus.
            let info = with_ui(hwnd, |ui| (ui.focus, ui.page_settings));
            if let Some((focus, page)) = info {
                match (focus, key) {
                    (Focus::Toggle(i), 0x25) if page => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: i,
                            value: false,
                        },
                    ),
                    (Focus::Toggle(i), 0x27) if page => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: i,
                            value: true,
                        },
                    ),
                    (Focus::Remember, 0x25) => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: 1,
                            value: false,
                        },
                    ),
                    (Focus::Remember, 0x27) => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: 1,
                            value: true,
                        },
                    ),
                    (Focus::Auto, 0x25) => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: 0,
                            value: false,
                        },
                    ),
                    (Focus::Auto, 0x27) => execute(
                        hwnd,
                        Cmd::SetSetting {
                            index: 0,
                            value: true,
                        },
                    ),
                    (_, 0x25 | 0x26) => execute(hwnd, Cmd::MoveFocus { forward: false }),
                    (_, 0x27 | 0x28) => execute(hwnd, Cmd::MoveFocus { forward: true }),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

unsafe fn execute(hwnd: HWND, cmd: Cmd) {
    match cmd {
        Cmd::MoveFocus { forward } => move_focus(hwnd, forward),
        Cmd::ToggleSetting(index) => apply_setting(hwnd, index, None),
        Cmd::SetSetting { index, value } => apply_setting(hwnd, index, Some(value)),
        Cmd::ToggleEye => toggle_eye(hwnd),
        Cmd::Action => action_command(hwnd),
        Cmd::OpenAdapterMenu => open_adapter_menu(hwnd),
        Cmd::OpenSettings(open) => open_settings(hwnd, open),
        Cmd::Minimize => {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        Cmd::Close => handle_close(hwnd),
    }
}

unsafe fn apply_setting(hwnd: HWND, index: usize, value: Option<bool>) {
    if index >= 4 {
        return;
    }
    let Some(ctrl) = with_ui(hwnd, |ui| ui.controller) else {
        return;
    };
    let current = controller::snapshot(ctrl)
        .map(|vm| vm.toggles[index])
        .unwrap_or(false);
    let value = value.unwrap_or(!current);
    let draft = (index == 1 && value).then(|| read_draft(hwnd)).flatten();
    if let Err(e) = controller::toggle_setting(ctrl, index, value, draft.as_ref()) {
        let msg = wide(&format!("无法保存设置：{e}"));
        let _ = MessageBoxW(
            Some(hwnd),
            PCWSTR(msg.as_ptr()),
            w!("设置"),
            MB_OK | MB_ICONWARNING,
        );
    }
    sync_ui(hwnd);
}

pub(super) unsafe fn mask_password(hwnd: HWND) {
    set_password_revealed(hwnd, false);
}

unsafe fn set_password_revealed(hwnd: HWND, reveal: bool) {
    let Some(pass) = with_ui(hwnd, |ui| ui.hwnd_pass) else { return };
    let mask = if reveal { 0 } else { PASSWORD_MASK };
    if SendMessageW(pass, EM_GETPASSWORDCHAR, None, None).0 as usize != mask {
        let _ = SendMessageW(pass, EM_SETPASSWORDCHAR, Some(WPARAM(mask)), None);
        let _ = InvalidateRect(Some(pass), None, false);
    }
    let changed = with_ui(hwnd, |ui| {
        let changed = ui.pass_revealed != reveal;
        ui.pass_revealed = reveal;
        ui.scene_dirty |= changed;
        changed
    });
    if changed == Some(true) {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

unsafe fn toggle_eye(hwnd: HWND) {
    if let Some(Some(reveal)) = with_ui(hwnd, |ui| {
        (!ui.page_settings && !ui.vm.active).then_some(!ui.pass_revealed)
    }) {
        set_password_revealed(hwnd, reveal);
    }
}

unsafe fn connect_command(hwnd: HWND) {
    let Some(ctrl) = with_ui(hwnd, |ui| (!ui.page_settings).then_some(ui.controller)).flatten() else { return };
    if controller::snapshot(ctrl).is_none_or(|vm| vm.active) { return; }
    mask_password(hwnd);
    let draft = read_draft(hwnd);
    if let Some(detail) = controller::submit_connect(ctrl, draft) {
        if !with_ui(hwnd, |ui| ui.preview).unwrap_or(true) {
            let msg = wide(&detail);
            let title = wide(WINDOW_TITLE);
            let _ = MessageBoxW(
                Some(hwnd),
                PCWSTR(msg.as_ptr()),
                PCWSTR(title.as_ptr()),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    sync_ui(hwnd);
}

unsafe fn action_command(hwnd: HWND) {
    let Some(ctrl) = with_ui(hwnd, |ui| (!ui.page_settings).then_some(ui.controller)).flatten()
    else {
        return;
    };
    if controller::snapshot(ctrl).is_some_and(|vm| vm.stopping) {
        return;
    }
    if controller::snapshot(ctrl).is_some_and(|vm| vm.active) {
        mask_password(hwnd);
        controller::disconnect_from_ui(ctrl);
        sync_ui(hwnd);
    } else {
        connect_command(hwnd);
    }
}

unsafe fn open_settings(hwnd: HWND, open: bool) {
    close_dropdown(hwnd);
    let info = with_ui(hwnd, |ui| {
        if ui.page_settings == open {
            return None;
        }
        ui.page_settings = open;
        ui.hover = Hit::None;
        ui.pressed = None;
        ui.focus = Focus::Settings;
        ui.scene_dirty = true;
        if open {
            let sw = [
                bool01(ui.vm.toggles[0]),
                bool01(ui.vm.toggles[1]),
                bool01(ui.vm.toggles[2]),
                bool01(ui.vm.toggles[3]),
            ];
            ui.switch_val = sw;
            ui.switch_from = sw;
            ui.switch_to = sw;
            ui.switch_start = [Instant::now(); 4];
        }
        let show_edits = !open && !ui.vm.active;
        Some((ui.hwnd_user, ui.hwnd_pass, show_edits, ui.keyboard))
    });
    let Some(Some((user, pass, show_edits, keyboard))) = info else {
        return;
    };
    mask_password(hwnd);
    let show = if show_edits { SW_SHOWNA } else { SW_HIDE };
    if !user.0.is_null() && !pass.0.is_null() {
        let _ = ShowWindow(user, show);
        let _ = ShowWindow(pass, show);
        if show_edits {
            let _ = InvalidateRect(Some(user), None, false);
            let _ = InvalidateRect(Some(pass), None, false);
        }
    }
    with_ui(hwnd, |ui| {
        ui.focus = Focus::Settings;
        ui.keyboard = keyboard;
    });
    let _ = SetFocus(Some(hwnd));
    let _ = InvalidateRect(Some(hwnd), None, false);
    refresh_pointer(hwnd);
    eval_anim_timer(hwnd);
}

unsafe fn clear_fields(hwnd: HWND) {
    let Some((user, pass)) = with_ui(hwnd, |ui| (ui.hwnd_user, ui.hwnd_pass)) else {
        return;
    };
    let _ = SetWindowTextW(user, w!(""));
    let _ = SetWindowTextW(pass, w!(""));
    mask_password(hwnd);
    with_ui(hwnd, |ui| {
        ui.focus = Focus::None;
        ui.keyboard = false;
        ui.hover = Hit::None;
        ui.scene_dirty = true;
    });
    let _ = SetFocus(Some(hwnd));
    let _ = InvalidateRect(Some(user), None, true);
    let _ = InvalidateRect(Some(pass), None, true);
    let _ = InvalidateRect(Some(hwnd), None, false);
}

fn pointer_hit(ui: &Ui, x: i32, y: i32) -> Hit {
    if let Some(menu) = &ui.dropdown {
        if paint::contains_round(ui.layout.field_adapter, ui.dpi, 8.0, x, y) {
            return Hit::Adapter;
        }
        return menu.at(ui.dpi, x, y).map_or(Hit::None, Hit::OptionRow);
    }
    hit_test(&ui.layout, ui.page_settings, ui.vm.active, x, y)
}

unsafe fn menu_open(hwnd: HWND) -> bool {
    with_ui(hwnd, |ui| ui.dropdown.is_some()).unwrap_or(false)
}

unsafe fn close_dropdown(hwnd: HWND) {
    if with_ui(hwnd, |ui| {
        if ui.dropdown.take().is_none() { return false; }
        ui.pressed = None;
        ui.scene_dirty = true;
        true
    }) != Some(true) { return; }
    let _ = KillTimer(Some(hwnd), TIMER_MENU_CLOSE);
    if GetCapture() == hwnd { let _ = ReleaseCapture(); }
    refresh_pointer(hwnd);
    let _ = InvalidateRect(Some(hwnd), None, false);
}

unsafe fn choose_adapter(hwnd: HWND, slot: usize) {
    close_dropdown(hwnd);
    if let Some(ctrl) = with_ui(hwnd, |ui| ui.controller) {
        controller::set_adapter(ctrl, slot as i32);
        sync_ui(hwnd);
    }
}

unsafe fn open_adapter_menu(hwnd: HWND) {
    let Some(Some((ctrl, keyboard, preview, scan))) = with_ui(hwnd, |ui| {
        (!ui.page_settings && !ui.vm.active && ui.dropdown.is_none())
            .then_some((ui.controller, ui.keyboard, ui.preview, ui.scan.is_none()))
    }) else { return };
    let Some((list, selected)) = controller::adapters_for_menu(ctrl, None) else { return };
    let simulate = preview && list.len() == 2 && std::env::args().any(|s| s == "--preview-slow-adapters");
    let simulated_list = simulate.then(|| list.clone());
    set_focus(hwnd, Focus::Adapter, keyboard);
    with_ui(hwnd, |ui| {
        ui.dropdown = Some(Dropdown::new(list, selected, keyboard));
        ui.pressed = None;
        ui.scene_dirty = true;
    });
    let _ = SetCapture(hwnd);
    refresh_pointer(hwnd);
    let _ = InvalidateRect(Some(hwnd), None, false);
    // Never block the first paint on GetAdaptersAddresses. A quick reopen
    // shares the same scan. The worker owns no HWND or UI state.
    if scan && (!preview || simulate) {
        let scan_job = std::thread::Builder::new().spawn(move || {
            if let Some(mut list) = simulated_list {
                std::thread::sleep(std::time::Duration::from_millis(350));
                for i in 3..=6 {
                    list.push(crate::model::Adapter {
                        id: format!("preview-{i}"), mac: String::new(), is_up: false,
                        name: format!("以太网 {i} · USB Gigabit Network Adapter"),
                        has_ipv4_gateway: false,
                    });
                }
                list
            } else {
                crate::adapters::enumerate()
            }
        });
        if let Ok(job) = scan_job {
            if SetTimer(Some(hwnd), TIMER_ADAPTERS, 32, None) != 0 {
                with_ui(hwnd, |ui| ui.scan = Some(job));
            }
        }
    }
}

unsafe fn finish_scan(hwnd: HWND) {
    let Some(Some((ctrl, job))) = with_ui(hwnd, |ui| {
        // Never change a slot's meaning between mouse-down and mouse-up.
        if ui.pressed.is_some() || !ui.scan.as_ref()?.is_finished() { return None; }
        Some((ui.controller, ui.scan.take()?))
    }) else { return };
    let _ = KillTimer(Some(hwnd), TIMER_ADAPTERS);
    let Ok(fresh) = job.join() else { return };
    let Some((list, selected)) = controller::adapters_for_menu(ctrl, Some(fresh)) else { return };
    with_ui(hwnd, |ui| {
        if let Some(menu) = &mut ui.dropdown {
            menu.refresh(list, selected);
        }
    });
    sync_ui(hwnd);
}

unsafe fn handle_preview_ui(hwnd: HWND, cmd: usize, arg: usize) {
    let preview = with_ui(hwnd, |ui| ui.preview).unwrap_or(false);
    if !preview {
        return;
    }
    match cmd {
        PREVIEW_CMD_OPEN_SETTINGS => execute(hwnd, Cmd::OpenSettings(true)),
        PREVIEW_CMD_CLOSE_SETTINGS => execute(hwnd, Cmd::OpenSettings(false)),
        PREVIEW_CMD_MENU_AUTOCLOSE => {
            execute(hwnd, Cmd::OpenAdapterMenu);
            let _ = SetTimer(Some(hwnd), TIMER_MENU_CLOSE, 40, None);
        }
        PREVIEW_CMD_THEME_DARK | PREVIEW_CMD_THEME_LIGHT | PREVIEW_CMD_THEME_SYSTEM => {
            with_ui(hwnd, |ui| {
                ui.theme_override = match cmd {
                    PREVIEW_CMD_THEME_DARK => Some(true),
                    PREVIEW_CMD_THEME_LIGHT => Some(false),
                    _ => None,
                };
            });
            handle_setting_change(hwnd);
        }
        PREVIEW_CMD_CLEAR_FIELDS => clear_fields(hwnd),
        PREVIEW_CMD_FOCUS_USER => set_focus(hwnd, Focus::User, true),
        PREVIEW_CMD_FOCUS_PASS => set_focus(hwnd, Focus::Pass, true),
        PREVIEW_CMD_TOGGLE_EYE => toggle_eye(hwnd),
        PREVIEW_CMD_SET_DPI => {
            let dpi = arg as u32;
            if (96..=288).contains(&dpi) {
                with_ui(hwnd, |ui| ui.preview_dpi = Some(dpi));
                relayout_window(hwnd, dpi, None, winutil::work_area());
            }
        }
        PREVIEW_CMD_SET_ADAPTER => {
            if let Some(ctrl) = with_ui(hwnd, |ui| ui.controller) {
                controller::set_adapter(ctrl, arg as i32);
                sync_ui(hwnd);
            }
        }
        PREVIEW_CMD_ACTION => action_command(hwnd),
        PREVIEW_CMD_DISCONNECT => {
            if let Some(ctrl) = with_ui(hwnd, |ui| ui.controller) {
                controller::disconnect_from_ui(ctrl);
                sync_ui(hwnd);
            }
        }
        c if c >= PREVIEW_CMD_TOGGLE_SETTING && c < PREVIEW_CMD_TOGGLE_SETTING + 4 => {
            apply_setting(hwnd, c - PREVIEW_CMD_TOGGLE_SETTING, Some(arg != 0));
        }
        PREVIEW_CMD_QUERY => {
            let info = with_ui(hwnd, |ui| {
                (ui.hwnd_user, ui.hwnd_pass, format!(
                    "link={:?};page={};focus={:?};toggles={}{}{}{};adapter={};eye={};keyboard={};dpi={};dark={};timer={};angle={};ready={};menu={};frames={};cards={};",
                    ui.vm.link_state, ui.page_settings as u8, ui.focus,
                    ui.vm.toggles[0] as u8, ui.vm.toggles[1] as u8,
                    ui.vm.toggles[2] as u8, ui.vm.toggles[3] as u8,
                    ui.vm.adapter_sel, ui.pass_revealed as u8, ui.keyboard as u8,
                    ui.dpi, ui.dark as u8, (ui.timer_ms != 0) as u8, ui.spinner_angle as u32,
                    ui.vm.connect_enabled as u8, ui.dropdown.is_some() as u8, ui.switch_frames,
                    ui.dropdown.as_ref().map_or(0, |m| m.list.len()),
                ))
            });
            if let Some((user, pass, state)) = info {
                let mask = SendMessageW(pass, EM_GETPASSWORDCHAR, None, None).0;
                let ulen = GetWindowTextLengthW(user);
                let plen = GetWindowTextLengthW(pass);
                set_window_text(hwnd, &format!("{state}mask={mask};ulen={ulen};plen={plen}"));
            }
        }
        _ => {}
    }
}

unsafe fn handle_close(hwnd: HWND) {
    close_dropdown(hwnd);
    sync_ui(hwnd);
    let Some((ctrl, minimize)) = with_ui(hwnd, |ui| {
        if ui.closing { return None; }
        ui.closing = true;
        Some((ui.controller, ui.vm.minimize_to_tray))
    }).flatten() else { return };
    mask_password(hwnd);
    if !minimize {
        if PostMessageW(Some(ctrl), super::WM_APP_EXIT, WPARAM(0), LPARAM(0)).is_ok() { return; }
    } else if controller::request_close_to_tray(ctrl, hwnd, read_draft(hwnd)) {
        if DestroyWindow(hwnd).is_ok() { return; }
    }
    with_ui(hwnd, |ui| ui.closing = false);
}

#[cfg(test)]
mod pointer_tests {
    use super::*;

    const DPIS: [u32; 10] = [93, 96, 120, 144, 168, 192, 216, 240, 264, 288];

    #[test]
    fn switch_ends_exactly_and_can_reverse_without_jumping() {
        let mid = switch_position(0.0, 1.0, TOGGLE_MS / 2.0);
        assert_eq!(mid, 0.5);
        assert_eq!(switch_position(mid, 0.0, 0.0), mid);
        assert_eq!(switch_position(mid, 0.0, TOGGLE_MS), 0.0);
        assert_eq!(switch_position(1.0, 1.0, 0.0), 1.0);
        assert_eq!(switch_position(0.0, 1.0, TOGGLE_MS), 1.0);
    }

    #[test]
    fn text_cursor_stops_at_each_native_edit_edge() {
        for dpi in DPIS {
            let l = Layout::new(dpi, dip(dpi, 21.0));
            for (r, field) in [(l.edit_user, Hit::UserField), (l.edit_pass, Hit::PassField)] {
                let mid = (r.top + r.bottom) / 2;
                for (x, y, text) in [
                    (dip(dpi, 40.0), mid, false),
                    (dip(dpi, 76.0), mid, false),
                    (r.left - 1, mid, false),
                    (r.left, mid, true),
                    (r.right - 1, mid, true),
                    (r.right, mid, false),
                    (r.left, r.top - 1, false),
                    (r.left, r.top, true),
                    (r.left, r.bottom - 1, true),
                    (r.left, r.bottom, false),
                ] {
                    let hit = hit_test(&l, false, false, x, y);
                    assert_eq!(hit, field);
                    let expected = if text { IDC_IBEAM } else { IDC_ARROW };
                    assert!(cursor_for(&l, hit, x, y) == expected, "{dpi} at {x},{y}");
                    assert_eq!(hit_test(&l, false, true, x, y), Hit::None);
                }
            }
            let y = (l.eye.top + l.eye.bottom) / 2;
            assert_eq!(hit_test(&l, false, false, l.eye.left - 1, y), Hit::PassField);
            let hit = hit_test(&l, false, false, l.eye.left, y);
            assert_eq!(hit, Hit::Eye);
            assert!(cursor_for(&l, hit, l.eye.left, y) == IDC_HAND);
            assert_eq!(hit_test(&l, false, false, l.eye.right, y), Hit::PassField);
        }
    }

    #[test]
    fn settings_switches_use_painted_endcaps_and_exclude_row_space() {
        for dpi in DPIS {
            let l = Layout::new(dpi, dip(dpi, 18.0));
            for (i, r) in l.switch_tracks.iter().enumerate() {
                let x = (r.left + r.right) / 2;
                let y = (r.top + r.bottom) / 2;
                for (px, py) in [
                    (r.left, y), (r.right - 1, y), (x, r.top), (x, r.bottom - 1), (x, y),
                ] {
                    let hit = hit_test(&l, true, false, px, py);
                    assert_eq!(hit, Hit::Toggle(i));
                    assert!(cursor_for(&l, hit, px, py) == IDC_HAND);
                }
                for (px, py) in [
                    (r.left - 1, y), (r.right, y), (x, r.top - 1), (x, r.bottom),
                    (r.left, r.top), (r.right - 1, r.bottom - 1),
                    (dip(dpi, 90.0), y), (x, l.switch_rows[i].bottom - 1),
                ] {
                    let hit = hit_test(&l, true, true, px, py);
                    assert_eq!(hit, Hit::None);
                    assert!(cursor_for(&l, hit, px, py) == IDC_ARROW);
                }
            }
        }
    }
}
