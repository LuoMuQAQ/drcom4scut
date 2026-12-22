//! 安装器/卸载器共用的简洁原生窗口。

use std::path::PathBuf;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetWindowTextW, LoadCursorW, LoadIconW, MessageBoxW, RegisterClassW,
    SendMessageW, SetWindowTextW, CS_HREDRAW, CS_VREDRAW, HMENU, IDC_ARROW, MB_ICONWARNING, MB_OK,
    MB_OKCANCEL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT, WNDCLASSW, WS_CHILD, WS_CLIPCHILDREN,
    WS_EX_APPWINDOW, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};

use crate::ui::compact::setup::{self, Button, Renderer};
use crate::ui::winutil::{self, wide};

pub const ID_PATH: isize = 2001;
pub const ID_BROWSE: isize = 2002;
pub const ID_OK: isize = 2003;
pub const ID_CANCEL: isize = 2004;
pub const ID_DESKTOP: isize = 2005;
pub const ID_NPCAP: isize = 2007;
pub const ID_LAUNCH: isize = 2008;

pub fn confirm(hwnd: HWND, title: &str, text: &str) -> bool {
    let t = wide(title);
    let b = wide(text);
    unsafe {
        MessageBoxW(
            Some(hwnd),
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OKCANCEL | MB_ICONWARNING,
        )
        .0 == 1
    }
}

pub fn alert(hwnd: HWND, title: &str, text: &str) {
    let t = wide(title);
    let b = wide(text);
    unsafe {
        let _ = MessageBoxW(
            Some(hwnd),
            PCWSTR(b.as_ptr()),
            PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONWARNING,
        );
    }
}

pub fn pick_directory(owner: HWND, current: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName,
        FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };
    unsafe {
        struct ComGuard;
        impl Drop for ComGuard {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _com = ComGuard;
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let _ = dlg.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let current_path = PathBuf::from(current);
        if let Some(existing) = current_path.ancestors().find(|p| p.is_dir()) {
            let path = wide(&existing.to_string_lossy());
            if let Ok(item) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
            {
                let _ = dlg.SetFolder(&item);
            }
        }
        let _ = dlg.SetTitle(w!("选择 TideLink 安装文件夹"));
        if dlg.Show(Some(owner)).is_err() {
            return None;
        }
        let item = dlg.GetResult().ok()?;
        let psz = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = psz.to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(psz.0 as *const _));
        Some(PathBuf::from(s.ok()?))
    }
}

pub fn button(hwnd: HWND, id: isize, text: &str) -> HWND {
    let b = create_child_button(hwnd, id, 0, 0, 0, 0, text);
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::*;
        SetWindowLongPtrW(
            b,
            GWL_STYLE,
            (GetWindowLongPtrW(b, GWL_STYLE) & !15) | BS_OWNERDRAW as isize,
        );
        winutil::suppress_button_erase(b);
    }
    track_button_hover(b);
    b
}

/// # Safety
/// `d` must be the live WM_DRAWITEM data for a button owned by this window.
pub unsafe fn draw_button(
    renderer: &mut Renderer,
    d: &windows::Win32::UI::Controls::DRAWITEMSTRUCT,
    kind: Button,
) {
    use windows::Win32::UI::Controls::{ODS_DISABLED, ODS_FOCUS, ODS_NOFOCUSRECT, ODS_SELECTED};
    let hot = button_hot(d.hwndItem);
    let caption = edit_text(d.hwndItem);
    let state = d.itemState.0;
    winutil::paint_buffered(d.hDC, d.rcItem, |dc| {
        renderer.button(
            dc,
            d.rcItem,
            kind,
            &caption,
            hot,
            state & ODS_SELECTED.0 != 0,
            state & (ODS_FOCUS.0 | ODS_NOFOCUSRECT.0) == ODS_FOCUS.0,
            state & ODS_DISABLED.0 != 0,
        );
    });
}

pub fn create_child_button(
    parent: HWND,
    id: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut _)),
            None,
            None,
        )
        .unwrap_or_default();
        let t = wide(text);
        let _ = SetWindowTextW(hwnd, PCWSTR(t.as_ptr()));
        hwnd
    }
}

pub fn create_child_check(
    parent: HWND,
    id: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    on: bool,
) -> HWND {
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            PCWSTR::null(),
            WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | 0x0002 | 0x0003), // BS_AUTOCHECKBOX
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut _)),
            None,
            None,
        )
        .unwrap_or_default();
        let t = wide(text);
        let _ = SetWindowTextW(hwnd, PCWSTR(t.as_ptr()));
        track_button_hover(hwnd);
        if on {
            let _ = SendMessageW(hwnd, 0x00F1, Some(WPARAM(1)), Some(LPARAM(0)));
            // BM_SETCHECK
        }
        hwnd
    }
}

/// Redraw only on entry and exit, even when the child covers the parent.
pub fn track_button_hover(hwnd: HWND) {
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(hover_proc), 32, 0);
    }
}

