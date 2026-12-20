#![windows_subsystem = "windows"]

//! Entry point: single instance → hidden controller → on-demand main window.
//! The controller owns background initialization and authentication lifetime.

use drcom4scut_gui::platform;
use drcom4scut_gui::ui;
use windows::core::w;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

fn main() {
    let title = ui::winutil::wide(drcom4scut_gui::install::APP_DISPLAY_NAME);
    let autostart = platform::is_autostart_launch();
    let guard = match platform::acquire(platform::MUTEX_NAME) {
        Ok(g) => g,
        Err(platform::AlreadyRunning::InstanceRunning) => {
            if !autostart {
                let _ = platform::Guard::wake_other(platform::WAKE_EVENT_NAME);
            }
            return;
        }
        Err(platform::AlreadyRunning::Win32(e)) => {
            if !autostart {
                let text = format!("无法获取单实例锁：{e}");
                let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                unsafe {
                    let _ = MessageBoxW(
                        None,
                        windows::core::PCWSTR(wide.as_ptr()),
                        windows::core::PCWSTR(title.as_ptr()),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
            return;
        }
    };

    let Some(controller) = ui::compact::create_controller() else {
        if !autostart {
            unsafe {
                let _ = MessageBoxW(
                    None,
                    w!("无法创建后台控制器。"),
                    windows::core::PCWSTR(title.as_ptr()),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        return;
    };
    let hwnd_addr = controller.hwnd().0 as usize;
    guard.on_wake(move || unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let hwnd = HWND(hwnd_addr as *mut _);
        let _ = PostMessageW(Some(hwnd), ui::compact::WM_APP_OPEN, WPARAM(0), LPARAM(0));
    });
    let hwnd_exit = hwnd_addr;
    guard.on_exit(move || unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
        let hwnd = HWND(hwnd_exit as *mut _);
        let _ = PostMessageW(Some(hwnd), ui::compact::WM_APP_EXIT, WPARAM(0), LPARAM(0));
    });

    ui::compact::run(controller);
}
