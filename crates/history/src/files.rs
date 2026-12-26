//! Copying and removing files without ever leaving a half-written one in place of a good one.
use crate::{at, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// What is in a folder. A folder that does not exist, or is not a folder, has nothing in it.
pub fn list(folder: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(folder) {
        Ok(e) => e,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => return Ok(vec![]),
        // Windows has another answer for a file where a folder was expected.
        Err(_) if folder.is_file() => return Ok(vec![]),
        Err(e) => return Err(at(folder)(e)),
    };
    entries.map(|e| e.map(|e| e.path()).map_err(at(folder))).collect()
}

pub fn changed(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// Makes a folder that only this person can open. On Windows, folders inside the person's profile
/// already are.
pub fn private_folder(p: &Path) -> Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p).map_err(at(p))
}

/// Writes next to `to` first and then swaps it in, so `to` is always complete.
pub fn replace(to: &Path, from: &mut dyn Read) -> Result<File> {
    let mut name = to.file_name().unwrap_or_default().to_owned();
    name.push(".partial");
    let partial = to.with_file_name(name);
    let mut o = OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut write = || {
        let mut f = o.open(&partial)?;
        std::io::copy(from, &mut f)?;
        f.sync_all()?;
        fs::rename(&partial, to)?;
        Ok(f)
    };
    let done: std::io::Result<File> = write();
    if done.is_err() {
        let _ = fs::remove_file(&partial);
    }
    done.map_err(at(to))
}

/// Copies one file, unless the copy already matches or is newer.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    let mut f = File::open(from).map_err(at(from))?;
    let m = f.metadata().map_err(at(from))?;
    let when = m.modified().map_err(at(from))?;
    if let Ok(old) = fs::metadata(to) {
        let same = old.modified().is_ok_and(|t| t > when || (t == when && old.len() == m.len()));
        if same || m.len() == 0 {
            return Ok(());
        }
    }
    // The time is what tells later whether the original has changed since.
    replace(to, &mut f)?.set_modified(when).map_err(at(to))
}

/// Copies a folder and everything in it. Links are skipped: they could lead anywhere.
pub fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    for p in list(from)? {
        let Some(name) = p.file_name() else { continue };
        let kind = fs::symlink_metadata(&p).map_err(at(&p))?.file_type();
        if kind.is_dir() {
            copy_folder(&p, &to.join(name))?;
        } else if kind.is_file() {
            private_folder(to)?;
            copy(&p, &to.join(name))?;
        }
    }
    Ok(())
}

/// Removes a file, a link (not what it leads to) or a folder. Already gone is fine.
pub fn remove(p: &Path) -> Result<()> {
    let gone = |e: &std::io::Error| e.kind() == ErrorKind::NotFound;
    let result = match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if !gone(&e) => Err(at(p)(e)),
        _ => Ok(()),
    }
}
