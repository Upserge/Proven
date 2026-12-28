//! The database file.
use crate::{Error, Result};
use rusqlite::functions::FunctionFlags;
use rusqlite::Connection;
use std::path::Path;
use std::time::Duration;
pub use unicode_normalization::char::is_combining_mark as is_mark;
use unicode_normalization::UnicodeNormalization;

/// Raise this and add a step in `open` when the tables change.
const VERSION: i64 = 2;

/// Chat numbers are never reused, because folders are named after them. The search index is kept in
/// step by the database itself, so no code path can forget it.
const TABLES: &str = "
CREATE TABLE chats (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL,
  folder TEXT NOT NULL,
  changed INTEGER NOT NULL,           -- milliseconds since 1970
  deleted INTEGER NOT NULL DEFAULT 0  -- 1 while some file of a deleted chat is still to be removed
);
CREATE INDEX chats_changed ON chats (changed);
CREATE TABLE threads (id INTEGER PRIMARY KEY, chat INTEGER NOT NULL REFERENCES chats);
CREATE INDEX threads_chat ON threads (chat);
CREATE TABLE sessions (
  id TEXT PRIMARY KEY,
  chat INTEGER NOT NULL REFERENCES chats,
  version TEXT NOT NULL,              -- of claude
  used INTEGER NOT NULL,
  folder TEXT NOT NULL                -- where it ran last
);
CREATE INDEX sessions_chat ON sessions (chat);
CREATE TABLE entries (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  chat INTEGER NOT NULL REFERENCES chats,
  at INTEGER NOT NULL,
  kind INTEGER NOT NULL,
  text TEXT NOT NULL
);
CREATE INDEX entries_chat ON entries (chat);
-- Holds fold(text). After a change to fold, it must be filled again, and not with 'rebuild'.
CREATE VIRTUAL TABLE words USING fts5 (
  text, content='entries', content_rowid='id', tokenize='trigram case_sensitive 1'
);
INSERT INTO words (words, rank) VALUES ('secure-delete', 1);
CREATE TRIGGER entries_added AFTER INSERT ON entries BEGIN
  INSERT INTO words (rowid, text) VALUES (new.id, fold(new.text));
END;
CREATE TRIGGER entries_removed AFTER DELETE ON entries BEGIN
  INSERT INTO words (words, rowid, text) VALUES ('delete', old.id, fold(old.text));
END;
CREATE TRIGGER entries_changed AFTER UPDATE OF text ON entries BEGIN
  INSERT INTO words (words, rowid, text) VALUES ('delete', old.id, fold(old.text));
  INSERT INTO words (rowid, text) VALUES (new.id, fold(new.text));
END;
";

/// How chats belong together, and what the person let each one do last.
const TEAMS: &str = "
ALTER TABLE chats ADD COLUMN main INTEGER NOT NULL DEFAULT 0;  -- 1 for the main chat of a project
ALTER TABLE chats ADD COLUMN started_by INTEGER;               -- the main chat that started it, if one did
ALTER TABLE chats ADD COLUMN mode INTEGER;                     -- a number that the caller chose
";

/// Text without capitals and accents, for comparing. In scripts such as Hindi the marks are kept,
/// because there they make a different word.
pub fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let mut accents = false;
    let plain = s.nfd().filter(|c| {
        if is_mark(*c) {
            // The last ones only choose between two ways to draw a symbol.
            return !accents && !matches!(*c, '\u{FE00}'..='\u{FE0F}');
        }
        // Latin, Greek and Cyrillic, with the letters that have accents built in, and then Hebrew and
        // Arabic, where the marks are vowels that are usually left out.
        accents = matches!(*c as u32, 0x41..=0x52F | 0x1E00..=0x1FFF | 0x590..=0x6FF | 0x750..=0x77F
            | 0x8A0..=0x8FF);
        true
    });
    // Put together again at the end, so that a Korean syllable counts as one letter. Greek has a second
    // small sigma for the ends of words.
    let small = plain.flat_map(char::to_lowercase).map(|c| if c == 'ς' { 'σ' } else { c });
    small.nfc().collect()
}

pub fn open(path: &Path) -> Result<Connection> {
    let mut db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(1))?;
    // With NORMAL, a power cut can undo the last moments but never damages the file.
    // secure_delete overwrites deleted text instead of only forgetting where it was.
    db.execute_batch(
        "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON;
         PRAGMA foreign_keys = ON; PRAGMA trusted_schema = OFF;",
    )?;
    let flags =
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    db.create_scalar_function("fold", 1, flags, |c| Ok(fold(c.get_raw(0).as_str()?)))?;
    let found: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if found > VERSION {
        return Err(Error("This chat history was saved by a newer version of the app.".into()));
    }
    if found < VERSION {
        let t = db.transaction()?;
        if found == 0 {
            t.execute_batch(TABLES)?;
        }
        t.execute_batch(TEAMS)?;
        t.pragma_update(None, "user_version", VERSION)?;
        t.commit()?;
    }
    Ok(db)
}

/// Empties the side file that new writes go to first, which still holds text deleted since.
pub fn settle(db: &Connection) -> Result<()> {
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    if busy != 0 {
        return Err(Error("The chat history is in use by another program.".into()));
    }
    Ok(())
}
