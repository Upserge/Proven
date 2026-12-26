//! Copying and removing files without ever leaving a half-written one in place of a good one.
use crate::{at, Result};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek};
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

/// A complete file next to the one it will take the place of. Nothing changes until `finish`.
pub struct Partial<'a> {
    path: PathBuf,
    to: &'a Path,
}

impl<'a> Partial<'a> {
    pub fn write(to: &'a Path, from: &mut dyn Read, time: Option<SystemTime>) -> Result<Self> {
        let mut name = to.file_name().unwrap_or_default().to_owned();
        name.push(".partial");
        let new = Self { path: to.with_file_name(name), to };
        let mut o = OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut write = || {
            let mut f = o.open(&new.path)?;
            std::io::copy(from, &mut f)?;
            time.map_or(Ok(()), |t| f.set_modified(t))?;
            f.sync_all()
        };
        write().map_err(at(to))?;
        Ok(new)
    }

    pub fn finish(self) -> Result<()> {
        fs::rename(&self.path, self.to).map_err(at(self.to))
    }
}

impl Drop for Partial<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path); // Already gone after `finish`.
    }
}

fn begins_with(f: &mut File, start: &Path) -> Result<bool> {
    let mut start_file = File::open(start).map_err(at(start))?;
    let (mut a, mut b) = (vec![0; 1 << 16], vec![0; 1 << 16]);
    loop {
        let n = start_file.read(&mut a).map_err(at(start))?;
        if n == 0 {
            return Ok(true);
        }
        f.read_exact(&mut b[..n]).map_err(at(start))?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

/// Copies one file, unless the copy already matches or is newer.
pub fn copy(from: &Path, to: &Path) -> Result<()> {
    let mut f = File::open(from).map_err(at(from))?;
    let m = f.metadata().map_err(at(from))?;
    let when = m.modified().map_err(at(from))?;
    if let Ok(old) = fs::metadata(to) {
        let time = old.modified().map_err(at(to))?;
        let same = time == when && old.len() == m.len();
        // When the clock was wrong, a longer file that begins with the whole copy is still the newer one.
        let older = time > when && !(m.len() > old.len() && begins_with(&mut f, to)?);
        let part = m.len() < old.len() && begins_with(&mut File::open(to).map_err(at(to))?, from)?;
        if same || older || part {
            return Ok(());
        }
        f.rewind().map_err(at(from))?;
    }
    // The time is what tells later whether the original has changed since.
    Partial::write(to, &mut f, Some(when))?.finish()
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
        // Windows treats a link to a folder as a folder.
        Ok(_) => fs::remove_file(p).or_else(|e| fs::remove_dir(p).map_err(|_| e)),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if !gone(&e) => Err(at(p)(e)),
        _ => Ok(()),
    }
}
