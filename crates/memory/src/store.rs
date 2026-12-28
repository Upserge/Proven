//! The file that holds the facts.
//!
//! `events` is everything that was reported to the core, with its decisions. The core's state is always
//! worked out from it, so the file cannot claim a state that the rules would not have allowed.
use crate::{Error, Fact, Result, Status};
use proven_core::facts::{self, Action, Event, Facts};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;

/// 2 has more kinds of events in the same tables.
const VERSION: i64 = 2;
const SCHEMA: &str = "
CREATE TABLE facts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, -- never reused
    project INTEGER NOT NULL,
    text TEXT, -- NULL once erased
    chat INTEGER, -- NULL for the person
    saved_at INTEGER NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('waiting', 'in use', 'replaced', 'removed')),
    replaces INTEGER REFERENCES facts (id),
    replaced_by INTEGER REFERENCES facts (id)
) STRICT;
CREATE INDEX facts_by_project ON facts (project, status);
CREATE INDEX facts_by_next ON facts (replaced_by);
CREATE INDEX facts_by_old ON facts (replaces);
CREATE TABLE events (
    number INTEGER PRIMARY KEY,
    project INTEGER NOT NULL,
    kind INTEGER NOT NULL,
    a INTEGER NOT NULL,
    b INTEGER NOT NULL,
    decision INTEGER NOT NULL
) STRICT;
CREATE INDEX events_by_project ON events (project, number);
CREATE TABLE chats (
    id INTEGER PRIMARY KEY,
    project INTEGER NOT NULL,
    outside INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE known ( -- which chat has which fact
    chat INTEGER NOT NULL,
    fact INTEGER NOT NULL REFERENCES facts (id),
    faded INTEGER NOT NULL DEFAULT 0, -- only perhaps: not confirmed yet, or the chat was shortened or cleared
    PRIMARY KEY (chat, fact)
) STRICT, WITHOUT ROWID;
CREATE INDEX known_by_fact ON known (fact);
";

pub const FACT: &str = "SELECT id, text, chat, saved_at, status, replaces, replaced_by FROM facts";

/// SQLite numbers are signed. This keeps every bit.
pub fn to(n: u64) -> i64 {
    n as i64
}
pub fn from(n: i64) -> u64 {
    n as u64
}

pub fn open(folder: &Path) -> Result<Connection> {
    let path = folder.join("memory.db");
    // Only when there is no file yet: on Unix, opening and closing a file that this program already has
    // open would silently give up SQLite's lock on it.
    #[cfg(unix)]
    if !path.exists() {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options.open(&path).map_err(|e| Error::Storage(e.to_string()))?;
    }
    let mut db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(1))?;
    for (name, value) in [
        ("locking_mode", "EXCLUSIVE"), // one writer, also across programs
        ("synchronous", "FULL"),
        ("secure_delete", "ON"),
        ("foreign_keys", "ON"),
        ("trusted_schema", "OFF"),
    ] {
        db.pragma_update(None, name, value)?;
    }
    // Looked at before anything is written, so that a newer file is left as it is.
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if version > VERSION {
        return Err(Error::Newer);
    }
    db.pragma_update(None, "journal_mode", "WAL")?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if version == 0 {
        tx.execute_batch(SCHEMA)?;
    }
    if version < VERSION {
        tx.pragma_update(None, "user_version", VERSION)?;
    }
    tx.commit()?;
    finish_erasing(&db)?; // in case the app ended between removing a fact and this
    Ok(db)
}

/// Clears the journal, where text that was just erased can still be found.
pub fn finish_erasing(db: &Connection) -> Result<()> {
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy == 0 {
        Ok(())
    } else {
        Err(Error::Storage("the journal is in use".into()))
    }
}

#[derive(Clone, Copy)]
pub enum Kind {
    /// a: chat
    Outside = 1,
    /// a: chat, b: fact
    ChatSaved = 2,
    /// a: fact
    PersonSaved = 3,
    /// a: fact
    Approved = 4,
    /// a: fact
    Removed = 5,
    /// a: old, b: new
    Replaced = 6,
    /// a: main chat, b: chat
    Starts = 7,
    /// a: from, b: to
    Message = 8,
}

impl Kind {
    const ALL: [Self; 8] = [
        Self::Outside,
        Self::ChatSaved,
        Self::PersonSaved,
        Self::Approved,
        Self::Removed,
        Self::Replaced,
        Self::Starts,
        Self::Message,
    ];

