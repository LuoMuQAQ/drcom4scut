#![windows_subsystem = "windows"]
//! Native installer: responsive unelevated UI, elevated file/driver worker.
use drcom4scut_gui::install::{
    acl, cli, driver, driver_flow, flow, identity, knownfolder, origin, sid,
};
use flow::{InstallOptions, InstallResult};
use std::path::{Path, PathBuf};
use windows::core::{w, PCWSTR};

#[path = "../install/setup_window.rs"]
mod setup_window;

fn relaunch_elevated(args: &[String]) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let executable = drcom4scut_gui::ui::winutil::wide(&exe.to_string_lossy());
    let arguments = args
        .iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ");
    let parameters = drcom4scut_gui::ui::winutil::wide(&arguments);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(executable.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code().0 as u32 == 0x800704c7 {
                "已取消管理员授权，尚未开始安装。".into()
            } else {
                format!("无法启动安装：{e}")
            }
        })?;
        if info.hProcess.is_invalid() {
            return Err("安装进程没有返回句柄。".into());
        }
        let wait = WaitForSingleObject(info.hProcess, u32::MAX);
        let mut code = 0;
        let result = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        if wait != WAIT_OBJECT_0 || result.is_err() {
            return Err("无法读取安装进程结果。".into());
        }
        if code != 0 {
            return Err(format!("安装进程未正常完成（{code}）。"));
        }
    }
    Ok(())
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

fn write_options(dir: &Path, opts: &InstallOptions, driver_only: bool) -> Result<(), String> {
    let value = serde_json::json!({ "installDir": opts.install_dir.to_string_lossy(),
        "desktopShortcut": opts.desktop_shortcut, "startMenuShortcut": opts.start_menu_shortcut,
        "launchAfter": opts.launch_after, "driverOnly": driver_only });
    std::fs::write(dir.join("options.json"), value.to_string()).map_err(|e| e.to_string())
}

fn read_options(dir: &Path) -> Result<(InstallOptions, bool), String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Options {
        install_dir: PathBuf,
        desktop_shortcut: bool,
        start_menu_shortcut: bool,
        launch_after: bool,
        #[serde(default)]
        driver_only: bool,
    }
    let raw = std::fs::read(dir.join("options.json")).map_err(|e| e.to_string())?;
    let o: Options = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let mut options = InstallOptions {
        install_dir: o.install_dir,
        desktop_shortcut: o.desktop_shortcut,
        start_menu_shortcut: o.start_menu_shortcut,
        launch_after: o.launch_after,
        ..Default::default()
    };
    let system = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    options.install_dir = flow::validate_options(
        &options,
        &system,
        knownfolder::program_files_x86().ok().as_deref(),
    )
    .map_err(|e| e.message())?;
    Ok((options, o.driver_only))
}

fn progress(dir: &Path, percent: u32, message: &str) {
    origin::write_status(
        dir,
        &serde_json::json!({"percent":percent,"message":message}).to_string(),
    );
}

