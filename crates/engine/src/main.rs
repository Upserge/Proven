//! The background process. A window starts it; it has no window or console of its own.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::process::ExitCode;
use std::time::Duration;

/// How long it stays when no window is open and no thread is running.
const IDLE: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    // The window is installed next to this program.
    let windows = proven_link::program_folder(std::process::id()).ok();
    match (proven_link::home(), windows) {
        (Some(home), windows @ Some(_)) if proven_engine::serve(&home, IDLE, windows.clone()).is_ok() => {
            ExitCode::SUCCESS
        }
        // A window that finds nobody answering says so. There is nowhere to show anything here.
        _ => ExitCode::FAILURE,
    }
}
