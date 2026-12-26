//! Private files.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Windows gives new folders in the person's own app data to that person only.
pub fn private_folder(at: &Path) -> io::Result<()> {
    std::fs::create_dir_all(at)?;
    #[cfg(unix)]
    std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

pub fn private_file(options: &mut OpenOptions, at: &Path) -> io::Result<File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    options.open(at)
}

/// What the person has decided, kept for the next time the background process starts.
#[derive(Default, Serialize, Deserialize)]
pub struct Decisions {
    /// "Stop everything" is in force.
    pub stopped: bool,
    pub trusted: BTreeMap<String, Trusted>,
}

/// What the person was shown when they trusted a folder.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Trusted {
    pub program: String,
    pub findings: Vec<String>,
}

fn decisions(home: &Path) -> PathBuf {
    home.join("decisions.json")
}

impl Decisions {
    /// If the file cannot be used, nothing is trusted.
    pub fn load(home: &Path) -> Result<Self, String> {
        match std::fs::read(decisions(home)) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes a new file and then puts it in place, so that a crash leaves the old or the new one.
    pub fn save(&self, home: &Path) -> io::Result<()> {
        let new = home.join("decisions.new");
        let mut f = private_file(OpenOptions::new().write(true).create(true).truncate(true), &new)?;
        f.write_all(&serde_json::to_vec_pretty(self)?)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(new, decisions(home))
    }
}