pub fn button_hot(hwnd: HWND) -> bool {
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, IsWindowVisible};
    unsafe {
        let mut pt = POINT::default();
        let mut r = RECT::default();
        IsWindowVisible(hwnd).as_bool()
            && GetCursorPos(&mut pt).is_ok()
            && GetWindowRect(hwnd, &mut r).is_ok()
            && windows::Win32::Graphics::Gdi::PtInRect(&r, pt).as_bool()
    }
}

unsafe extern "system" fn hover_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    tracking: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TRACKMOUSEEVENT, TRACKMOUSEEVENT_FLAGS,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::*;
    const WM_MOUSELEAVE: u32 = 0x02A3;
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(hover_proc), id);
    } else if (msg == WM_MOUSEMOVE && tracking == 0) || msg == WM_MOUSELEAVE {
        let mut next = 0;
        if msg == WM_MOUSEMOVE {
            let mut event = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TRACKMOUSEEVENT_FLAGS(2), // TME_LEAVE
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            next = TrackMouseEvent(&mut event).is_ok() as usize;
        }
        let _ = SetWindowSubclass(hwnd, Some(hover_proc), id, next);
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

/// Preserve automatic checkbox state, keyboard behavior and accessibility
/// while painting with the client's switch renderer.
pub fn theme_checkbox(hwnd: HWND, dark: bool, dpi: u32) {
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(
            hwnd,
            Some(switch_proc),
            31,
            ((dpi as usize) << 1) | dark as usize,
        );
        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(hwnd), None, false);
    }
}

unsafe extern "system" fn switch_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::*;
    if msg == WM_ERASEBKGND {
        return windows::Win32::Foundation::LRESULT(1);
    }
    if matches!(msg, WM_PAINT | WM_PRINT | WM_PRINTCLIENT) {
        let mut ps = PAINTSTRUCT::default();
        let dc = if msg == WM_PAINT {
            BeginPaint(hwnd, &mut ps)
        } else {
            HDC(wp.0 as *mut _)
        };
        let dpi = (data >> 1) as u32;
        let mut r = windows::Win32::Foundation::RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        winutil::paint_buffered(dc, r, |dc| {
            let font = HFONT(SendMessageW(hwnd, WM_GETFONT, None, None).0 as *mut _);
            let state = SendMessageW(hwnd, BM_GETSTATE, None, None).0;
            let focused = windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() == hwnd
                && SendMessageW(hwnd, WM_QUERYUISTATE, None, None).0 & 1 == 0;
            setup::paint_option(
                dc,
                r,
                dpi,
                data & 1 != 0,
                font,
                &edit_text(hwnd),
                is_checked(hwnd),
                button_hot(hwnd),
                state & 4 != 0,
                focused,
            );
        });
        if msg == WM_PAINT {
            let _ = EndPaint(hwnd, &ps);
        }
        return windows::Win32::Foundation::LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        let _ = RemoveWindowSubclass(hwnd, Some(switch_proc), 31);
    }
    let result = DefSubclassProc(hwnd, msg, wp, lp);
    if matches!(
        msg,
        WM_SETFOCUS
            | WM_KILLFOCUS
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
            | WM_KEYUP
            | WM_ENABLE
            | BM_SETCHECK
            | BM_CLICK
            | BM_SETSTATE
            | WM_UPDATEUISTATE
    ) {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
    result
}

pub fn is_checked(hwnd: HWND) -> bool {
    unsafe { SendMessageW(hwnd, 0x00F0, Some(WPARAM(0)), Some(LPARAM(0))).0 != 0 }
    // BM_GETCHECK
}

pub fn edit_text(hwnd: HWND) -> String {
    unsafe {
        let mut buf = [0u16; 1024];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

pub fn apply_font(hwnd: HWND, font: windows::Win32::Graphics::Gdi::HFONT) {
    unsafe {
        let _ = SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
}

/// 居中弹出无边框窗口，配色与主界面一致。
pub fn register_class(
    name: PCWSTR,
    wndproc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
) -> bool {
    // Icon resource ID 1 is embedded into every binary by build.rs (rc.exe / windres).
    let icon = unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(instance.into()), PCWSTR(1 as *const u16)).unwrap_or_default()
    };
    let wc = WNDCLASSW {
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: wndproc,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hIcon: icon,
        lpszClassName: name,
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) != 0 }
}

/// Ask DWM for anti-aliased rounded corners (Windows 11+; silently ignored
/// elsewhere, falling back to square corners). Same approach as the main
/// window; replaces the jagged SetWindowRgn hard clipping.
pub fn round_corners(hwnd: HWND) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: HWND,
            attr: u32,
            value: *const core::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    let pref: i32 = 2; // DWMWCP_ROUND
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, 33, (&pref as *const i32).cast(), 4);
    }
}

pub fn create_popup(
    class: PCWSTR,
    title: &str,
    wndproc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
) -> Option<HWND> {
    use windows::Win32::UI::WindowsAndMessaging::WS_MINIMIZEBOX;
    let _ = register_class(class, wndproc);
    let (_, r) = setup::initial_placement();
    let t = wide(title);
    unsafe {
        CreateWindowExW(
            WS_EX_APPWINDOW,
            class,
            PCWSTR(t.as_ptr()),
            WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | WS_VISIBLE,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            None,
            None,
        )
        .ok()
    }
}
