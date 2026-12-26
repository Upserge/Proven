//! Keeps chats: saves them as they stream, lists and searches them, reopens them and deletes every
//! copy. `claude` deletes its own transcripts after 30 days, so this also keeps copies of those.
//!
//! Everything stays in one folder given by the caller. Only one program may use that folder at a time.
//! Saved text is returned exactly as it was given. Make hidden characters visible before showing it.
#![forbid(unsafe_code)]
mod claude;
mod files;
mod store;
pub use claude::Claude;
use claude::Session;

use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Something that went wrong, in words that can be shown to the person.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);
pub type Result<T> = std::result::Result<T, Error>;

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self(format!("The chat history could not be used: {e}"))
    }
}
fn at(p: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |e| Error(format!("{}: {e}", p.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChatId(pub u64);

/// Something that happened in a running thread.
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    /// `claude` reported its session. Only for a session that really started: when resuming fails,
    /// `claude` reports an ID that leads nowhere.
    Loaded {
        session: &'a str,
        version: &'a str,
    },
    /// The person said something.
    Said(&'a str),
    /// The next piece of the reply.
    Reply(&'a str),
    /// `claude` asked to use a tool.
    Tool {
        name: &'a str,
        details: &'a str,
    },
    /// The answer to that.
    Answer {
        allowed: bool,
    },
    TurnEnded,
    /// `claude` has exited.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Said,
    Reply,
    /// The first line is the tool's name and the rest is what it was asked to do.
    Tool,
    /// `allowed` or `denied`.
    Answer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub kind: Kind,
    pub at: SystemTime,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chat {
    pub id: ChatId,
    pub title: String,
    pub folder: PathBuf,
    pub changed: SystemTime,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub chat: Chat,
    /// The newest matching entry and the words around the match. `None` when only the title matches.
    pub entry: Option<(u64, String)>,
}

/// How to continue a chat.
#[derive(Debug, Clone, PartialEq)]
pub enum Reopen {
    /// Give this to `claude --resume=`. If that fails, use `recover`.
    Resume(String),
    /// There is nothing to resume from. Start a new session and say this first.
    Recover(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Deleted {
    /// The threads that belonged to the chat.
    pub threads: Vec<u64>,
    /// Files that could not be removed yet, and why. `catch_up` tries again.
    pub left: Vec<String>,
}

/// How long a piece of a reply may wait in memory before it is saved.
const WAIT: Duration = Duration::from_secs(1);
const TITLE: usize = 80;
/// The most characters of an old chat that are said again to a new session, because it costs usage.
const RECOVER: usize = 60_000;

struct Running {
    chat: i64,
    /// The reply being written: its entry once saved, and the whole text so far.
    reply: Option<(Option<i64>, String)>,
    unsaved: bool,
    saved: Instant,
}

pub struct History {
    db: Connection,
    folder: PathBuf,
    claude: Claude,
    running: HashMap<u64, Running>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

fn chat(r: &Row) -> rusqlite::Result<Chat> {
    Ok(Chat {
        id: ChatId(r.get::<_, i64>("id")? as u64),
        title: r.get("title")?,
        folder: r.get::<_, String>("folder")?.into(),
        changed: time(r.get("changed")?),
    })
}

fn text(p: &Path) -> Result<&str> {
    p.to_str().ok_or_else(|| Error(format!("{}: this name is not valid text", p.display())))
}

fn start(s: &str, most: usize) -> &str {
    s.char_indices().nth(most).map_or(s, |(i, _)| &s[..i])
}

fn title(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let short = start(line, TITLE);
    if short.len() < line.len() {
        format!("{short}…")
    } else {
        short.to_owned()
    }
}

impl History {
    /// Opens the history in `folder`, or starts a new one. The folder should be inside the person's
    /// own profile. Call `catch_up` soon after.
    pub fn open(folder: &Path, claude: Claude) -> Result<Self> {
        files::private_folder(folder)?;
        let folder = std::path::absolute(folder).map_err(at(folder))?;
        text(&folder)?;
        let path = folder.join("history.db");
        #[cfg(unix)]
        {
            // Made here first, because the database would let others read it.
            use std::os::unix::fs::OpenOptionsExt;
            let mut o = std::fs::OpenOptions::new();
            o.append(true).create(true).mode(0o600).open(&path).map_err(at(&path))?;
        }
        Ok(Self { db: store::open(&path)?, folder, claude, running: HashMap::new() })
    }

    /// A thread started, for an earlier chat or a new one.
    pub fn begin(&mut self, thread: u64, chat: Option<ChatId>, folder: &Path) -> Result<ChatId> {
        let folder = text(folder)?;
        let t = self.db.transaction()?;
        let id = match chat {
            Some(ChatId(id)) => {
                let id = id as i64;
                let known =
                    t.execute("UPDATE chats SET folder = ? WHERE id = ? AND NOT deleted", (folder, id))?;
                if known == 0 {
                    return Err(gone());
                }
                id
            }
            None => {
                t.execute("INSERT INTO chats (title, folder, changed) VALUES ('', ?, ?)", (folder, now()))?;
                t.last_insert_rowid()
            }
        };
        t.execute("INSERT INTO threads (id, chat) VALUES (?, ?)", (thread as i64, id))?;
        t.commit()?;
        let r = Running { chat: id, reply: None, unsaved: false, saved: Instant::now() };
        self.running.insert(thread, r);
        Ok(ChatId(id as u64))
    }

    /// Saves what happened. After an error, the thread can carry on and later events are still saved.
    pub fn record(&mut self, thread: u64, e: Event) -> Result<()> {
        let r = self.running.get_mut(&thread).ok_or_else(|| Error("This thread is not running.".into()))?;
        let id = r.chat;
        if let Event::Reply(piece) = e {
            r.reply.get_or_insert_default().1.push_str(piece);
            r.unsaved = true;
            return if r.saved.elapsed() >= WAIT { save(&self.db, r) } else { Ok(()) };
        }
        // A reply that cannot be saved must not take the next event down with it.
        let saved = save(&self.db, r);
        if saved.is_ok() {
            r.reply = None;
        }
        let done = match e {
            Event::Reply(_) => Ok(()),
            Event::Loaded { session, version } => self.loaded(id, session, version),
            Event::Said(s) => self.add(id, Kind::Said, s).and_then(|()| {
                self.db.execute("UPDATE chats SET title = ? WHERE id = ? AND title = ''", (title(s), id))?;
                Ok(())
            }),
            Event::Tool { name, details } => self.add(id, Kind::Tool, &format!("{name}\n{details}")),
            Event::Answer { allowed } => {
                self.add(id, Kind::Answer, if allowed { "allowed" } else { "denied" })
            }
            Event::TurnEnded => self.keep_transcripts(id),
            Event::Ended => {
                self.running.remove(&thread);
                self.keep_transcripts(id).and_then(|()| files::remove(&self.working(id)))
            }
        };
        saved.and(done)
    }

    /// Saves replies that are still only in memory. Call it when nothing has happened for a moment.
    pub fn flush(&mut self) -> Result<()> {
        self.running.values_mut().map(|r| save(&self.db, r)).fold(Ok(()), Result::and)
    }

    fn add(&self, chat: i64, kind: Kind, text: &str) -> Result<()> {
        add(&self.db, chat, kind, text).map(drop)
    }

    fn loaded(&self, chat: i64, session: &str, version: &str) -> Result<()> {
        let s = Session::new(session).ok_or_else(|| {
            Error(
                "claude gave a session ID in an unknown form, so this chat's transcript cannot be kept."
                    .into(),
            )
        })?;
        let done = self.db.execute(
            "INSERT INTO sessions (id, chat, version, used) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (id) DO UPDATE SET version = ?3, used = ?4 WHERE chat = ?2",
            (s.id(), chat, version, now()),
        )?;
        if done == 0 {
            return Err(Error("This session already belongs to another chat.".into()));
        }
        Ok(())
    }

    /// Chats, most recently used first.
    pub fn list(&self, most: u32, skip: u32) -> Result<Vec<Chat>> {
        let mut q = self.db.prepare(
            "SELECT * FROM chats WHERE NOT deleted ORDER BY changed DESC, id DESC LIMIT ? OFFSET ?",
        )?;
        let chats = q.query_map((most, skip), chat)?.collect::<rusqlite::Result<_>>()?;
        Ok(chats)
    }

    pub fn chat(&self, id: ChatId) -> Result<Chat> {
        self.db
            .query_row("SELECT * FROM chats WHERE id = ? AND NOT deleted", [id.0 as i64], chat)
            .optional()?
            .ok_or_else(gone)
    }

    /// The chat a thread belongs to. `None` once the chat is deleted.
    pub fn chat_of(&self, thread: u64) -> Result<Option<ChatId>> {
        let q = "SELECT chat FROM threads JOIN chats ON chats.id = chat WHERE threads.id = ? AND NOT deleted";
        let id = self.db.query_row(q, [thread as i64], |r| r.get::<_, i64>(0)).optional()?;
        Ok(id.map(|id| ChatId(id as u64)))
    }

    /// The newest entries of a chat older than `before`, in the order they happened.
    pub fn entries(&self, id: ChatId, before: Option<u64>, most: u32) -> Result<Vec<Entry>> {
        let mut q = self.db.prepare(
            "SELECT id, kind, at, text FROM entries WHERE chat = ? AND id < ? ORDER BY id DESC LIMIT ?",
        )?;
        let before = before.map_or(i64::MAX, |b| b.min(i64::MAX as u64) as i64);
        let all = q.query_map((id.0 as i64, before, most), |r| {
            let kind = match r.get(1)? {
                0 => Kind::Said,
                1 => Kind::Reply,
                2 => Kind::Tool,
                _ => Kind::Answer,
            };
            Ok(Entry { id: r.get::<_, i64>(0)? as u64, kind, at: time(r.get(2)?), text: r.get(3)? })
        })?;
        let mut all: Vec<_> = all.collect::<rusqlite::Result<_>>()?;
        all.reverse();
        Ok(all)
    }

    pub fn rename(&mut self, id: ChatId, to: &str) -> Result<()> {
        let done = self
            .db
            .execute("UPDATE chats SET title = ? WHERE id = ? AND NOT deleted", (title(to), id.0 as i64))?;
        if done == 0 {
            return Err(gone());
        }
        Ok(())
    }

    /// Chats where one entry, or the title, contains every word. Parts of words count, and capitals and
    /// accents do not matter. Most recently used first.
    pub fn search(&self, words: &str, most: u32) -> Result<Vec<Found>> {
        let words: Vec<String> = words
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect();
        if words.is_empty() {
            return Ok(vec![]);
        }
        // The index holds every three letters in a row, so shorter words need a slower look.
        let (long, short): (Vec<_>, Vec<_>) = words.iter().partition(|w| w.chars().count() >= 3);
        let quoted: Vec<_> = long.iter().map(|w| format!("\"{}\"", w.replace('"', "\"\""))).collect();
        let list = |w: &[&String]| serde_json::json!(w).to_string();
        let mut q = self.db.prepare(
            "SELECT chats.*, max(hits.entry) AS entry FROM (
               SELECT chat, max(id) AS entry FROM entries
                 WHERE (?1 = '' OR id IN (SELECT rowid FROM words WHERE words MATCH ?1))
                 AND NOT EXISTS (SELECT 1 FROM json_each(?2) w WHERE instr(lower(text), lower(w.value)) = 0)
                 GROUP BY chat
               UNION ALL
               SELECT id, NULL FROM chats
                 WHERE NOT EXISTS (SELECT 1 FROM json_each(?3) w WHERE instr(lower(title), lower(w.value)) = 0)
             ) hits JOIN chats ON chats.id = hits.chat
             WHERE NOT deleted GROUP BY chats.id ORDER BY changed DESC, chats.id DESC LIMIT ?4",
        )?;
        let all: Vec<&String> = words.iter().collect();
        let rows = q.query_map(params![quoted.join(" "), list(&short), list(&all), most], |r| {
            Ok((chat(r)?, r.get::<_, Option<i64>>("entry")?))
        })?;
        let mut found = Vec::new();
        for row in rows {
            let (chat, entry) = row?;
            let entry = match entry {
                Some(id) => {
                    let q = "SELECT text FROM entries WHERE id = ?";
                    let text: String = self.db.query_row(q, [id], |r| r.get(0))?;
                    Some((id as u64, around(&text, &words)))
                }
                None => None,
            };
            found.push(Found { chat, entry });
        }
        Ok(found)
    }

    /// How to continue this chat. Uses the transcript `claude` still has, or else our copy.
    pub fn reopen(&mut self, id: ChatId) -> Result<Reopen> {
        self.chat(id)?;
        let chat = id.0 as i64;
        self.not_running(chat)?;
        if let Some(s) = self.sessions(chat)?.first() {
            let up_to_date = self.keep(chat, s);
            let kept = self.kept(chat);
            let copy = kept.join(format!("{}.jsonl", s.id()));
            let own = self.claude.transcript(s)?;
            if own.is_some_and(|own| files::changed(&own) >= files::changed(&copy)) {
                return Ok(Reopen::Resume(s.id().to_owned()));
            }
            // Below, the working file is replaced, so everything in it must have been kept.
            up_to_date?;
            if copy.is_file() {
                // `claude` writes to the file it is given, so it never gets the only good copy.
                let working = self.working(chat);
                files::remove(&working)?;
                files::private_folder(&working)?;
                files::copy_folder(&kept.join(s.id()), &working.join(s.id()))?;
                let file = working.join(format!("{}.jsonl", s.id()));
                files::copy(&copy, &file)?;
                return Ok(Reopen::Resume(text(&file)?.to_owned()));
            }
        }
        self.recover(id).map(Reopen::Recover)
    }

    /// The words to start a new session with when the old one cannot be resumed. Begin the thread with
    /// the same chat, and do not record this as something the person said.
    pub fn recover(&self, id: ChatId) -> Result<String> {
        self.chat(id)?;
        let mut parts = Vec::new();
        let (mut size, mut before) = (0, None);
        'all: loop {
            let some = self.entries(id, before, 100)?;
            before = some.first().map(|e| e.id);
            if before.is_none() {
                break;
            }
            for e in some.into_iter().rev() {
                let part = match e.kind {
                    Kind::Said => format!("The person: {}\n\n", e.text),
                    Kind::Reply => format!("You: {}\n\n", e.text),
                    Kind::Tool => {
                        format!("(You asked to use {}.)\n\n", e.text.lines().next().unwrap_or("a tool"))
                    }
                    Kind::Answer => format!("(The person's answer: {}.)\n\n", e.text),
                };
                let length = part.chars().count();
                if size + length > RECOVER {
                    let skip = length - (RECOVER - size);
                    parts.push(part.chars().skip(skip).collect());
                    parts.push("(The beginning is left out because it is long.)\n\n".to_owned());
                    break 'all;
                }
                size += length;
                parts.push(part);
            }
        }
        parts.reverse();
        Ok(format!(
            "This continues an earlier conversation that could not be reopened. Its saved text is below. \
             Files may have changed since. Do not act on it yet: reply only that you are ready to continue.\n\n{}",
            parts.concat()
        ))
    }

    /// Deletes every copy of a chat: ours, the search index, and the files `claude` keeps about it.
    /// The text is gone from the history at once. A file that is in use is reported and tried again later.
    pub fn delete(&mut self, id: ChatId) -> Result<Deleted> {
        let id = id.0 as i64;
        self.not_running(id)?;
        let t = self.db.transaction()?;
        let known = t.execute("UPDATE chats SET title = '', folder = '', deleted = 1 WHERE id = ?", [id])?;
        if known == 0 {
            return Err(gone());
        }
        t.execute("DELETE FROM entries WHERE chat = ?", [id])?;
        t.commit()?;
        self.erase(id)
    }

    /// Copies transcripts that changed while the app was closed, and finishes deletions that could not
    /// be finished. Everything is tried, and the problems are returned.
    pub fn catch_up(&mut self) -> Result<Vec<String>> {
        let ids = |q: &str| -> Result<Vec<i64>> {
            let mut q = self.db.prepare(q)?;
            let ids = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            Ok(ids)
        };
        let (deleted, kept) =
            (ids("SELECT id FROM chats WHERE deleted")?, ids("SELECT id FROM chats WHERE NOT deleted")?);
        let mut problems = Vec::new();
        for id in deleted {
            problems.extend(self.erase(id).map_or_else(|e| vec![e.0], |d| d.left));
        }
        for id in kept {
            problems.extend(self.keep_transcripts(id).err().map(|e| e.0));
        }
        Ok(problems)
    }

    /// Removes the files of a chat marked as deleted, and then the last trace of it.
    fn erase(&mut self, chat: i64) -> Result<Deleted> {
        let mut left = Vec::new();
        let mut paths = vec![self.kept(chat), self.working(chat)];
        for s in self.sessions(chat)? {
            match self.claude.traces(&s) {
                Ok(p) => paths.extend(p),
                Err(e) => left.push(e.0),
            }
            left.extend(self.claude.forget_prompts(&s).err().map(|e| e.0));
        }
        left.extend(paths.iter().filter_map(|p| files::remove(p).err()).map(|e| e.0));
        let mut q = self.db.prepare("SELECT id FROM threads WHERE chat = ? ORDER BY id")?;
        let threads = q.query_map([chat], |r| r.get::<_, i64>(0))?;
        let threads = threads.map(|t| t.map(|t| t as u64)).collect::<rusqlite::Result<_>>()?;
        drop(q);
        if left.is_empty() {
            let t = self.db.transaction()?;
            t.execute("DELETE FROM threads WHERE chat = ?", [chat])?;
            t.execute("DELETE FROM sessions WHERE chat = ?", [chat])?;
            t.execute("DELETE FROM chats WHERE id = ?", [chat])?;
            t.commit()?;
        }
        store::settle(&self.db)?;
        Ok(Deleted { threads, left })
    }

    fn not_running(&self, chat: i64) -> Result<()> {
        if self.running.values().any(|r| r.chat == chat) {
            return Err(Error("This chat is still running.".into()));
        }
        Ok(())
    }

    /// The sessions of a chat, newest first.
    fn sessions(&self, chat: i64) -> Result<Vec<Session>> {
        let mut q =
            self.db.prepare("SELECT id FROM sessions WHERE chat = ? ORDER BY used DESC, rowid DESC")?;
        let ids: Vec<String> = q.query_map([chat], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids.iter().filter_map(|id| Session::new(id)).collect())
    }

    /// Our copies of a chat's transcripts.
    fn kept(&self, chat: i64) -> PathBuf {
        self.folder.join("transcripts").join(chat.to_string())
    }

    /// The transcript `claude` is writing to when it was resumed from a copy.
    fn working(&self, chat: i64) -> PathBuf {
        self.folder.join("working").join(chat.to_string())
    }

    fn keep_transcripts(&self, chat: i64) -> Result<()> {
        self.sessions(chat)?.iter().map(|s| self.keep(chat, s)).fold(Ok(()), Result::and)
    }

    /// Brings our copy of one transcript up to date, from wherever `claude` is writing it.
    fn keep(&self, chat: i64, s: &Session) -> Result<()> {
        let name = format!("{}.jsonl", s.id());
        let working = Some(self.working(chat).join(&name)).filter(|p| p.is_file());
        for from in self.claude.transcript(s)?.into_iter().chain(working) {
            let kept = self.kept(chat);
            files::private_folder(&kept)?;
            files::copy(&from, &kept.join(&name))?;
            // Helper agents and long tool results are in a folder with the same name.
            files::copy_folder(&from.with_extension(""), &kept.join(s.id()))?;
        }
        Ok(())
    }
}

fn gone() -> Error {
    Error("This chat no longer exists.".into())
}

fn add(db: &Connection, chat: i64, kind: Kind, text: &str) -> Result<i64> {
    let at = now();
    let t = db.unchecked_transaction()?;
    t.execute(
        "INSERT INTO entries (chat, at, kind, text) VALUES (?, ?, ?, ?)",
        (chat, at, kind as i64, text),
    )?;
    let id = t.last_insert_rowid();
    t.execute("UPDATE chats SET changed = ? WHERE id = ?", (at, chat))?;
    t.commit()?;
    Ok(id)
}

fn save(db: &Connection, r: &mut Running) -> Result<()> {
    if let (true, Some((id, text))) = (r.unsaved, &mut r.reply) {
        match id {
            Some(id) => {
                db.prepare("UPDATE entries SET text = ? WHERE id = ?")?.execute((&*text, *id))?;
            }
            None => *id = Some(add(db, r.chat, Kind::Reply, text)?),
        }
        r.unsaved = false;
        r.saved = Instant::now();
    }
    Ok(())
}

/// The part of a text around the first word that is found in it, on one line.
fn around(text: &str, words: &[String]) -> String {
    const BEFORE: usize = 40;
    const ALL: usize = 160;
    let letters: Vec<char> = text.chars().collect();
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let find = |w: &String| {
        let w: Vec<char> = w.chars().collect();
        letters.windows(w.len()).position(|l| l.iter().zip(&w).all(|(a, b)| same(*a, *b)))
    };
    let from = words.iter().find_map(find).unwrap_or(0).saturating_sub(BEFORE);
    let to = letters.len().min(from + ALL);
    let part: String = letters[from..to].iter().collect();
    let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
    let mark = |cut| if cut { "…" } else { "" };
    format!("{}{part}{}", mark(from > 0), mark(to < letters.len()))
}
