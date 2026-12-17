//! Non-elevated native preview for UI verification and measurements.
//! It never initializes a real connection, reads settings, registers a tray
//! icon, writes startup tasks, or acquires the production single-instance lock.
//!
//! Preview flags:
//!   --ui-preview (required for safety)
//!   --preview-state=offline|first|connecting|online|waiting|degraded|error|settings
//!   --preview-dark / --preview-light / --preview-theme=dark|light|system
//!   --preview-dpi=96..288
//!   --preview-silent        (start controller with no visible window)
//!   --preview-no-tray       (simulate tray registration failure)
//!   --preview-slow-adapters (append synthetic adapters after 350 ms)

fn main() {
    if !std::env::args().any(|arg| arg == "--ui-preview") {
        eprintln!(
            "ui_preview only runs with --ui-preview (simulation mode, no real authentication)."
        );
        std::process::exit(2);
    }
    drcom4scut_gui::ui::compact::run_preview();
}
