//! Setup-only window. All privileged work runs outside the UI thread.
use drcom4scut_gui::{
    install::{
        driver::{self, DriverStatus},
        driver_flow,
        flow::{self, InstallOptions, InstallResult},
        knownfolder, origin,
        ui::{self, button},
        GUI_EXE_NAME,
    },
    ui::compact::setup::{self, Button, Page, Renderer},
    ui::winutil::{self, *},
};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Controls::DRAWITEMSTRUCT,
            Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus},
            WindowsAndMessaging::*,
        },
    },
};

const PRIMARY: isize = 3001;
const SECONDARY: isize = 3002;
const CLOSE: isize = 3003;
const MINIMIZE: isize = 3004;

pub(crate) const DRIVER_READY: &str = "已检测到兼容的 x64 驱动。\n安装将退出当前客户端，校园网会暂时断开。";
pub(crate) const DRIVER_REQUIRED: &str = "将下载 Npcap，请在官方窗口确认许可。\n安装将退出当前客户端，校园网会暂时断开。";

pub(crate) struct State {
    is_dark: bool,
    dpi: u32,
    renderer: Renderer,
    pub(crate) path: HWND,
    browse: HWND,
    pub(crate) desktop: HWND,
    pub(crate) open_client: HWND,
    pub(crate) primary: HWND,
    pub(crate) secondary: HWND,
    minimize: HWND,
    close: HWND,
    pub(crate) page: Page,
    options: InstallOptions,
    detection: Receiver<DriverStatus>,
    pub(crate) driver_text: String,
    work: Option<(PathBuf, Receiver<Result<(), String>>)>,
    launch_allowed: bool,
    pub(crate) percent: u32,
    pub(crate) message: String,
}

impl State {
    pub(crate) fn read_install_options(&mut self) {
        self.options.install_dir = PathBuf::from(ui::edit_text(self.path).trim());
        self.options.desktop_shortcut = ui::is_checked(self.desktop);
        // The worker reports eligibility only. The completion page owns the final choice.
        self.options.launch_after = true;
    }

    pub(crate) fn should_launch(&self) -> bool {
        self.page == Page::Ready && self.launch_allowed && ui::is_checked(self.open_client)
    }

    pub(crate) fn children(&self) -> [HWND; 8] {
        [
            self.path,
            self.browse,
            self.desktop,
            self.open_client,
            self.primary,
            self.secondary,
            self.minimize,
            self.close,
        ]
    }

    unsafe fn layout_controls(&self) {
        let c = self.renderer.controls();
        for (child, r) in self.children().into_iter().zip([
            c.path,
            c.browse,
            c.desktop,
            c.open_client,
            c.action,
            c.action,
            c.minimize,
            c.close,
        ]) {
            ui::apply_font(
                child,
                if child == self.path {
                    self.renderer.edit_font()
                } else {
                    self.renderer.body_font()
                },
            );
            let _ = SetWindowPos(
                child,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        for child in [self.desktop, self.open_client] {
            ui::theme_checkbox(child, self.is_dark, self.dpi);
        }
    }
}

fn label(hwnd: HWND, text: &str) {
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide(text).as_ptr()));
    }
}
/// Shared by the real installer and offscreen tests. No driver, registry or worker access.
pub(crate) unsafe fn create_state(
    hwnd: HWND,
    options: InstallOptions,
    detection: Receiver<DriverStatus>,
    dpi: u32,
    is_dark: bool,
) -> State {
    let path = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("EDIT"),
        PCWSTR(wide(&options.install_dir.to_string_lossy()).as_ptr()),
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        0,
        0,
        0,
        0,
        Some(hwnd),
        Some(HMENU(ui::ID_PATH as *mut _)),
        None,
        None,
    )
    .unwrap_or_default();
    let browse = button(hwnd, ui::ID_BROWSE, "浏览");
    let desktop = ui::create_child_check(
        hwnd,
        ui::ID_DESKTOP,
        0,
        0,
        0,
        0,
        "创建桌面快捷方式",
        options.desktop_shortcut,
    );
    let open_client =
        ui::create_child_check(hwnd, ui::ID_LAUNCH, 0, 0, 0, 0, "安装后打开客户端", true);
    let _ = ShowWindow(open_client, SW_HIDE);
    let state = State {
        is_dark,
        dpi,
        renderer: Renderer::new(dpi, is_dark),
        path,
        browse,
        desktop,
        open_client,
        primary: button(hwnd, PRIMARY, "开始安装"),
        secondary: button(hwnd, SECONDARY, "取消安装"),
        minimize: button(hwnd, MINIMIZE, "最小化"),
        close: button(hwnd, CLOSE, "关闭"),
        page: Page::Configure,
        options,
        detection,
        driver_text: "正在检测兼容的 x64 驱动…\n安装将退出当前客户端，校园网会暂时断开。".into(),
        work: None,
        launch_allowed: false,
        percent: 0,
        message: String::new(),
    };
    let _ = ShowWindow(state.secondary, SW_HIDE);
    state.layout_controls();
    state
}

