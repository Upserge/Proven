//! Private files.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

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

pub fn load<T: Default + serde::de::DeserializeOwned>(at: &Path) -> Result<T, String> {
    match std::fs::read(at) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(T::default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Writes a new file and then puts it in place, so that a crash leaves the old or the new one.
pub fn save(what: &impl Serialize, at: &Path) -> io::Result<()> {
    let new = at.with_extension("new");
    let mut f = private_file(OpenOptions::new().write(true).create(true).truncate(true), &new)?;
    f.write_all(&serde_json::to_vec_pretty(what)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(new, at)
}

impl Decisions {
    pub fn load(home: &Path) -> Result<Self, String> {
        load(&home.join("decisions.json"))
    }

    pub fn save(&self, home: &Path) -> io::Result<()> {
        save(self, &home.join("decisions.json"))
    }
}

/// The number of each folder whose chats share notes.
#[derive(Default, Serialize, Deserialize)]
pub struct Projects(BTreeMap<String, u64>);

impl Projects {
    pub fn load(home: &Path) -> Result<Self, String> {
        load(&home.join("projects.json"))
    }

    pub fn all(&self) -> impl Iterator<Item = (&String, u64)> {
        self.0.iter().map(|(folder, n)| (folder, *n))
    }

    pub fn get(&self, folder: &str) -> Option<u64> {
        self.0.get(folder).copied()
    }

    /// A folder that is new here gets a number. Numbers start from the clock, so that even if this file is
    /// lost, none is used again and no folder can get the notes of another.
    pub fn number(&mut self, folder: &str, home: &Path) -> io::Result<u64> {
        if let Some(n) = self.get(folder) {
            return Ok(n);
        }
        let last = self.0.values().max().map_or(0, |n| n + 1);
        let n = last.max(crate::record::now() / 1000);
        self.0.insert(folder.to_owned(), n);
        let saved = save(self, &home.join("projects.json"));
        if let Err(e) = saved {
            self.0.remove(folder);
            return Err(e);
        }
        Ok(n)
    }
}
