//! Replaces an installed copy of the app with a newer one, while it runs.
//!
//! The installer renames the programs that are running, so nothing has to stop for it. The next window that
//! opens is the new one.
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(windows)]
pub use system::{mark_open, This};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::path::Path;

/// Written next to the programs by the installer, after everything else. A copy without it was not installed,
/// and is never updated.
const INSTALLED: &str = "installed-version.txt";
/// What a release has: this file, and the installer that it is about.
const NEWS: &str = "update.json";
const SETUP: &str = "Proven-Setup.exe";
/// What Windows says about a file that someone else holds.
const IN_USE: i32 = 32;
/// The longest `update.json` and installer.
const MOST_NEWS: u64 = 1 << 16;
const MOST_SETUP: u64 = 256 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// Three numbers, such as `1.20.3`. Nothing else is a version of this app.
    pub fn read(s: &str) -> Option<Self> {
        let mut parts = s.split('.').map(|p| {
            let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        });
        let v = Self([parts.next()??, parts.next()??, parts.next()??]);
        parts.next().is_none().then_some(v)
    }

    /// Of this program.
    pub fn running() -> Self {
        Self::read(proven_link::APP).unwrap_or(Self([0; 3]))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// The version in this folder now, which can be newer than the one that runs. `None` if it was not installed.
pub fn installed(programs: &Path) -> Option<Version> {
    Version::read(std::fs::read_to_string(programs.join(INSTALLED)).ok()?.trim())
}

#[derive(Deserialize)]
struct News {
    version: String,
    size: u64,
    /// Of the installer, in hexadecimal.
    sha256: String,
}

/// What an update needs from the computer.
pub trait System {
    /// Writes what is at this address into `to`. An error if it is longer than `most`.
    fn get(&self, url: &str, most: u64, to: &mut dyn Write) -> Result<(), String>;
    /// Runs an installer to its end, for the programs in this folder.
    fn run(&self, setup: &Path, programs: &Path) -> Result<(), String>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Installed(Version),
    /// There is nothing newer.
    Newest,
    /// The person does not want it any more.
    Refused,
    /// Another window is at it. Look again soon.
    Busy,
}

/// Installs the newest release from the address `from` if it is newer than what is in the folder `programs`.
/// `may` is asked after the download, because the person can change their mind. `found` is told before the download.
/// `own` is a folder for its files, where only one update runs at a time.
pub fn update(
    system: &dyn System,
    from: &str,
    programs: &Path,
    own: &Path,
    found: &dyn Fn(Version),
    may: &dyn Fn() -> bool,
) -> Result<Outcome, String> {
    let Some(have) = installed(programs) else { return Ok(Outcome::Newest) };
    let text = |e: io::Error| e.to_string();
    std::fs::create_dir_all(own).map_err(text)?;
    let lock =
        OpenOptions::new().write(true).create(true).truncate(false).open(own.join("lock")).map_err(text)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Outcome::Busy),
        Err(TryLockError::Error(e)) => return Err(text(e)),
    }

    let mut news = Vec::new();
    system.get(&format!("{from}{NEWS}"), MOST_NEWS, &mut news)?;
    let news: News =
        serde_json::from_slice(&news).map_err(|_| "The answer about the newest version makes no sense.")?;
    let version = Version::read(&news.version).ok_or("The newest version has no proper number.")?;
    if version <= have {
        return Ok(Outcome::Newest);
    }
    if news.size > MOST_SETUP {
        return Err("The installer is too large.".into());
    }
    found(version);

    let (setup, part) = (own.join(SETUP), own.join("download"));
    let result = (|| {
        // The installer can still run for a window that has closed meanwhile.
        match OpenOptions::new().write(true).open(&setup) {
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(IN_USE) => return Ok(Outcome::Busy),
            _ => {}
        }
        // Under another name, because an installer that was cut off runs again when the person signs in.
        let mut file = File::create(&part).map_err(text)?;
        system.get(&format!("{from}{SETUP}"), news.size, &mut file)?;
        drop(file);
        let right = |file: &Path| {
            // Kept open until the installer is done, so that nobody can put another one in its place.
            let checked = hold(file).map_err(text)?;
            if same(&checked, &news).map_err(text)? {
                Ok(checked)
            } else {
                Err("The download is damaged or not the one that was announced.".to_owned())
            }
        };
        drop(right(&part)?);
        if !may() {
            return Ok(Outcome::Refused);
        }
        std::fs::rename(&part, &setup).map_err(text)?;
        let checked = right(&setup)?;
        system.run(&setup, programs)?;
        drop(checked);
        if installed(programs) == Some(version) {
            let _ = std::fs::remove_file(&setup);
            Ok(Outcome::Installed(version))
        } else {
            Err("The installer ended without installing it.".into())
        }
    })();
    // The next download replaces it if this fails.
    let _ = std::fs::remove_file(&part);
    result
}

/// Opens a file so that others can read and run it, but not change, rename or delete it.
fn hold(file: &Path) -> io::Result<File> {
    let mut how = OpenOptions::new();
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(
        &mut how,
        windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ,
    );
    how.read(true).open(file)
}

fn same(mut file: &File, news: &News) -> io::Result<bool> {
    let (mut hash, mut size, mut room) = (Sha256::new(), 0, vec![0; 1 << 16]);
    loop {
        let n = file.read(&mut room)?;
        if n == 0 {
            break;
        }
        hash.update(&room[..n]);
        size += n as u64;
    }
    let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(size == news.size && hash.eq_ignore_ascii_case(&news.sha256))
}

/// Deletes the earlier programs that an update renamed. Those that still run stay until the next time.
pub fn tidy(programs: &Path) {
    let files: Vec<_> =
        std::fs::read_dir(programs).into_iter().flatten().flatten().map(|f| f.path()).collect();
    let any = |end: &str| files.iter().any(|f| f.extension().is_some_and(|e| e == end));
    // An installer is at work, and may have to put the earlier ones back.
    if installed(programs).is_none() || any("new") {
        return;
    }
    for old in files.iter().filter(|f| f.extension().is_some_and(|e| e == "old")) {
        let _ = std::fs::remove_file(old);
    }
}
