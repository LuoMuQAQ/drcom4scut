//! Standalone CLI. The Windows GUI links the library directly, without CLI parsing.
use drcom4scut::{SessionManager, SessionOutcome, cli_settings};

fn main() -> std::process::ExitCode {
    let (settings, debug) = match cli_settings() {
        Ok(settings) => settings,
        Err(message) => {
            eprintln!("{message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let mut manager = SessionManager::default();
    if manager.start_cli(settings, debug).is_err() {
        return std::process::ExitCode::FAILURE;
    }
    loop {
        if let Some(outcome) = manager.reap() {
            return if outcome == SessionOutcome::Stopped {
                std::process::ExitCode::SUCCESS
            } else {
                eprintln!("Authentication session ended: {outcome:?}");
                std::process::ExitCode::FAILURE
            };
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
