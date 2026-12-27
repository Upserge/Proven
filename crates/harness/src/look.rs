//! What the person sees before trusting a folder: where it is, which `claude` would run and what the
//! folder would make it do.
use crate::{locate, text, trust};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub folder: PathBuf,
    pub program: PathBuf,
    /// Plain descriptions, safe to show. Empty when the folder's own settings start nothing.
    pub findings: Vec<String>,
}

/// `program` is looked for on the search path when it is not given.
pub fn look(folder: &Path, program: Option<&Path>, path: &OsStr) -> Result<Look, String> {
    let folder = locate::folder(folder).map_err(|e| format!("Folder: {e}"))?;
    let program = program
        .map(Path::to_path_buf)
        .or_else(|| locate::on_path(path))
        .ok_or("claude was not found. Give the full path of the program.")?;
    let program = locate::check(&program, &folder).map_err(|p| match p {
        locate::Problem::NotFound => "That claude program does not exist.".to_string(),
        locate::Problem::InsideProject(p) => {
            format!("Refusing to run {}: it is inside the project folder.", text::path(&p))
        }
    })?;
    // The same form as `folder`, so that the two can be compared.
    let home = std::env::home_dir().and_then(|h| locate::folder(&h).ok());
    let mut findings = trust::scan(&folder, home.as_deref());
    findings.extend(locate::inside(path, &folder).iter().map(|d| {
        format!("Claude will use programs from {}, because it is on your search path (PATH)", text::path(d))
    }));
    Ok(Look { folder, program, findings })
}
