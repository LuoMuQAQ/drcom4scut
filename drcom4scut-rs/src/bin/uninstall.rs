#![windows_subsystem = "windows"]

//! Native uninstaller: confirm UI, then a hashed copy deletes the install tree.

use std::path::PathBuf;
use std::time::Duration;

use drcom4scut_gui::install::driver_removal::CaptureDriver;
use drcom4scut_gui::install::flow::{plan_uninstall, UninstallPlan};
use drcom4scut_gui::install::selfdelete;
use drcom4scut_gui::install::ui;
use drcom4scut_gui::install::UNINSTALL_MUTEX_NAME;
use drcom4scut_gui::platform::{self, AlreadyRunning};
use drcom4scut_gui::ui::compact::setup::{self, Button, Renderer};
use drcom4scut_gui::ui::winutil::*;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::DRAWITEMSTRUCT;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

const NEXT: isize = 3001;
const KEEP: isize = 3002;
const CLOSE: isize = 3003;
const MINIMIZE: isize = 3004;
const REMOVE: isize = 3005;
const REMOVE_DRIVER: isize = 3006;

fn is_elevated() -> bool {
    drcom4scut_gui::install::sid::is_elevated()
}

fn quote_arg(arg: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n(
            '\\',
            if c == '"' { slashes * 2 + 1 } else { slashes },
        ));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

fn relaunch_elevated(args: &[String]) -> Result<(), String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_w: Vec<u16> = {
        use std::os::windows::ffi::OsStrExt;
        exe.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let arguments = args
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let args_w: Vec<u16> = arguments.encode_utf16().chain(std::iter::once(0)).collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe_w.as_ptr()),
        lpParameters: PCWSTR(args_w.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code().0 as u32 == 0x800704c7 {
                "已取消管理员授权，尚未开始卸载。".into()
            } else {
                format!("提权失败：{e}")
            }
        })?;
        if !info.hProcess.is_invalid() {
            let _ = WaitForSingleObject(info.hProcess, u32::MAX);
            let _ = CloseHandle(info.hProcess);
        }
    }
    Ok(())
}

fn run_cleanup(plan: &UninstallPlan) -> Vec<String> {
    drcom4scut_gui::install::flow::run_uninstall(plan)
}

fn origin_pid_from(args: &[String]) -> u32 {
    args.iter()
        .find_map(|a| a.strip_prefix("--origin-pid="))
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

fn is_cleanup_phase(args: &[String]) -> bool {
    args.iter().any(|a| a == "--cleanup-phase")
}

fn cleanup_phase(origin_pid: u32) -> i32 {
    let self_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            ui::alert(HWND::default(), "卸载失败", &e.to_string());
            return 1;
        }
    };
    if !is_elevated() {
        return 1;
    }
    let code = cleanup_install(&self_exe, origin_pid);
    if let Err(e) = selfdelete::cleanup_copy(&self_exe) {
        ui::alert(HWND::default(), "卸载临时文件清理未完成", &e);
        return 1;
    }
    code
}

fn cleanup_install(self_exe: &std::path::Path, origin_pid: u32) -> i32 {
    let target = match selfdelete::read_cleanup_target(&self_exe) {
        Ok(t) => t,
        Err(e) => {
            ui::alert(HWND::default(), "卸载失败", &e);
            return 1;
        }
    };
    let install_dir = PathBuf::from(&target.install_dir);
    if drcom4scut_gui::install::validate::is_reparse_point(&install_dir) {
        ui::alert(HWND::default(), "卸载失败", "安装目录是重解析点，已停止。");
        return 1;
    }
    drcom4scut_gui::install::flow::leave_install_dir(&install_dir);
    if let Some(parent) = self_exe.parent() {
        let _ = std::env::set_current_dir(parent);
    }
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while origin_pid != 0 && std::time::Instant::now() < deadline {
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        };
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, origin_pid) {
                let w = WaitForSingleObject(h, 200);
                let _ = CloseHandle(h);
                if w == WAIT_OBJECT_0 {
                    break;
                }
            } else {
                break;
            }
        }
    }
    let _guard = match drcom4scut_gui::install::maintenance::acquire() {
        Ok(g) => g,
        Err(e) => {
            ui::alert(HWND::default(), "卸载未开始", &e);
            return 1;
        }
    };
    let state = match drcom4scut_gui::install::identity::load_state(
        &install_dir.join("install-state.json"),
    ) {
        Ok(s) => s,
        Err(e) => {
            ui::alert(HWND::default(), "卸载失败", &e);
            return 1;
        }
    };
    if state.install_id != target.install_id
        || !drcom4scut_gui::install::identity::state_matches_dir(&state, &install_dir)
    {
        ui::alert(
            HWND::default(),
            "卸载失败",
            "卸载目标与受保护交接信息不一致。",
        );
        return 1;
    }
    let plan = UninstallPlan { install_dir, state };
    let leftover = run_cleanup(&plan);
    if let Err(e) = launch_requested_driver(
        &leftover,
        target.remove_driver,
        CaptureDriver::launch_wizard,
    ) {
        ui::alert(
            HWND::default(),
            "客户端已卸载",
            &format!("{e}\n可在 Windows 设置的“已安装的应用”中单独卸载驱动。"),
        );
        return 1;
    }
    if leftover.is_empty() {
        0
    } else {
        ui::alert(
            HWND::default(),
            "卸载未完全完成",
            &format!(
                "卸载入口已保留，请关闭占用或重启后重新运行卸载：\n{}",
                leftover.join("\n")
            ),
        );
        1
    }
}

