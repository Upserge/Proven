//! The activity record: for each thread, what it was given, what it ran and who approved it.
//! One file per thread, one JSON line per event, only ever added to.
use crate::files::{private_file, private_folder};
use proven_link::Event;
use serde::Serialize;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Entry<'a> {
    /// Written before `claude` is told, so there is never an approval without a record of it. The
    /// `Answered` event that follows says what came of it.
    PersonPressed { card: u64, allow: bool },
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

pub struct Record(File);

impl Record {
    pub fn new(home: &Path, thread: u64) -> io::Result<Self> {
        let folder = home.join("record");
        private_folder(&folder)?;
        let at = folder.join(format!("{thread}.jsonl"));
        Ok(Self(private_file(OpenOptions::new().append(true).create_new(true), &at)?))
    }

    pub fn add(&mut self, what: Entry) -> io::Result<()> {
        let mut line = serde_json::to_vec(&Line { at: now(), what })?;
        line.push(b'\n');
        self.0.write_all(&line)
    }

    /// Returns once the line is really on the disk.
    pub fn add_for_sure(&mut self, what: Entry) -> io::Result<()> {
        self.add(what)?;
        self.0.sync_data()
    }
}
