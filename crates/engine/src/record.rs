//! The activity record: for each thread, what it was given, what it ran and who approved it.
//! One file per thread, one JSON line per event, only ever added to.
use crate::files::{private_file, private_folder};
use proven_link::{Event, Mode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry<'a> {
    /// Written before `claude` is told, so there is never an approval without a record of it. The
    /// `Answered` event that follows says what came of it.
    PersonPressed {
        card: u64,
        allow: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        then: Option<Mode>,
    },
    /// Also written first.
    PersonChose { mode: Mode },
    #[serde(untagged)]
    Event(&'a Event),
}

#[derive(Serialize)]
struct Line<'a> {
    /// Milliseconds since 1970.
    at: u64,
    what: Entry<'a>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn folder(home: &Path) -> PathBuf {
    home.join("record")
}

/// Deletes the records of a chat and the pictures pasted into it, before and after the chat itself is deleted. The list is written down
/// first, so that a crash in between leaves nothing behind.
pub struct Removal {
    list: PathBuf,
    listed: Listed,
}

/// What the list says is to be removed.
#[derive(Default, Serialize, Deserialize)]
struct Listed {
    threads: Vec<u64>,
    /// Pictures that the person pasted.
    #[serde(default)]
    pictures: Vec<PathBuf>,
}

impl Listed {
    fn read(list: &[u8]) -> Self {
        // It used to have only the threads.
        let old = |_| serde_json::from_slice(list).map(|threads| Self { threads, ..Self::default() });
        serde_json::from_slice(list).or_else(old).unwrap_or_default()
    }
}

impl Removal {
    /// `ours` says whether the history agrees that a thread belongs to the chat. If the history was lost,
    /// its numbers start again, and an old record can name a chat that is not this one.
    pub fn plan(
        home: &Path,
        chat: u64,
        pictures: Vec<PathBuf>,
        ours: impl Fn(u64) -> Result<bool, String>,
    ) -> Result<Self, String> {
        Self::write(home, chat, pictures, ours).map_err(|e| e.to_string())
    }

    fn write(
        home: &Path,
        chat: u64,
        mut pictures: Vec<PathBuf>,
        ours: impl Fn(u64) -> Result<bool, String>,
    ) -> io::Result<Self> {
        let mut threads = Vec::new();
        for f in list(home)? {
            let Some(thread) = named(&f, "jsonl") else { continue };
            // The first line says which chat the thread belongs to.
            let mut first = Vec::new();
            let file = match File::open(&f) {
                Ok(f) => f,
                // Removed with another chat just now.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            BufReader::new(file).read_until(b'\n', &mut first)?;
            let first: Value = serde_json::from_slice(&first).unwrap_or_default();
            if first.pointer("/what/started/chat").and_then(Value::as_u64) == Some(chat)
                && ours(thread).map_err(io::Error::other)?
            {
                threads.push(thread);
            }
        }
        let list = folder(home).join(format!("{chat}.deleting"));
        private_folder(&folder(home))?;
        // An earlier try may have left some that the history has forgotten since.
        let earlier = std::fs::read(&list).map(|l| Listed::read(&l)).unwrap_or_default();
        threads.extend(earlier.threads.into_iter().filter(|t| !threads.contains(t)).collect::<Vec<_>>());
        pictures.extend(earlier.pictures);
        let listed = Listed { threads, pictures };
        let mut f = private_file(OpenOptions::new().write(true).create(true).truncate(true), &list)?;
        f.write_all(&serde_json::to_vec(&listed)?)?;
        f.sync_all()?;
        Ok(Self { list, listed })
    }

    /// Removals that a crash interrupted.
    pub fn interrupted(home: &Path) -> Vec<Self> {
        let all = list(home).unwrap_or_default().into_iter();
        all.filter_map(|list| {
            named(&list, "deleting")?;
            // Not finished writing, so the chat was not touched yet.
            let listed = Listed::read(&std::fs::read(&list).ok()?);
            Some(Self { list, listed })
        })
        .collect()
    }

    /// One of the threads, to ask whether the chat is still there.
    pub fn thread(&self) -> Option<u64> {
        self.listed.threads.first().copied()
    }

    /// The chat is gone. Returns what could not be removed yet.
    pub fn carry_out(self, home: &Path) -> Vec<String> {
        let mut left = Vec::new();
        let records = self.listed.threads.iter().map(|t| folder(home).join(format!("{t}.jsonl")));
        for f in records.chain(self.listed.pictures.iter().cloned()) {
            match std::fs::remove_file(&f) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => left.push(format!("{}: {e}", f.display())),
                _ => {}
            }
        }
        if left.is_empty() {
            self.cancel();
        }
        left
    }

    /// The chat stays.
    pub fn cancel(self) {
        // If this fails, the next start finds the chat still there and tries again.
        let _ = std::fs::remove_file(self.list);
    }
}

fn list(home: &Path) -> io::Result<Vec<PathBuf>> {
    match std::fs::read_dir(folder(home)) {
        Ok(d) => d.map(|e| Ok(e?.path())).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}

/// The number in a file name such as `12.jsonl`.
fn named(f: &Path, kind: &str) -> Option<u64> {
    f.file_name()?.to_str()?.strip_suffix(kind)?.strip_suffix('.')?.parse().ok()
}

pub struct Record {
    file: File,
    /// The last line may be incomplete, because writing it failed.
    torn: bool,
}

impl Record {
    pub fn new(home: &Path, thread: u64) -> io::Result<Self> {
        private_folder(&folder(home))?;
        let at = folder(home).join(format!("{thread}.jsonl"));
        Ok(Self { file: private_file(OpenOptions::new().append(true).create_new(true), &at)?, torn: false })
    }

    pub fn add(&mut self, what: Entry) -> io::Result<()> {
        // Keeps this line readable when the one before it is not.
        let mut line = if self.torn { vec![b'\n'] } else { vec![] };
        serde_json::to_writer(&mut line, &Line { at: now(), what })?;
        line.push(b'\n');
        self.torn = true;
        self.file.write_all(&line)?;
        self.torn = false;
        Ok(())
    }

    /// Returns once the line is really on the disk.
    pub fn add_for_sure(&mut self, what: Entry) -> io::Result<()> {
        self.add(what)?;
        self.file.sync_data()
    }
}