fn launch_requested_driver(
    leftover: &[String],
    selected: Option<CaptureDriver>,
    launch: impl FnOnce(CaptureDriver) -> Result<(), String>,
) -> Result<(), String> {
    if let Some(driver) = selected.filter(|_| leftover.is_empty()) {
        launch(driver).map_err(|e| format!("{}：{e}", driver.name()))?;
    }
    Ok(())
}

fn launch_cleanup(remove_driver: Option<CaptureDriver>) -> Result<(), String> {
    let self_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let plan = plan_uninstall(&self_exe)?;
    let copy = selfdelete::copy_self_to_secure_temp(&self_exe, &plan.state.install_id)?;
    let launch = (|| -> Result<(), String> {
        selfdelete::write_cleanup_target(
            &copy,
            &plan.install_dir,
            &plan.state.install_id,
            remove_driver,
        )?;
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new(&copy);
        cmd.arg("--cleanup-phase")
            .arg(format!("--origin-pid={}", std::process::id()))
            .creation_flags(0);
        if let Some(parent) = copy.parent() {
            cmd.current_dir(parent);
        }
        cmd.spawn().map_err(|e| format!("无法启动清理进程：{e}"))?;
        Ok(())
    })();
    if let Err(e) = launch {
        if let Err(cleanup) = selfdelete::cleanup_copy(&copy) {
            return Err(format!("{e}；{cleanup}"));
        }
        return Err(e);
    }
    drcom4scut_gui::install::flow::leave_install_dir(&plan.install_dir);
    Ok(())
}

struct UnUi {
    renderer: Renderer,
    dpi: u32,
    dark: bool,
    directory: String,
    confirm: bool,
    driver: Option<CaptureDriver>,
    confirm_driver: Option<CaptureDriver>,
    driver_switch: HWND,
    next: HWND,
    keep: HWND,
    remove: HWND,
    minimize: HWND,
    close: HWND,
}

impl UnUi {
    unsafe fn new(
        hwnd: HWND,
        dpi: u32,
        dark: bool,
        directory: String,
        driver: Option<CaptureDriver>,
    ) -> Self {
        let s = Self {
            renderer: Renderer::new(dpi, dark),
            dpi,
            dark,
            directory,
            confirm: false,
            driver,
            confirm_driver: None,
            driver_switch: ui::create_child_check(
                hwnd,
                REMOVE_DRIVER,
                0,
                0,
                0,
                0,
                match driver {
                    Some(CaptureDriver::Npcap) => "卸载 Npcap 驱动",
                    Some(CaptureDriver::WinPcap) => "卸载 WinPcap 驱动",
                    None => "",
                },
                false,
            ),
            next: ui::button(hwnd, NEXT, "继续卸载"),
            keep: ui::button(hwnd, KEEP, "保留客户端"),
            remove: ui::button(hwnd, REMOVE, "确认卸载"),
            minimize: ui::button(hwnd, MINIMIZE, "最小化"),
            close: ui::button(hwnd, CLOSE, "关闭"),
        };
        if driver.is_none() {
            let _ = ShowWindow(s.driver_switch, SW_HIDE);
        }
        let _ = ShowWindow(s.keep, SW_HIDE);
        let _ = ShowWindow(s.remove, SW_HIDE);
        s.layout();
        s
    }