unsafe fn init(hwnd: HWND) -> State {
    let mut options = InstallOptions::default();
    let default_dir = knownfolder::default_install_dir().unwrap_or_else(|_| options.install_dir.clone());
    let registered = drcom4scut_gui::install::registry::registered_install_dir()
        .ok()
        .flatten();
    options.install_dir = flow::resolve_initial_install_dir(registered.as_deref(), &default_dir);
    let legacy_default = knownfolder::legacy_default_install_dir().ok();
    for candidate in [
        registered.as_deref(),
        legacy_default.as_deref(),
        Some(options.install_dir.as_path()),
    ]
    .into_iter()
    .flatten()
    {
        if let Ok(state) =
            drcom4scut_gui::install::identity::load_state(&candidate.join("install-state.json"))
        {
            if drcom4scut_gui::install::identity::state_matches_dir(&state, candidate) {
                options.desktop_shortcut = state.desktop_shortcut;
                options.start_menu_shortcut = state.start_menu_shortcut;
                break;
            }
        }
    }
    let (tx, detection) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(driver::detect_with(&driver::RealDriverHost));
    });
    let is_dark = winutil::is_system_dark_mode();
    let mut bounds = RECT::default();
    let _ = GetWindowRect(hwnd, &mut bounds);
    let (dpi, _) = setup::placement(window_dpi(hwnd), Some(bounds), rect_work_area(bounds));
    SetTimer(Some(hwnd), 1, 150, None);
    ui::round_corners(hwnd);
    winutil::set_window_dark_mode(hwnd, is_dark);
    create_state(hwnd, options, detection, dpi, is_dark)
}

pub(crate) unsafe fn paint_to_dc(dc: HDC, bounds: RECT, s: &mut State) {
    let error = s.page == Page::Configure && !s.message.is_empty();
    let note = if s.page == Page::Configure && !error {
        &s.driver_text
    } else {
        &s.message
    };
    let focused = GetFocus() == s.path;
    paint_buffered(dc, bounds, |dc| {
        s.renderer.paint(
            dc,
            s.page,
            note,
            &s.options.install_dir.to_string_lossy(),
            s.percent,
            focused,
            error,
        );
    });
}

unsafe fn paint(hwnd: HWND, s: &mut State) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut bounds = RECT::default();
    let _ = GetClientRect(hwnd, &mut bounds);
    paint_to_dc(dc, bounds, s);
    let _ = EndPaint(hwnd, &ps);
}
unsafe fn refresh(hwnd: HWND) {
    let _ = InvalidateRect(Some(hwnd), None, false);
}
/// Shell elevation is required to open the client's requireAdministrator manifest.
unsafe fn launch_client(owner: HWND, dir: &std::path::Path) -> Result<(), String> {
    use windows::Win32::UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW};
    let executable = wide(&dir.join(GUI_EXE_NAME).to_string_lossy());
    let workdir = wide(&dir.to_string_lossy());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        hwnd: owner,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(executable.as_ptr()),
        lpDirectory: PCWSTR(workdir.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    ShellExecuteExW(&mut info).map_err(|e| {
        if e.code().0 as u32 == 0x800704c7 {
            "已取消管理员授权。点击“完成”可重试，或关闭启动选项后退出。".into()
        } else {
            format!("无法启动客户端：{e}")
        }
    })
}

