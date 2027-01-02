//! Looks for a newer version now and then, and installs it while the window is used. Nothing happens in a copy
//! that was not installed.
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
#[cfg(windows)]
use std::sync::atomic::Ordering;

pub use proven_window::updates::Stage;

/// The person turned automatic updates off in this window. Counts even if that could not be saved.
pub static MANUAL: AtomicBool = AtomicBool::new(false);

/// Where releases are. Set while building, for the test of the installer only.
#[cfg(windows)]
const FROM: &str = match option_env!("PROVEN_UPDATES_FROM") {
    Some(from) => from,
    None => "https://github.com/Upserge/Proven/releases/latest/download/",
};

/// The name of this program.
pub const WINDOW: &str = if cfg!(windows) { "proven-window.exe" } else { "proven-window" };

/// Was another copy installed in this folder since this program started? It can also be an older one.
pub fn replaced(programs: &Path) -> bool {
    proven_update::installed(programs).is_some_and(|v| v != proven_update::Version::running())
        || (programs.join(WINDOW).exists() && proven_link::uninstalled(std::process::id()))
}

pub fn programs() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_owned())
}

/// Starts looking, if this copy was installed. What is sent to the result makes it look at once.
#[cfg(windows)]
pub fn begin(tell: impl Fn(Stage) + Send + 'static) -> Option<std::sync::mpsc::Sender<()>> {
    use proven_link::home;
    use proven_window::prefs::Prefs;
    use std::sync::mpsc::{channel, RecvTimeoutError};
    use std::time::Duration;
    let programs = programs()?;
    proven_update::installed(&programs)?;
    let (ask, asked) = channel();
    let look = move || {
        // After the window has opened, and then once a day.
        let mut wait = Duration::from_secs(3);
        let mut now = false;
        loop {
            now |= match asked.recv_timeout(wait) {
                Ok(()) => true,
                Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            // What was renamed may only have ended by now.
            proven_update::tidy(&programs);
            wait = Duration::from_secs(24 * 60 * 60);
            let Some(home) = home() else { continue };
            let may = || now || (!MANUAL.load(Ordering::Relaxed) && Prefs::may_update(&home));
            if may() {
                // One that is installed already is still offered meanwhile.
                let offered = replaced(&programs);
                let tell_more = |stage| {
                    if !offered {
                        tell(stage);
                    }
                };
                tell_more(Stage::Looking);
                let found = |v: proven_update::Version| tell_more(Stage::Installing(v.to_string()));
                let result = proven_update::update(
                    &proven_update::This,
                    FROM,
                    &programs,
                    &home.join("update"),
                    &found,
                    &may,
                );
                tell(match (proven_update::installed(&programs), result) {
                    // Also when another window did it, or when a look for an even newer one failed.
                    (Some(v), _) if replaced(&programs) => Stage::Ready(v.to_string()),
                    // It still says that it is looking.
                    (_, Ok(proven_update::Outcome::Busy)) => {
                        wait = Duration::from_secs(5);
                        continue;
                    }
                    (_, Ok(proven_update::Outcome::Refused)) => Stage::Quiet,
                    (_, Ok(_)) => Stage::Newest,
                    (_, Err(why)) => Stage::Failed(why),
                });
                now = false;
            } else {
                // The person turned it off, maybe while this waited for another window.
                tell(match proven_update::installed(&programs) {
                    Some(v) if replaced(&programs) => Stage::Ready(v.to_string()),
                    _ => Stage::Quiet,
                });
            }
        }
    };
    std::thread::Builder::new().name("updates".into()).spawn(look).ok()?;
    Some(ask)
}

/// Only Windows has an installer.
#[cfg(not(windows))]
pub fn begin(_tell: impl Fn(Stage) + Send + 'static) -> Option<std::sync::mpsc::Sender<()>> {
    None
}