    fn children(&self) -> [(HWND, RECT); 6] {
        let c = self.renderer.controls();
        [
            (self.driver_switch, c.remove_driver),
            (self.next, c.action),
            (self.keep, c.action),
            (self.remove, c.remove),
            (self.minimize, c.minimize),
            (self.close, c.close),
        ]
    }

    unsafe fn layout(&self) {
        ui::theme_checkbox(self.driver_switch, self.dark, self.dpi);
        for (child, r) in self.children() {
            ui::apply_font(child, self.renderer.body_font());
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
    }

    unsafe fn show_confirmation(&mut self, hwnd: HWND, confirm: bool) {
        self.confirm = confirm;
        self.confirm_driver = self
            .driver
            .filter(|_| confirm && ui::is_checked(self.driver_switch));
        let _ = ShowWindow(
            self.driver_switch,
            if !confirm && self.driver.is_some() {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
        let (hide, show) = if confirm {
            (self.next, self.keep)
        } else {
            (self.keep, self.next)
        };
        let _ = ShowWindow(hide, SW_HIDE);
        let _ = ShowWindow(self.remove, if confirm { SW_SHOW } else { SW_HIDE });
        let _ = ShowWindow(show, SW_SHOW);
        let _ = SetFocus(Some(show));
        let _ = InvalidateRect(Some(hwnd), None, false);
    }

    unsafe fn paint(&mut self, dc: HDC, bounds: RECT) {
        paint_buffered(dc, bounds, |dc| {
            self.renderer.paint_uninstall(
                dc,
                self.confirm,
                &self.directory,
                self.driver.map(CaptureDriver::name),
                self.confirm_driver.is_some(),
            );
        });
    }

    // Neither a generic IDOK nor a repeated click on Next may trigger cleanup.
    fn confirmed_click(&self, wp: WPARAM, lp: LPARAM) -> bool {
        self.confirm
            && wp.0 == REMOVE as usize
            && !self.remove.0.is_null()
            && lp.0 == self.remove.0 as isize
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_CREATE {
        let mut bounds = RECT::default();
        let _ = GetWindowRect(hwnd, &mut bounds);
        let (dpi, _) = setup::placement(window_dpi(hwnd), Some(bounds), rect_work_area(bounds));
        let dark = is_system_dark_mode();
        ui::round_corners(hwnd);
        set_window_dark_mode(hwnd, dark);
        let directory = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.display().to_string()))
            .unwrap_or_else(|| "无法读取安装位置".into());
        let s = Box::new(UnUi::new(
            hwnd,
            dpi,
            dark,
            directory,
            CaptureDriver::detected(),
        ));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(s) as isize);
        return LRESULT(0);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut UnUi;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let s = &mut *ptr;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut bounds = RECT::default();
            let _ = GetClientRect(hwnd, &mut bounds);
            s.paint(dc, bounds);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_DRAWITEM => {
            let d = &*(lp.0 as *const DRAWITEMSTRUCT);
            let kind = match d.CtlID as isize {
                NEXT => Button::Primary,
                KEEP => Button::Keep,
                REMOVE => Button::Remove,
                CLOSE => Button::Close,
                MINIMIZE => Button::Minimize,
                _ => return LRESULT(0),
            };
            ui::draw_button(&mut s.renderer, d, kind);
            LRESULT(1)
        }
        WM_COMMAND => {
            if s.confirmed_click(wp, lp) {
                // Return to the safe first step on failure, so retry also needs confirmation.
                let selected = s.confirm_driver;
                s.show_confirmation(hwnd, false);
                match launch_cleanup(selected) {
                    Ok(()) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    Err(e) => ui::alert(hwnd, "卸载失败", &e),
                }
            } else {
                match (wp.0 & 0xffff) as isize {
                    MINIMIZE => {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    KEEP | 1 | 2 if s.confirm => s.show_confirmation(hwnd, false),
                    NEXT | 1 if !s.confirm => s.show_confirmation(hwnd, true),
                    CLOSE | 2 => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if ((lp.0 >> 16) & 0xffff) < s.renderer.controls().close.bottom as isize {
                let _ = SendMessageW(
                    hwnd,
                    WM_NCLBUTTONDOWN,
                    Some(WPARAM(HTCAPTION as usize)),
                    Some(lp),
                );
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            let dark = is_system_dark_mode();
            if dark != s.dark {
                s.dark = dark;
                s.renderer.set_dark(dark);
                ui::theme_checkbox(s.driver_switch, dark, s.dpi);
                set_window_dark_mode(hwnd, dark);
                for (child, _) in s.children() {
                    let _ = InvalidateRect(Some(child), None, false);
                }
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            LRESULT(0)
        }
        WM_DPICHANGED if lp.0 != 0 => {
            let suggested = *(lp.0 as *const RECT);
            let (dpi, r) = setup::placement(
                (wp.0 & 0xffff) as u32,
                Some(suggested),
                rect_work_area(suggested),
            );
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if dpi != s.dpi {
                s.dpi = dpi;
                let old = std::mem::replace(&mut s.renderer, Renderer::new(dpi, s.dark));
                s.layout();
                drop(old);
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn quiet_mode() -> bool {
    std::env::args().any(|a| a == "--quiet")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if is_cleanup_phase(&args) {
        std::process::exit(cleanup_phase(origin_pid_from(&args)));
    }
    if !is_elevated() {
        let rest: Vec<String> = args.iter().skip(1).cloned().collect();
        if let Err(e) = relaunch_elevated(&rest) {
            ui::alert(HWND::default(), "卸载失败", &e);
        }
        return;
    }
    match platform::acquire(UNINSTALL_MUTEX_NAME) {
        Ok(_guard) => run_elevated_ui(),
        Err(AlreadyRunning::InstanceRunning) => {}
        Err(_) => run_elevated_ui(),
    }
}

fn run_elevated_ui() {
    if quiet_mode() {
        if let Err(e) = launch_cleanup(None) {
            ui::alert(HWND::default(), "卸载失败", &e);
        }
        return;
    }
    let Some(hwnd) = ui::create_popup(w!("DrcomUninstall"), "卸载 TideLink", Some(wndproc))
    else {
        ui::alert(HWND::default(), "卸载失败", "无法创建卸载窗口。");
        return;
    };
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            // Preserve the original safe default, including when a child owns focus.
            if msg.message == WM_KEYDOWN && matches!(msg.wParam.0, 13 | 27) {
                if msg.lParam.0 & (1 << 30) == 0 {
                    let command = if msg.wParam.0 == 13 { 1 } else { 2 };
                    let _ = SendMessageW(hwnd, WM_COMMAND, Some(WPARAM(command)), None);
                }
            } else if !IsDialogMessageW(hwnd, &msg).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_phase_does_not_need_install_dir() {
        let args = vec![
            "uninstall.exe".into(),
            "--cleanup-phase".into(),
            "--origin-pid=12".into(),
        ];
        assert!(is_cleanup_phase(&args));
        assert_eq!(origin_pid_from(&args), 12);
        assert!(!is_cleanup_phase(&["uninstall.exe".into()]));
    }

    #[test]
    fn quote_arg_covers_spaces() {
        assert_eq!(quote_arg("--quiet"), "\"--quiet\"");
        assert_eq!(
            quote_arg(r"C:\Program Files\app"),
            r#""C:\Program Files\app""#
        );
    }

    struct TestCanvas {
        bmp: SvgBmp,
        dc: HDC,
        old: HGDIOBJ,
    }
    impl TestCanvas {
        unsafe fn new(w: i32, h: i32) -> Self {
            let svg =
                format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}"/>"#);
            let bmp = rasterize_svg(svg.as_bytes(), w.max(h) as u32).unwrap();
            let dc = CreateCompatibleDC(None);
            let old = SelectObject(dc, HGDIOBJ(bmp.hbmp.0));
            Self { bmp, dc, old }
        }
        unsafe fn save_png(&self, path: &std::path::Path) {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = GdiFlush();
            let mut pixels =
                std::slice::from_raw_parts(self.bmp.bits, (self.bmp.w * self.bmp.h * 4) as usize)
                    .to_vec();
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            let pixmap = resvg::tiny_skia::Pixmap::from_vec(
                pixels,
                resvg::tiny_skia::IntSize::from_wh(self.bmp.w as u32, self.bmp.h as u32).unwrap(),
            )
            .unwrap();
            pixmap.save_png(path).unwrap();
        }
    }
    impl Drop for TestCanvas {
        fn drop(&mut self) {
            unsafe {
                let _ = SelectObject(self.dc, self.old);
                let _ = DeleteDC(self.dc);
            }
        }
    }

    unsafe extern "system" fn fixture_proc(
        hwnd: HWND,
        msg: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> LRESULT {
        // No installation lookup, UAC or cleanup in the snapshot harness.
        if msg == WM_DRAWITEM {
            wndproc(hwnd, msg, wp, lp)
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }

    unsafe fn print_children(canvas: &TestCanvas, parent: HWND, state: &mut UnUi) {
        let bounds = RECT {
            left: 0,
            top: 0,
            right: canvas.bmp.w,
            bottom: canvas.bmp.h,
        };
        state.paint(canvas.dc, bounds);
        let mut parent_rect = RECT::default();
        GetWindowRect(parent, &mut parent_rect).unwrap();
        for (child, _) in state.children() {
            if GetWindowLongPtrW(child, GWL_STYLE) & WS_VISIBLE.0 as isize == 0 {
                continue;
            }
            let mut child_rect = RECT::default();
            GetWindowRect(child, &mut child_rect).unwrap();
            let saved = SaveDC(canvas.dc);
            let x = child_rect.left - parent_rect.left;
            let y = child_rect.top - parent_rect.top;
            let _ = IntersectClipRect(
                canvas.dc,
                x,
                y,
                x + child_rect.right - child_rect.left,
                y + child_rect.bottom - child_rect.top,
            );
            let _ = SetViewportOrgEx(canvas.dc, x, y, None);
            let _ = SendMessageW(
                child,
                WM_PRINT,
                Some(WPARAM(canvas.dc.0 as usize)),
                Some(LPARAM((PRF_CLIENT | PRF_NONCLIENT) as isize)),
            );
            let _ = RestoreDC(canvas.dc, saved);
        }
    }

    unsafe fn create_fixture_parent(w: i32, h: i32) -> (HWND, isize) {
        let parent = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!(""),
            WS_POPUP,
            0,
            0,
            w,
            h,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let old_proc = SetWindowLongPtrW(
            parent,
            GWLP_WNDPROC,
            fixture_proc as *const () as usize as isize,
        );
        (parent, old_proc)
    }

    unsafe fn with_fixture(
        dpi: u32,
        dark: bool,
        driver: Option<CaptureDriver>,
        test: impl FnOnce(HWND, &mut UnUi, i32, i32),
    ) {
        let w = scale(352, dpi);
        let h = scale(392, dpi);
        let (hwnd, old_proc) = create_fixture_parent(w, h);
        let mut s = Box::new(UnUi::new(
            hwnd,
            dpi,
            dark,
            r"C:\Program Files\drcom4scutGUI".into(),
            driver,
        ));
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut *s as *mut _ as isize);
        test(hwnd, &mut s, w, h);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, old_proc);
        let _ = DestroyWindow(hwnd);
    }

    #[test]
    fn only_a_distinct_confirmation_click_can_remove_the_client() {
        unsafe {
            for dpi in [96, 120, 144, 168, 192, 216, 240, 264, 288] {
                with_fixture(dpi, false, Some(CaptureDriver::Npcap), |hwnd, s, w, h| {
                    let remove = WPARAM(REMOVE as usize);
                    let from_remove = LPARAM(s.remove.0 as isize);
                    for confirm in [false, true, false] {
                        s.show_confirmation(hwnd, confirm);
                        assert_eq!(s.confirmed_click(remove, from_remove), confirm);
                        assert!(!s.confirmed_click(WPARAM(1), LPARAM(0)));
                        assert!(!s.confirmed_click(WPARAM(2), LPARAM(0)));
                        assert!(!s.confirmed_click(remove, LPARAM(s.next.0 as isize)));
                        assert!(
                            !s.confirmed_click(WPARAM(NEXT as usize), LPARAM(s.next.0 as isize))
                        );
                        let mut visible = Vec::<RECT>::new();
                        for (child, r) in s.children() {
                            let shown =
                                GetWindowLongPtrW(child, GWL_STYLE) & WS_VISIBLE.0 as isize != 0;
                            if child == s.next || child == s.driver_switch {
                                assert_eq!(shown, !confirm);
                            }
                            if child == s.keep || child == s.remove {
                                assert_eq!(shown, confirm);
                            }
                            if !shown {
                                continue;
                            }
                            assert!(r.left >= 0 && r.top >= 0 && r.right <= w && r.bottom <= h);
                            assert!(visible.iter().all(|v| r.left >= v.right
                                || r.right <= v.left
                                || r.top >= v.bottom
                                || r.bottom <= v.top));
                            visible.push(r);
                        }
                        assert_eq!(visible.len(), 4);
                    }
                });
            }
        }
    }

    #[test]
    fn driver_requires_a_separate_opt_in_and_successful_cleanup() {
        unsafe {
            with_fixture(96, false, Some(CaptureDriver::Npcap), |hwnd, s, _, _| {
                assert_eq!(ui::edit_text(s.driver_switch), "卸载 Npcap 驱动");
                assert!(!ui::is_checked(s.driver_switch));
                s.show_confirmation(hwnd, true);
                assert_eq!(s.confirm_driver, None);
                s.show_confirmation(hwnd, false);
                let _ = SendMessageW(s.driver_switch, BM_CLICK, None, None);
                s.show_confirmation(hwnd, true);
                assert_eq!(s.confirm_driver, Some(CaptureDriver::Npcap));
                s.show_confirmation(hwnd, false);
                assert_eq!(s.confirm_driver, None);
            });
            with_fixture(96, false, Some(CaptureDriver::WinPcap), |hwnd, s, _, _| {
                assert_eq!(ui::edit_text(s.driver_switch), "卸载 WinPcap 驱动");
                let _ = SendMessageW(s.driver_switch, BM_CLICK, None, None);
                s.show_confirmation(hwnd, true);
                assert_eq!(s.confirm_driver, Some(CaptureDriver::WinPcap));
            });
            with_fixture(96, false, None, |hwnd, s, _, _| {
                assert_eq!(
                    GetWindowLongPtrW(s.driver_switch, GWL_STYLE) & WS_VISIBLE.0 as isize,
                    0
                );
                s.show_confirmation(hwnd, true);
                assert_eq!(s.confirm_driver, None);
            });
        }
        let selected = Some(CaptureDriver::Npcap);
        launch_requested_driver(&[], None, |_| panic!("no consent")).unwrap();
        launch_requested_driver(&["busy".into()], selected, |_| {
            panic!("client still present")
        })
        .unwrap();
        let mut opened = None;
        launch_requested_driver(&[], selected, |d| {
            opened = Some(d);
            Ok(())
        })
        .unwrap();
        assert_eq!(opened, selected);
        assert!(launch_requested_driver(&[], selected, |_| Err("cancelled".into())).is_err());
    }

    #[test]
    #[ignore = "explicit offscreen uninstall snapshot rendering and PNG artifacts"]
    fn render_compact_uninstall_snapshots() {
        let dir = PathBuf::from(
            std::env::var_os("DRCOM_UI_ARTIFACT_DIR").expect("set artifact directory"),
        );
        for (mode, dark) in [("light", false), ("dark", true)] {
            for dpi in [96, 120, 144, 192, 288] {
                unsafe {
                    with_fixture(dpi, dark, Some(CaptureDriver::Npcap), |hwnd, s, w, h| {
                        for page in [
                            "overview",
                            "confirm",
                            "driver-on",
                            "confirm-driver",
                            "long-path",
                            "no-driver",
                        ] {
                            if page == "driver-on" {
                                s.show_confirmation(hwnd, false);
                                let _ = SendMessageW(s.driver_switch, BM_CLICK, None, None);
                            }
                            if page == "no-driver" {
                                s.driver = None;
                                s.show_confirmation(hwnd, false);
                            }
                            if page == "long-path" {
                                s.directory =
                                    r"D:\Campus Client\长路径测试\Windows x64\客户端\drcom4scutGUI"
                                        .into();
                            }
                            if matches!(page, "confirm" | "confirm-driver") {
                                s.show_confirmation(hwnd, true);
                            }
                            let canvas = TestCanvas::new(w, h);
                            print_children(&canvas, hwnd, s);
                            let path = dir.join(format!("uninstall-{mode}-{dpi}dpi-{page}.png"));
                            canvas.save_png(&path);
                            golden_review(&path);
                        }
                    });
                }
            }
        }
    }
}