fn worker_main(dir: PathBuf, nonce: String) -> i32 {
    if !sid::is_elevated() {
        return 1;
    }
    // Never write a result to a directory that failed validation.
    let source = match origin::verify_origin(&dir, &nonce) {
        Ok(o) => o,
        Err(_) => return 1,
    };
    let action = || -> Result<InstallResult, String> {
        let _guard = drcom4scut_gui::install::maintenance::acquire()?;
        let (opts, driver_only) = read_options(&dir)?;
        if driver_only {
            let registered = drcom4scut_gui::install::registry::registered_install_dir()?;
            drcom4scut_gui::install::registry::enforce_single_install(
                &opts.install_dir,
                registered.as_deref(),
            )?;
        }
        if origin::cancel_requested(&dir) {
            return Err("安装已取消。".into());
        }
        let install_result = if driver_only {
            flow::verify_driver_only_preflight(&opts.install_dir)?;
            Ok(None)
        } else {
            progress(&dir, 8, "正在准备安装文件…");
            let payload = flow::default_payload()?;
            flow::install_package(
                &opts,
                &source,
                &payload,
                &mut |percent, message| progress(&dir, percent, message),
                &|| origin::cancel_requested(&dir),
            )
        };
        // S6-01: driver/migration/launch follow-ups run only through the shared
        // gate and only after a fully verified committed install result.
        let (outcome, _counts) = flow::run_gui_worker_followups(
            &opts,
            install_result,
            |migration_notice| {
                driver_flow::installed_result(
                    &driver::RealDriverHost,
                    &opts,
                    migration_notice,
                    || {
                        // Keep the full driver executable path within MAX_PATH even
                        // when the install root is 200 UTF-16 units. Exclusive create
                        // still protects against a (120-bit) random-name collision.
                        let id = identity::new_install_id().replace('-', "");
                        let cache = opts.install_dir.join(format!(".npcap-setup-{}", &id[..30]));
                        acl::create_new_secure_dir(&cache, acl::recovery_sddl())?;
                        if let Err(error) = acl::verify_recovery_acl(&cache) {
                            let _ = std::fs::remove_dir(&cache);
                            return Err(error);
                        }
                        Ok(cache)
                    },
                    &mut |p| progress(&dir, p.percent, &p.message),
                    &|| origin::cancel_requested(&dir),
                )
            },
            |_| {},
        );
        outcome
    };
    let result = action().unwrap_or_else(|message| InstallResult {
        ok: false,
        install_dir: String::new(),
        version: env!("CARGO_PKG_VERSION").into(),
        driver: String::new(),
        need_reboot: false,
        message,
        launch: false,
    });
    progress(
        &dir,
        100,
        if result.ok {
            "安装步骤已完成"
        } else {
            "安装未完成"
        },
    );
    origin::write_result(&dir, &serde_json::to_string(&result).unwrap());
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--worker") {
        let dir = args
            .iter()
            .find_map(|a| a.strip_prefix("--origin="))
            .map(PathBuf::from);
        let nonce = args
            .iter()
            .find_map(|a| a.strip_prefix("--nonce="))
            .map(str::to_owned);
        if let (3, Some(dir), Some(nonce)) = (args.len(), dir, nonce) {
            std::process::exit(worker_main(dir, nonce));
        }
        std::process::exit(cli::INVALID_ARGUMENTS);
    }
    if let Some(code) = cli::run_args(&args) {
        std::process::exit(code);
    } else {
        setup_window::run();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drcom4scut_gui::install::ui;
    use drcom4scut_gui::ui::compact::setup::Page;
    use drcom4scut_gui::ui::winutil::*;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    #[test]
    fn worker_arguments_quote_spaces_and_trailing_slashes() {
        assert_eq!(
            quote_arg(r"--origin=C:\Users\Test User\Temp\setup"),
            r#""--origin=C:\Users\Test User\Temp\setup""#
        );
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg("C:\\folder\\"), "\"C:\\folder\\\\\"");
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
        if matches!(
            msg,
            WM_DRAWITEM | WM_CTLCOLORBTN | WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT
        ) || (msg == WM_COMMAND && wp.0 & 0xffff == ui::ID_PATH as usize)
        {
            setup_window::wndproc(hwnd, msg, wp, lp)
        } else {
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }

    unsafe fn print_children(canvas: &TestCanvas, parent: HWND, state: &mut setup_window::State) {
        let bounds = RECT {
            left: 0,
            top: 0,
            right: canvas.bmp.w,
            bottom: canvas.bmp.h,
        };
        setup_window::paint_to_dc(canvas.dc, bounds, state);
        let mut parent_rect = RECT::default();
        GetWindowRect(parent, &mut parent_rect).unwrap();
        for child in state.children() {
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

    unsafe fn fixture_state(parent: HWND, dark: bool, dpi: u32) -> Box<setup_window::State> {
        let mut state = Box::new(setup_window::create_state(
            parent,
            InstallOptions::default(),
            std::sync::mpsc::channel().1,
            dpi,
            dark,
        ));
        state.driver_text = setup_window::DRIVER_READY.into();
        SetWindowLongPtrW(parent, GWLP_USERDATA, &mut *state as *mut _ as isize);
        state
    }

    unsafe fn destroy_fixture(parent: HWND, old_proc: isize) {
        SetWindowLongPtrW(parent, GWLP_USERDATA, 0);
        SetWindowLongPtrW(parent, GWLP_WNDPROC, old_proc);
        let _ = DestroyWindow(parent);
    }

    unsafe fn visible(child: HWND) -> bool {
        GetWindowLongPtrW(child, GWL_STYLE) & WS_VISIBLE.0 as isize != 0
    }

    #[test]
    fn checkbox_roundtrip_stays_interactive() {
        unsafe {
            let (parent, old_proc) = create_fixture_parent(352, 392);
            let mut state = fixture_state(parent, false, 96);
            assert!(visible(state.desktop));
            assert!(ui::is_checked(state.desktop));
            assert!(!visible(state.open_client));
            assert!(!state.should_launch());
            let _ = SendMessageW(state.desktop, BM_CLICK, None, None);
            assert!(!ui::is_checked(state.desktop));
            let result = InstallResult {
                ok: true,
                install_dir: String::new(),
                version: env!("CARGO_PKG_VERSION").into(),
                need_reboot: false,
                launch: true,
                message: String::new(),
                driver: "available".into(),
            };
            setup_window::finish(parent, &mut state, Ok(result.clone()));
            assert!(!visible(state.desktop));
            assert!(visible(state.open_client));
            assert_eq!(ui::edit_text(state.primary), "完成");
            assert!(state.should_launch());
            let _ = SendMessageW(state.open_client, BM_CLICK, None, None);
            assert!(!state.should_launch());
            let _ = SendMessageW(state.open_client, BM_CLICK, None, None);
            assert!(state.should_launch());
            setup_window::finish(
                parent,
                &mut state,
                Ok(InstallResult {
                    launch: false,
                    ..result
                }),
            );
            assert!(!visible(state.open_client));
            assert!(!state.should_launch());
            destroy_fixture(parent, old_proc);
        }
    }

    #[test]
    fn round2_driver_preparation_failure_uses_retry_page() {
        unsafe {
            let (parent, old_proc) = create_fixture_parent(352, 392);
            let mut state = fixture_state(parent, false, 96);
            let result = InstallResult {
                ok: true,
                install_dir: r"C:\synthetic\TideLink".into(),
                version: env!("CARGO_PKG_VERSION").into(),
                driver: "download-failed".into(),
                need_reboot: false,
                launch: false,
                message: "TideLink 已安装，驱动准备失败".into(),
            };
            let decoded = serde_json::from_str(&serde_json::to_string(&result).unwrap()).unwrap();
            setup_window::finish(parent, &mut state, Ok(decoded));
            assert_eq!(state.page, Page::RetryDriver);
            assert_eq!(ui::edit_text(state.primary), "重试驱动");
            assert!(!state.should_launch());
            setup_window::finish(
                parent,
                &mut state,
                Ok(InstallResult {
                    driver: "installed".into(),
                    launch: true,
                    ..result
                }),
            );
            assert_eq!(state.page, Page::Ready);
            assert!(state.should_launch());
            destroy_fixture(parent, old_proc);
        }
    }

    #[test]
    fn invalid_path_clears_when_corrected_and_long_paths_survive_editing() {
        unsafe {
            let (parent, old_proc) = create_fixture_parent(352, 392);
            let mut state = fixture_state(parent, false, 96);
            state.message = "请输入安装目录。".into();
            let path = r"D:\校园网络\Long directory name\Windows x64\客户端\drcom4scutGUI";
            let _ = SetWindowTextW(state.path, PCWSTR(wide(path).as_ptr()));
            assert!(state.message.is_empty());
            assert_eq!(ui::edit_text(state.path), path);
            destroy_fixture(parent, old_proc);
        }
    }

    #[test]
    fn compact_layout_and_actions_follow_the_current_page() {
        unsafe {
            for dpi in [96, 120, 144, 168, 192, 216, 240, 264, 288] {
                let (w, h) = (scale(352, dpi), scale(392, dpi));
                let (parent, old_proc) = create_fixture_parent(w, h);
                let mut state = fixture_state(parent, false, dpi);
                let mut bounds = RECT::default();
                GetWindowRect(parent, &mut bounds).unwrap();
                for page in [
                    Page::Configure,
                    Page::Running,
                    Page::Cancelling,
                    Page::Failed,
                    Page::Reboot,
                    Page::RetryDriver,
                    Page::Ready,
                    Page::Configure,
                ] {
                    setup_window::show_page(parent, &mut state, page);
                    assert_eq!(visible(state.path), page == Page::Configure);
                    assert_eq!(visible(state.desktop), page == Page::Configure);
                    if page != Page::Ready {
                        assert!(!visible(state.open_client));
                        assert!(!state.should_launch());
                    }
                    assert_eq!(visible(state.primary), !page.busy());
                    assert_eq!(visible(state.secondary), page.busy());
                    let mut placed: Vec<RECT> = Vec::new();
                    for child in state.children() {
                        if !visible(child) {
                            continue;
                        }
                        let mut r = RECT::default();
                        GetWindowRect(child, &mut r).unwrap();
                        assert!(
                            r.left >= bounds.left
                                && r.right <= bounds.right
                                && r.top >= bounds.top
                                && r.bottom <= bounds.bottom
                                && r.right > r.left
                                && r.bottom > r.top,
                            "{dpi} dpi: {r:?}"
                        );
                        assert!(
                            placed.iter().all(|p| r.left >= p.right
                                || r.right <= p.left
                                || r.top >= p.bottom
                                || r.bottom <= p.top),
                            "{dpi} dpi: overlapping controls {r:?}"
                        );
                        placed.push(r);
                    }
                }
                destroy_fixture(parent, old_proc);
            }
        }
    }

    #[test]
    #[ignore = "explicit offscreen setup snapshot rendering and PNG artifacts"]
    fn render_compact_setup_snapshots() {
        unsafe {
            let out_dir = PathBuf::from(
                std::env::var_os("DRCOM_UI_ARTIFACT_DIR").expect("set artifact directory"),
            );
            std::fs::create_dir_all(&out_dir).unwrap();
            for (mode, dark) in [("light", false), ("dark", true)] {
                for dpi in [96, 120, 144, 192, 288] {
                    let w = scale(352, dpi);
                    let h = scale(392, dpi);
                    let (parent, old_proc) = create_fixture_parent(w, h);
                    let mut state = fixture_state(parent, dark, dpi);
                    let save = |s: &mut setup_window::State, name: &str| {
                        let canvas = TestCanvas::new(w, h);
                        print_children(&canvas, parent, s);
                        let path = out_dir.join(format!("setup-{mode}-{dpi}dpi-{name}.png"));
                        canvas.save_png(&path);
                        golden_review(&path);
                    };
                    save(&mut state, "configure");
                    state.driver_text = setup_window::DRIVER_REQUIRED.into();
                    let _ = SendMessageW(state.desktop, BM_CLICK, None, None);
                    save(&mut state, "configure-driver");
                    let path =
                        wide(r"D:\校园网络\Long directory name\Windows x64\客户端\drcom4scutGUI");
                    let _ = SetWindowTextW(state.path, PCWSTR(path.as_ptr()));
                    save(&mut state, "configure-long-path");
                    state.message = "安装位置不可写，请选择其他文件夹。".into();
                    save(&mut state, "configure-error");

                    setup_window::show_page(parent, &mut state, Page::Running);
                    state.percent = 45;
                    state.message = "正在解压并写入客户端文件…".into();
                    save(&mut state, "running");
                    setup_window::show_page(parent, &mut state, Page::Cancelling);
                    state.message = "已请求取消，正在等待当前步骤结束。若 Npcap 官方窗口已打开，请在该窗口取消或完成安装。".into();
                    save(&mut state, "cancelling");

                    for (name, page, driver, message, action) in [
                        (
                            "success",
                            Page::Ready,
                            "available",
                            "已检测到兼容驱动，无需重复安装。",
                            "完成",
                        ),
                        (
                            "driver-retry",
                            Page::RetryDriver,
                            "missing",
                            "应用文件已写入，但 Npcap 驱动安装未完成。请点击重试。",
                            "重试驱动",
                        ),
                        (
                            "reboot",
                            Page::Reboot,
                            "need_reboot",
                            "驱动配置已更新，需要重启系统后生效。",
                            "完成",
                        ),
                        (
                            "failed",
                            Page::Failed,
                            "missing",
                            "用户取消了管理员授权或安装过程中止。",
                            "返回设置",
                        ),
                    ] {
                        let result = InstallResult {
                            ok: page != Page::Failed,
                            install_dir: InstallOptions::default()
                                .install_dir
                                .to_string_lossy()
                                .into_owned(),
                            version: env!("CARGO_PKG_VERSION").into(),
                            need_reboot: page == Page::Reboot,
                            launch: page == Page::Ready,
                            message: message.into(),
                            driver: driver.into(),
                        };
                        setup_window::finish(parent, &mut state, Ok(result));
                        assert_eq!(state.page, page);
                        assert_eq!(visible(state.open_client), page == Page::Ready);
                        assert_eq!(state.should_launch(), page == Page::Ready);
                        assert_eq!(ui::edit_text(state.primary), action);
                        save(&mut state, &format!("finished-{name}"));
                        if page == Page::Ready {
                            let _ = SendMessageW(state.open_client, BM_CLICK, None, None);
                            assert!(!state.should_launch());
                            save(&mut state, "finished-no-launch");
                        }
                    }
                    destroy_fixture(parent, old_proc);
                }
            }
        }
    }
}
