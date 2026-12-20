//! Compact 352 × 392 DIP Win32 client.
//!
//! A hidden top-level controller owns the single-instance endpoints, settings,
//! tray, authentication session, health monitor and reconnect policy for the whole
//! lifetime of the process. The visible window and every GDI/GDI+ resource are
//! created on demand by `window.rs` and destroyed when the user closes the
//! window to the tray or exits. With no visible window the process owns no
//! fonts, bitmaps, device contexts, animation timers or GDI+ graphics objects.

mod assets;
mod controller;
mod dropdown;
mod paint;
pub(crate) mod window;
pub(super) use controller::tray_stopping;

pub use paint::setup;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, TranslateMessage, MSG, WM_APP,
};

pub const WM_APP_OPEN: u32 = WM_APP + 10;
pub const WM_APP_CONNECT: u32 = WM_APP + 11;
pub const WM_APP_DISCONNECT: u32 = WM_APP + 12;
pub const WM_APP_EXIT: u32 = WM_APP + 13;
pub const WM_APP_FIELD_LEAVE: u32 = WM_APP + 14;
pub(crate) const WM_MOUSELEAVE_LOCAL: u32 = 0x02A3;
pub const WM_APP_LAYOUT: u32 = WM_APP + 15;
pub const WM_APP_FOCUS_NEXT: u32 = WM_APP + 16;
pub const WM_APP_STATE: u32 = WM_APP + 17;
pub const WM_APP_UI_PREVIEW: u32 = WM_APP + 18;
/// Preview-only state injection and UI automation message.
pub const WM_APP_PREVIEW: u32 = WM_APP + 30;

// Simulated connection states accepted by WM_APP_PREVIEW in preview mode.
pub const PREVIEW_STATE_OFFLINE: usize = 0;
pub const PREVIEW_STATE_FIRST_USE: usize = 1;
pub const PREVIEW_STATE_CONNECTING: usize = 2;
pub const PREVIEW_STATE_ONLINE: usize = 3;
pub const PREVIEW_STATE_WAITING: usize = 4;
pub const PREVIEW_STATE_DEGRADED: usize = 5;
pub const PREVIEW_STATE_ERROR: usize = 6;

// UI commands forwarded from WM_APP_PREVIEW to the preview window.
pub const PREVIEW_CMD_OPEN_SETTINGS: usize = 10;
pub const PREVIEW_CMD_CLOSE_SETTINGS: usize = 11;
pub const PREVIEW_CMD_MENU_AUTOCLOSE: usize = 12;
pub const PREVIEW_CMD_THEME_DARK: usize = 13;
pub const PREVIEW_CMD_THEME_LIGHT: usize = 14;
pub const PREVIEW_CMD_THEME_SYSTEM: usize = 15;
pub const PREVIEW_CMD_CLEAR_FIELDS: usize = 16;
pub const PREVIEW_CMD_FOCUS_USER: usize = 17;
pub const PREVIEW_CMD_FOCUS_PASS: usize = 18;
pub const PREVIEW_CMD_TOGGLE_EYE: usize = 19;
pub const PREVIEW_CMD_ACTION: usize = 20;
pub const PREVIEW_CMD_DISCONNECT: usize = 21;
pub const PREVIEW_CMD_TOGGLE_SETTING: usize = 100;
/// Preview-only: re-layout as if the monitor DPI changed to `arg`.
pub const PREVIEW_CMD_SET_DPI: usize = 201;
/// Preview-only: select adapter slot `arg` (0 = automatic, 1.. = list entries).
pub const PREVIEW_CMD_SET_ADAPTER: usize = 202;
/// Copies a compact, non-secret diagnostic state string into the window title
/// so automated preview tests can assert state without reading pixels.
pub const PREVIEW_CMD_QUERY: usize = 200;
/// Controller-only fault injection. Not accepted by the production GUI.
const PREVIEW_RETRY_SESSION: usize = 7;
const PREVIEW_TRAY_UNAVAILABLE: usize = 8;
const PREVIEW_BLOCK_CONNECT: usize = 9;

/// Handle to the hidden controller window. The controller state is owned by
/// the window (`GWLP_USERDATA`) and is valid until the window is destroyed.
pub struct Controller(HWND);

impl Controller {
    pub fn hwnd(&self) -> HWND {
        self.0
    }
}

pub fn create_controller() -> Option<Controller> {
    unsafe { controller::create(false).map(Controller) }
}

pub fn create_preview_controller() -> Option<Controller> {
    unsafe { controller::create(true).map(Controller) }
}

/// Standard Win32 event loop. It ends only when the controller window posts
/// WM_QUIT; destroying a visible main window never exits this loop.
pub fn run(Controller(hwnd): Controller) {
    let _ = hwnd;
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Entry point for the non-elevated preview executable.
pub fn run_preview() {
    if let Some(controller) = create_preview_controller() {
        run(controller);
    }
}
