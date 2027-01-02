//! The background process. A window starts it; it has no window or console of its own. With `--stop` it ends
//! the one that runs instead, for the uninstaller. With `--environment` it only says what it was told.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::process::ExitCode;
use std::time::Duration;

/// How long it stays when no window is open and no thread is running.
const IDLE: Duration = Duration::from_secs(30);

fn main() -> ExitCode {
    #[cfg(unix)]
    if std::env::args_os().nth(1).is_some_and(|a| a == proven_link::shell::TELL) {
        let told = proven_link::shell::tell(std::io::stdout());
        return if told { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    // The window is installed next to this program.
    let windows = proven_link::program_folder(std::process::id()).ok();
    if std::env::args_os().nth(1).is_some_and(|a| a == "--stop") {
        let stopped = proven_link::home()
            .zip(std::env::current_exe().ok())
            .map(|(h, me)| proven_link::make_way(&h, &me));
        return if matches!(stopped, Some(Ok(()))) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    match (proven_link::home(), windows) {
        (Some(home), windows @ Some(_)) if proven_engine::serve(&home, IDLE, windows.clone()).is_ok() => {
            ExitCode::SUCCESS
        }
        // A window that finds nobody answering says so. There is nowhere to show anything here.
        _ => ExitCode::FAILURE,
    }
}
