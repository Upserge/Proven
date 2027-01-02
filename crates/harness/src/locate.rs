//! Finding `claude` and refusing one that a project folder tries to supply.
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq)]
pub enum Problem {
    NotFound,
    /// The program sits inside the folder Claude works on, so that folder could replace it.
    InsideProject(PathBuf),
}

#[cfg(windows)]
const NAMES: &[&str] = &["claude.exe", "claude.cmd"];
#[cfg(not(windows))]
const NAMES: &[&str] = &["claude"];

/// Look through the search path. Relative entries are skipped: they depend on the current folder.
pub fn on_path(path: &std::ffi::OsStr) -> Option<PathBuf> {
    first(path, NAMES)
}

/// The `git` that a command in this folder runs, if the folder does not supply it.
pub fn git(path: &std::ffi::OsStr, folder: &Path) -> Option<PathBuf> {
    check(&first(path, if cfg!(windows) { &["git.exe"] } else { &["git"] })?, folder).ok()
}

fn first(path: &std::ffi::OsStr, names: &[&str]) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|d| d.is_absolute())
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

/// The real project folder, with every link followed once, so that the folder shown, checked and used
/// is the same one. Windows writes it with a `\\?\` start that cmd.exe and many tools cannot work in,
/// so that is removed when the shorter path still leads to the same folder.
pub fn folder(given: &Path) -> std::io::Result<PathBuf> {
    let real = given.canonicalize()?;
    if !real.is_dir() {
        return Err(std::io::Error::other("this is not a folder"));
    }
    let short = real.to_str().and_then(|s| {
        let s = s.strip_prefix(r"\\?\")?;
        Some(PathBuf::from(s.strip_prefix(r"UNC\").map_or(s.to_string(), |share| format!(r"\\{share}"))))
    });
    Ok(match short {
        Some(short) if short.canonicalize().is_ok_and(|p| p == real) => short,
        _ => real,
    })
}

/// Check a program before running it for `folder`. Both the given path and the file it really
/// points at must be outside the folder.
pub fn check(program: &Path, folder: &Path) -> Result<PathBuf, Problem> {
    let real = program.canonicalize().map_err(|_| Problem::NotFound)?;
    let folder = folder.canonicalize().map_err(|_| Problem::NotFound)?;
    let parent = program.parent().and_then(|p| p.canonicalize().ok());
    if !real.is_file() {
        return Err(Problem::NotFound);
    }
    if real.starts_with(&folder) || parent.is_none_or(|p| p.starts_with(&folder)) {
        return Err(Problem::InsideProject(real));
    }
    std::path::absolute(program).map_err(|_| Problem::NotFound)
}

/// The search path without relative entries, which are looked up in the project folder. `None` when
/// nothing is left, because an empty search path means "the current folder" on some systems.
pub fn safe_path(path: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    let kept: Vec<_> = std::env::split_paths(path).filter(|d| d.is_absolute()).collect();
    if kept.is_empty() {
        None
    } else {
        std::env::join_paths(kept).ok()
    }
}

/// Entries of the search path inside the project, such as an active Python environment. They keep
/// working, because the person set them up, but the person is told before trusting the folder.
pub fn inside(path: &std::ffi::OsStr, folder: &Path) -> Vec<PathBuf> {
    let Ok(folder) = folder.canonicalize() else { return Vec::new() };
    // A folder that does not exist yet could be made later, so its nearest real parent decides.
    let real = |d: &Path| d.ancestors().find_map(|a| a.canonicalize().ok());
    std::env::split_paths(path)
        .filter(|d| d.is_absolute() && real(d).is_none_or(|r| r.starts_with(&folder)))
        .collect()
}