pub(crate) unsafe fn show_page(hwnd: HWND, s: &mut State, page: Page) {
    s.page = page;
    for c in [s.path, s.browse, s.desktop] {
        let _ = ShowWindow(
            c,
            if page == Page::Configure {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }
    let _ = ShowWindow(
        s.open_client,
        if page == Page::Ready && s.launch_allowed {
            SW_SHOW
        } else {
            SW_HIDE
        },
    );
    // Keep the action in the same slot as the client. Esc and the title-bar
    // close button remain available on every page, including during a retry.
    if page.busy() {
        let _ = ShowWindow(s.primary, SW_HIDE);
        label(
            s.secondary,
            if page == Page::Cancelling {
                "正在取消…"
            } else {
                "取消安装"
            },
        );
        let _ = EnableWindow(s.secondary, page == Page::Running);
        let _ = ShowWindow(s.secondary, SW_SHOW);
    } else {
        let _ = ShowWindow(s.secondary, SW_HIDE);
        label(
            s.primary,
            match page {
                Page::Configure => "开始安装",
                Page::RetryDriver => "重试驱动",
                Page::Failed => "返回设置",
                _ => "完成",
            },
        );
        let _ = ShowWindow(s.primary, SW_SHOW);
    }
    refresh(hwnd);
}

pub(crate) unsafe fn finish(hwnd: HWND, s: &mut State, result: Result<InstallResult, String>) {
    s.launch_allowed = false;
    let page = match result {
        Err(e) => {
            s.message = e;
            Page::Failed
        }
        Ok(r) => {
            s.message = r.message;
            if !r.ok {
                Page::Failed
            } else if r.need_reboot {
                Page::Reboot
            } else if !driver_flow::ready(&r.driver) {
                Page::RetryDriver
            } else {
                s.launch_allowed = r.launch;
                Page::Ready
            }
        }
    };
    show_page(hwnd, s, page);
}

unsafe fn begin(hwnd: HWND, s: &mut State, driver_only: bool) {
    if !driver_only {
        s.read_install_options();
        let system = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        match flow::validate_options(
            &s.options,
            &system,
            knownfolder::program_files_x86().ok().as_deref(),
        ) {
            Ok(p) => s.options.install_dir = p,
            Err(e) => {
                s.message = e.message();
                refresh(hwnd);
                return;
            }
        }
    }
    let nonce = origin::new_nonce();
    let prepared = origin::capture_current_origin(&nonce)
        .and_then(|o| origin::write_origin(&o))
        .and_then(
            |p| match super::write_options(&p, &s.options, driver_only) {
                Ok(()) => Ok(p),
                Err(e) => {
                    origin::cleanup_origin(&p);
                    Err(e)
                }
            },
        );
    let dir = match prepared {
        Ok(p) => p,
        Err(e) => {
            s.message = e;
            refresh(hwnd);
            return;
        }
    };
    s.percent = 2;
    s.message = "请在系统提示中允许安装，然后等待文件和驱动配置完成。".into();
    show_page(hwnd, s, Page::Running);
    let args = vec![
        "--worker".into(),
        format!("--origin={}", dir.display()),
        format!("--nonce={nonce}"),
    ];
    let (tx, rx) = mpsc::channel();
    s.work = Some((dir, rx));
    std::thread::spawn(move || {
        let _ = tx.send(super::relaunch_elevated(&args));
    });
    refresh(hwnd);
}
unsafe fn cancel(hwnd: HWND, s: &mut State) {
    if s.page == Page::Cancelling {
        return;
    }
    if s.page == Page::Running {
        if let Some((dir, _)) = &s.work {
            origin::request_cancel(dir);
        }
        s.message =
            "已请求取消，正在等待当前步骤结束。若 Npcap 官方窗口已打开，请在该窗口取消或完成安装。"
                .into();
        show_page(hwnd, s, Page::Cancelling);
    } else {
        let _ = DestroyWindow(hwnd);
    }
}
unsafe fn tick(hwnd: HWND, s: &mut State) {
    let mut needs_refresh = false;

    if let Ok(status) = s.detection.try_recv() {
        s.driver_text = if status == DriverStatus::Available {
            DRIVER_READY
        } else {
            DRIVER_REQUIRED
        }
        .into();
        needs_refresh = true;
    }

    let Some((dir, rx)) = &s.work else {
        if needs_refresh {
            refresh(hwnd);
        }
        return;
    };

    if s.page != Page::Cancelling {
        if let Ok(raw) = std::fs::read(dir.join("status.json")) {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&raw) {
                let new_percent = v["percent"].as_u64().unwrap_or(0).min(100) as u32;
                let new_message = v["message"].as_str().map(String::from);

                // 只在有变化时刷新
                if new_percent != s.percent || new_message.as_ref() != Some(&s.message) {
                    s.percent = new_percent;
                    if let Some(m) = new_message {
                        s.message = m;
                    }
                    needs_refresh = true;
                }
            }
        }
    }

    let completed = match rx.try_recv() {
        Ok(r) => Some(r),
        Err(mpsc::TryRecvError::Disconnected) => {
            Some(Err("安装进程连接已中断，请重新运行安装器。".into()))
        }
        Err(_) => None,
    };

    if let Some(completed) = completed {
        let result = completed
            .and_then(|_| {
                std::fs::read(dir.join("result.json")).map_err(|e| format!("未收到安装结果：{e}"))
            })
            .and_then(|raw| {
                serde_json::from_slice::<InstallResult>(&raw).map_err(|e| e.to_string())
            });
        origin::cleanup_origin(dir);
        s.work = None;
        finish(hwnd, s, result);
    } else if needs_refresh {
        refresh(hwnd);
    }
}
pub(crate) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        let s = Box::new(init(hwnd));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
        return LRESULT(0);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let s = &mut *ptr;
    match msg {
        WM_PAINT => {
            paint(hwnd, s);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_TIMER => {
            tick(hwnd, s);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
            let dc = HDC(wp.0 as *mut _);
            SetTextColor(dc, s.renderer.text());
            SetBkColor(dc, s.renderer.paper());
            SetDCBrushColor(dc, s.renderer.paper());
            LRESULT(GetStockObject(DC_BRUSH).0 as isize)
        }
        WM_DRAWITEM => {
            let d = &*(lp.0 as *const DRAWITEMSTRUCT);
            let kind = match d.CtlID as isize {
                PRIMARY => Button::Primary,
                SECONDARY => Button::Cancel,
                MINIMIZE => Button::Minimize,
                CLOSE => Button::Close,
                ui::ID_BROWSE => Button::Browse,
                _ => return LRESULT(0),
            };
            ui::draw_button(&mut s.renderer, d, kind);
            LRESULT(1)
        }
        WM_COMMAND => {
            match (wp.0 & 0xffff) as isize {
                CLOSE | SECONDARY | 2 => cancel(hwnd, s),
                MINIMIZE => {
                    let _ = ShowWindow(hwnd, SW_MINIMIZE);
                }
                ui::ID_PATH if s.page == Page::Configure => {
                    let event = (wp.0 >> 16) as u32;
                    if event == EN_CHANGE && !s.message.is_empty() {
                        s.message.clear();
                        refresh(hwnd);
                    } else if matches!(event, EN_SETFOCUS | EN_KILLFOCUS) {
                        refresh(hwnd);
                    }
                }
                ui::ID_BROWSE if s.page == Page::Configure => {
                    if let Some(p) = ui::pick_directory(hwnd, &ui::edit_text(s.path)) {
                        label(s.path, &p.to_string_lossy());
                    }
                }
                PRIMARY | 1 => match s.page {
                    Page::Configure => begin(hwnd, s, false),
                    Page::Failed => {
                        s.message.clear();
                        show_page(hwnd, s, Page::Configure);
                        let _ = SetFocus(Some(s.path));
                    }
                    Page::RetryDriver => begin(hwnd, s, true),
                    Page::Ready | Page::Reboot => {
                        if s.should_launch() {
                            if let Err(e) = launch_client(hwnd, &s.options.install_dir) {
                                s.message = format!("客户端已安装，但无法打开：{e}");
                                refresh(hwnd);
                                return LRESULT(0);
                            }
                        }
                        let _ = DestroyWindow(hwnd);
                    }
                    Page::Running | Page::Cancelling => {}
                },
                _ => {}
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xffff) as i16 as i32;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as i32;
            let c = s.renderer.controls();
            if y < c.close.bottom {
                let _ = SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    Some(WPARAM(HTCAPTION as usize)),
                    Some(lp),
                );
            } else if s.page == Page::Configure
                && y >= c.browse.top
                && y < c.browse.bottom
                && x >= c.desktop.left
                && x < c.browse.left
            {
                let _ = SetFocus(Some(s.path));
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            let dark = winutil::is_system_dark_mode();
            if dark != s.is_dark {
                s.is_dark = dark;
                s.renderer.set_dark(dark);
                winutil::set_window_dark_mode(hwnd, dark);
                for c in [s.desktop, s.open_client] {
                    ui::theme_checkbox(c, dark, s.dpi);
                }
                for c in s.children() {
                    let _ = InvalidateRect(Some(c), None, true);
                }
                refresh(hwnd);
            }
            LRESULT(0)
        }
        WM_DPICHANGED if lp.0 != 0 => {
            let suggested = *(lp.0 as *const RECT);
            let (dpi, bounds) = setup::placement(
                (wp.0 & 0xffff) as u32,
                Some(suggested),
                rect_work_area(suggested),
            );
            let _ = SetWindowPos(
                hwnd,
                None,
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if dpi != s.dpi {
                s.dpi = dpi;
                let old = std::mem::replace(&mut s.renderer, Renderer::new(dpi, s.is_dark));
                s.layout_controls();
                drop(old);
            }
            refresh(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            cancel(hwnd, s);
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = KillTimer(Some(hwnd), 1);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
pub fn run() {
    unsafe {
        if let Some(hwnd) = ui::create_popup(w!("DrcomSetup"), "安装 TideLink", Some(wndproc)) {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if !IsDialogMessageW(hwnd, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_menu_is_independent_of_desktop_and_launch_choices() {
        unsafe {
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                352,
                392,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let options = InstallOptions {
                start_menu_shortcut: false,
                ..InstallOptions::default()
            };
            let mut state = create_state(parent, options, mpsc::channel().1, 96, false);
            assert_eq!(
                state
                    .children()
                    .iter()
                    .filter(|&&c| {
                        GetWindowLongPtrW(c, GWL_STYLE) & WS_VISIBLE.0 as isize != 0
                            && GetWindowLongPtrW(c, GWL_STYLE) & 15 == BS_AUTOCHECKBOX as isize
                    })
                    .count(),
                1
            );
            for enabled in [true, false] {
                state.read_install_options();
                assert_eq!(state.options.desktop_shortcut, enabled);
                assert!(!state.options.start_menu_shortcut);
                assert!(!state.should_launch());
                let _ = SendMessageW(state.desktop, BM_CLICK, None, None);
            }
            let _ = DestroyWindow(parent);
        }
    }
}