    pub fn event(self, project: u64, a: u64, b: u64) -> Event {
        match self {
            Self::Outside => Event::ReadOutside { chat: a },
            Self::ChatSaved => Event::ChatSaves { chat: a, fact: b, project },
            Self::PersonSaved => Event::UserSaves { fact: a, project },
            Self::Approved => Event::UserApproves { fact: a, project },
            Self::Removed => Event::Remove { fact: a },
            Self::Replaced => Event::Replace { old: a, new: b, project },
            Self::Starts => Event::Starts { main: a, chat: b },
            Self::Message => Event::Message { from: a, to: b },
        }
    }
}

fn number(action: &Action) -> i64 {
    match action {
        Action::Nothing => 0,
        Action::Shared => 1,
        Action::Waits => 2,
        Action::Replaced => 3,
        Action::Refuse => 4,
        Action::Give(_) => 5,
        Action::Joined => 6,
        Action::Pass(_) => 7,
    }
}

pub fn record(db: &Connection, project: u64, kind: Kind, a: u64, b: u64, decision: &Action) -> Result<()> {
    let mut q = db.prepare("INSERT INTO events (project, kind, a, b, decision) VALUES (?, ?, ?, ?, ?)")?;
    q.execute([to(project), kind as i64, to(a), to(b), number(decision)])?;
    Ok(())
}

/// Reports every stored event to a new core, which must decide as it did before.
pub fn replay(db: &Connection, project: u64) -> Result<Facts> {
    let mut core = facts::new();
    let mut q = db.prepare("SELECT kind, a, b, decision FROM events WHERE project = ? ORDER BY number")?;
    let mut rows = q.query([to(project)])?;
    while let Some(row) = rows.next()? {
        let kind: i64 = row.get(0)?;
        let kind = Kind::ALL.into_iter().find(|k| *k as i64 == kind).ok_or(Error::Damaged)?;
        let (next, action) = facts::step(core, kind.event(project, from(row.get(1)?), from(row.get(2)?)));
        if number(&action) != row.get::<_, i64>(3)? {
            return Err(Error::Damaged);
        }
        core = next;
    }
    Ok(core)
}

pub fn name(status: Status) -> &'static str {
    match status {
        Status::Waiting => "waiting",
        Status::InUse => "in use",
        Status::Replaced => "replaced",
    }
}

pub fn fact(row: &Row) -> rusqlite::Result<Fact> {
    let status: String = row.get(4)?;
    Ok(Fact {
        id: from(row.get(0)?),
        text: row.get(1)?,
        chat: row.get::<_, Option<i64>>(2)?.map(from),
        saved_at: row.get(3)?,
        status: match status.as_str() {
            "waiting" => Status::Waiting,
            "in use" => Status::InUse,
            _ => Status::Replaced,
        },
        replaces: row.get::<_, Option<i64>>(5)?.map(from),
        replaced_by: row.get::<_, Option<i64>>(6)?.map(from),
    })
}

pub fn one(db: &Connection, id: u64) -> Result<Option<Fact>> {
    let mut q = db.prepare(&format!("{FACT} WHERE id = ?"))?;
    Ok(q.query_row([to(id)], fact).optional()?)
}

pub fn owner(db: &Connection, fact: u64) -> Result<u64> {
    let mut q = db.prepare("SELECT project FROM facts WHERE id = ?")?;
    Ok(from(q.query_row([to(fact)], |r| r.get(0))?))
}

/// Follows corrections from this fact to the one in use now.
pub fn current(db: &Connection, id: u64) -> Result<Option<u64>> {
    let mut q = db.prepare(
        "WITH RECURSIVE next(id) AS (VALUES (?) UNION SELECT f.replaced_by FROM facts f JOIN next USING (id)
                                     WHERE f.replaced_by IS NOT NULL)
         SELECT id FROM facts JOIN next USING (id) WHERE status = 'in use'",
    )?;
    Ok(q.query_row([to(id)], |r| r.get(0)).optional()?.map(from))
}

pub fn project_of(db: &Connection, chat: u64) -> Result<Option<(u64, bool)>> {
    let mut q = db.prepare("SELECT project, outside FROM chats WHERE id = ?")?;
    let row = q.query_row(params![to(chat)], |r| Ok((from(r.get(0)?), r.get::<_, i64>(1)? != 0)));
    Ok(row.optional()?)
}
