//! The background process. A window starts it; it has no window or console of its own.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::process::ExitCode;
use std::time::Duration;

/// How long it stays when no window is open and no thread is running.
const IDLE: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    match proven_link::home().map(|home| proven_engine::serve(&home, IDLE)) {
        Some(Ok(())) => ExitCode::SUCCESS,
        // A window that finds nobody answering says so. There is nowhere to show anything here.
        Some(Err(_)) | None => ExitCode::FAILURE,
    }
}
