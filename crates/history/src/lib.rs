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
use proven_core::history::{self as rules, Action, DeletePermit, Event as Ask, SavePermit};

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction, TransactionBehavior};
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
    /// Another chat wrote this to Claude. The first line is the number of that chat.
    Passed(&'a str),
    /// Claude started another chat from this one. The first line is its number, and the second its title.
    Began(&'a str),
    /// The next piece of the reply.
    Reply(&'a str),
    /// `claude` asked to use a tool. The card number tells apart requests that wait at the same time.
    Tool {
        card: u64,
        name: &'a str,
        details: &'a str,
    },
    /// What became of that request.
    Answered {
        card: u64,
        answer: Answer,
    },
    /// `claude` changed a file. The first line is how much and which file, as in `+2 -1 /work/main.rs`.
    Changed(&'a str),
    TurnEnded,
    /// `claude` has exited.
    Ended,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Answer {
    Allowed,
    Denied,
    /// `claude` took the request back, or ended before it was answered.
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Said,
    Reply,
    /// The first line is the tool's name and the rest is what it was asked to do. Without an answer,
    /// the app stopped before there was one.
    Tool(Option<Answer>),
    /// The same text as in the event, like the two below.
    Changed,
    Passed,
    Began,
}

impl Kind {
    fn number(self) -> i64 {
        match self {
            Self::Said => 0,
            Self::Reply => 1,
            Self::Tool(None) => 2,
            Self::Tool(Some(Answer::Allowed)) => 3,
            Self::Tool(Some(Answer::Denied)) => 4,
            Self::Tool(Some(Answer::Cancelled)) => 5,
            Self::Changed => 6,
            Self::Passed => 7,
            Self::Began => 8,
        }
    }

    fn from(number: i64) -> Self {
        let all = [Answer::Allowed, Answer::Denied, Answer::Cancelled].map(|a| Self::Tool(Some(a)));
        let mut all =
            [Self::Said, Self::Reply, Self::Changed, Self::Passed, Self::Began].into_iter().chain(all);
        all.find(|k| k.number() == number).unwrap_or(Self::Tool(None))
    }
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
    pub team: Team,
}

/// What a chat has to do with other chats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Team {
    #[default]
    Alone,
    /// The main chat of a project, which can start others.
    Main,
    /// This main chat started it. It may have been deleted since.
    StartedBy(ChatId),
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
    thread: u64,
    chat: i64,
    /// The session, the version of `claude` and the time, until they are saved.
    session: Option<(Session, String, i64)>,
    /// Entries that are not saved yet or can still change, in the order they happened.
    items: Vec<Item>,
    /// The last entry is a reply that is still being written.
    open: bool,
    saved: Instant,
    /// `claude` has exited, but something could not be saved yet.
    ended: bool,
}

struct Item {
    /// The number of the entry once it is saved.
    id: Option<i64>,
    at: i64,
    kind: Kind,
    text: String,
    /// The request that an answer can still arrive for.
    card: Option<u64>,
    unsaved: bool,
}

impl Running {
    fn add(&mut self, kind: Kind, text: String, card: Option<u64>) {
        self.items.push(Item { id: None, at: now(), kind, text, card, unsaved: true });
    }

    /// The reply that the next piece belongs to.
    fn reply(&mut self) -> Option<&mut Item> {
        self.items.last_mut().filter(|_| self.open)
    }

    /// Saves everything or nothing. After a failure it all stays here for the next try.
    fn save(&mut self, db: &Connection, rules: &mut Option<rules::History>) -> Result<()> {
        let done = match decide(rules, Ask::Save { chat: self.chat as u64, thread: self.thread }) {
            Action::Save(permit) => self.write(db, permit),
            _ => Err(Error("This thread is not running this chat, so nothing can be saved.".into())),
        };
        self.saved = Instant::now(); // Also after a failure, so that not every piece tries again.
        done
    }

    /// The only place that adds to a chat. It uses up a permit, which only the proven core can make.
    fn write(&mut self, db: &Connection, permit: SavePermit) -> Result<()> {
        let chat = permit.chat() as i64;
        let mut known = true;
        if self.session.is_some() || self.items.iter().any(|i| i.unsaved) {
            let t = db.unchecked_transaction()?;
            if let Some((s, version, at)) = &self.session {
                let q = "INSERT INTO sessions (id, chat, version, used, folder)
                       SELECT ?1, id, ?3, ?4, folder FROM chats WHERE id = ?2
                     ON CONFLICT (id) DO UPDATE SET version = ?3, used = ?4, folder = excluded.folder
                       WHERE chat = ?2";
                known = t.execute(q, (s.id(), chat, version, at))? > 0;
            }
            let mut ids = Vec::new();
            for i in &self.items {
                ids.push(match i.id {
                    Some(id) if i.unsaved => {
                        t.execute(
                            "UPDATE entries SET kind = ?, text = ? WHERE id = ?",
                            (i.kind.number(), &i.text, id),
                        )?;
                        id
                    }
                    Some(id) => id,
                    None => {
                        t.execute(
                            "INSERT INTO entries (chat, at, kind, text) VALUES (?, ?, ?, ?)",
                            (chat, i.at, i.kind.number(), &i.text),
                        )?;
                        let id = t.last_insert_rowid();
                        t.execute("UPDATE chats SET changed = ? WHERE id = ?", (i.at, chat))?;
                        if i.kind == Kind::Said {
                            let q = "UPDATE chats SET title = ? WHERE id = ? AND title = ''";
                            t.execute(q, (title(&i.text), chat))?;
                        }
                        id
                    }
                });
            }
            t.commit()?;
            self.session = None;
            for (i, id) in self.items.iter_mut().zip(ids) {
                (i.id, i.unsaved) = (Some(id), false);
            }
        }
        let mut left = self.items.len();
        self.items.retain(|i| {
            left -= 1;
            i.card.is_some() || (left == 0 && self.open)
        });
        if known {
            Ok(())
        } else {
            Err(Error("This session already belongs to another chat.".into()))
        }
    }
}

pub struct History {
    db: Connection,
    folder: PathBuf,
    claude: Claude,
    running: HashMap<u64, Running>,
    /// `None` only while a decision is being made. If that were ever interrupted, every later decision
    /// comes out as a refusal.
    rules: Option<rules::History>,
    /// Chats that the core let go but the database could not delete. `catch_up` tries again.
    unfinished: Vec<i64>,
}

fn decide(rules: &mut Option<rules::History>, ask: Ask) -> Action {
    let Some(h) = rules.take() else { return Action::Refuse };
    let (h, action) = rules::step(h, ask);
    *rules = Some(h);
    action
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
        team: match r.get::<_, Option<i64>>("started_by")? {
            Some(main) => Team::StartedBy(ChatId(main as u64)),
            None if r.get("main")? => Team::Main,
            None => Team::Alone,
        },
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
        Ok(Self {
            db: store::open(&path)?,
            folder,
            claude,
            running: HashMap::new(),
            rules: Some(rules::new()),
            unfinished: Vec::new(),
        })
    }

    /// A thread started, for an earlier chat or a new one.
    pub fn begin(&mut self, thread: u64, chat: Option<ChatId>, folder: &Path) -> Result<ChatId> {
        let folder = text(folder)?;
        if let Some(chat) = chat {
            self.at_rest(chat.0 as i64)?;
        }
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
        match decide(&mut self.rules, Ask::Begin { chat: id as u64, thread }) {
            Action::Nothing => {}
            _ => return Err(Error("This chat is still running, or it was deleted.".into())),
        }
        if let Err(e) = t.commit() {
            decide(&mut self.rules, Ask::End { chat: id as u64, thread });
            return Err(e.into());
        }
        let (items, saved) = (Vec::new(), Instant::now());
        let r = Running { thread, chat: id, session: None, items, open: false, saved, ended: false };
        self.running.insert(thread, r);
        Ok(ChatId(id as u64))
    }

    /// Saves what happened. After an error the thread can carry on, and whatever was not saved is tried
    /// again with the next event or `flush`.
    pub fn record(&mut self, thread: u64, e: Event) -> Result<()> {
        let r = self.running.get_mut(&thread).filter(|r| !r.ended);
        let r = r.ok_or_else(|| Error("This thread is not running.".into()))?;
        let chat = r.chat;
        let mut other = Ok(());
        r.open &= matches!(e, Event::Reply(_));
        match e {
            Event::Reply(piece) => {
                match r.reply() {
                    Some(i) => {
                        i.text.push_str(piece);
                        i.unsaved = true;
                    }
                    None => r.add(Kind::Reply, piece.to_owned(), None),
                }
                r.open = true;
                return if r.saved.elapsed() >= WAIT { r.save(&self.db, &mut self.rules) } else { Ok(()) };
            }
            Event::Said(s) => r.add(Kind::Said, s.to_owned(), None),
            Event::Passed(s) => r.add(Kind::Passed, s.to_owned(), None),
            Event::Began(s) => r.add(Kind::Began, s.to_owned(), None),
            Event::Changed(s) => r.add(Kind::Changed, s.to_owned(), None),
            Event::Tool { card, name, details } => {
                r.add(Kind::Tool(None), format!("{name}\n{details}"), Some(card));
            }
            Event::Answered { card, answer } => match r.items.iter_mut().find(|i| i.card == Some(card)) {
                Some(i) => (i.kind, i.card, i.unsaved) = (Kind::Tool(Some(answer)), None, true),
                None => other = Err(Error("There is no open request with this number.".into())),
            },
            Event::Loaded { session, version } => match Session::new(session) {
                Some(s) => r.session = Some((s, version.to_owned(), now())),
                None => {
                    let why = "claude gave a session ID in an unknown form, so this chat's transcript cannot be kept.";
                    other = Err(Error(why.into()));
                }
            },
            Event::TurnEnded => {}
            Event::Ended => r.ended = true,
        }
        let saved = r.save(&self.db, &mut self.rules);
        match e {
            Event::TurnEnded => other = self.keep_transcripts(chat),
            Event::Ended => {
                if saved.is_ok() {
                    self.finish(thread);
                }
                other = self.keep_transcripts(chat).and_then(|()| files::remove(&self.working(chat)));
            }
            _ => {}
        }
        saved.and(other)
    }

    /// Saves what is still only in memory. Call it when nothing has happened for a moment.
    pub fn flush(&mut self) -> Result<()> {
        let mut all = Ok(());
        let mut finished = Vec::new();
        for (thread, r) in &mut self.running {
            let saved = r.save(&self.db, &mut self.rules);
            if saved.is_ok() && r.ended {
                finished.push(*thread);
            }
            all = all.and(saved);
        }
        finished.into_iter().for_each(|thread| self.finish(thread));
        all
    }

    /// `claude` has exited and everything it did is saved.
    fn finish(&mut self, thread: u64) {
        if let Some(r) = self.running.remove(&thread) {
            decide(&mut self.rules, Ask::End { chat: r.chat as u64, thread });
        }
    }

    /// Chats, most recently used first.
    pub fn list(&self, most: u32, skip: u32) -> Result<Vec<Chat>> {
        let mut q = self.db.prepare(
            "SELECT * FROM chats WHERE NOT deleted ORDER BY changed DESC, id DESC LIMIT ? OFFSET ?",
        )?;
        let chats = q.query_map((most, skip), chat)?.collect::<rusqlite::Result<_>>()?;
        Ok(chats)
    }

    /// Says what a new chat has to do with others.
    pub fn join(&mut self, id: ChatId, team: Team) -> Result<()> {
        let by = if let Team::StartedBy(main) = team { Some(main.0 as i64) } else { None };
        let q = "UPDATE chats SET main = ?, started_by = ? WHERE id = ?";
        self.db.execute(q, (team == Team::Main, by, id.0 as i64))?;
        Ok(())
    }

    /// The chats that this main chat started, oldest first.
    pub fn started_by(&self, main: ChatId) -> Result<Vec<Chat>> {
        let mut q =
            self.db.prepare("SELECT * FROM chats WHERE started_by = ? AND NOT deleted ORDER BY id")?;
        let chats = q.query_map([main.0 as i64], chat)?.collect::<rusqlite::Result<_>>()?;
        Ok(chats)
    }

    /// Keeps a number for what the person let this chat do last.
    pub fn keep_mode(&mut self, id: ChatId, mode: u8) -> Result<()> {
        self.db.execute("UPDATE chats SET mode = ? WHERE id = ?", (mode, id.0 as i64))?;
        Ok(())
    }

    pub fn mode(&self, id: ChatId) -> Result<Option<u8>> {
        let q = "SELECT mode FROM chats WHERE id = ? AND NOT deleted";
        self.db.query_row(q, [id.0 as i64], |r| r.get(0)).optional()?.ok_or_else(gone)
    }

    pub fn chat(&self, id: ChatId) -> Result<Chat> {
        self.db
            .query_row("SELECT * FROM chats WHERE id = ? AND NOT deleted", [id.0 as i64], chat)
            .optional()?
            .ok_or_else(gone)
    }

    /// Is it there, and not deleted?
    pub fn has(&self, id: ChatId) -> Result<bool> {
        let q = "SELECT EXISTS (SELECT 1 FROM chats WHERE id = ? AND NOT deleted)";
        Ok(self.db.query_row(q, [id.0 as i64], |r| r.get(0))?)
    }

    /// The chat a thread belongs to. `None` once the chat is deleted.
    pub fn chat_of(&self, thread: u64) -> Result<Option<ChatId>> {
        let q = "SELECT chat FROM threads JOIN chats ON chats.id = chat WHERE threads.id = ? AND NOT deleted";
        let id = self.db.query_row(q, [thread as i64], |r| r.get::<_, i64>(0)).optional()?;
        Ok(id.map(|id| ChatId(id as u64)))
    }

    /// The first thread that ran this chat, and how many did.
    pub fn threads(&self, id: ChatId) -> Result<Option<(u64, u64)>> {
        let q = "SELECT min(id), count(*) FROM threads WHERE chat = ?";
        let (first, runs): (Option<i64>, i64) =
            self.db.query_row(q, [id.0 as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(first.map(|first| (first as u64, runs as u64)))
    }

    /// Is every message in the transcripts of this chat one that `known` knows? It is given the ID and the
    /// text. `claude` can also be used in a terminal with the same chat, even while it is open here.
    pub fn only_known(&self, id: ChatId, known: &dyn Fn(&str, &str) -> bool) -> Result<bool> {
        let chat = id.0 as i64;
        for s in self.sessions(chat)? {
            let name = format!("{}.jsonl", s.id());
            // Also our copies, because one of them is used when `claude` has removed its own file.
            let copies = [self.working(chat).join(&name), self.kept(chat).join(&name)];
            for f in self.claude.transcript(&s)?.into_iter().chain(copies.into_iter().filter(|p| p.is_file()))
            {
                if !claude::only_known(&f, known)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// The newest entries of a chat older than `before`, in the order they happened.
    pub fn entries(&self, id: ChatId, before: Option<u64>, most: u32) -> Result<Vec<Entry>> {
        let mut q = self.db.prepare(
            "SELECT id, kind, at, text FROM entries WHERE chat = ? AND id < ? ORDER BY id DESC LIMIT ?",
        )?;
        let before = before.map_or(i64::MAX, |b| b.min(i64::MAX as u64) as i64);
        let all = q.query_map((id.0 as i64, before, most), |r| {
            let kind = Kind::from(r.get(1)?);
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
            .map(store::fold)
            .filter(|w| !w.is_empty())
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
                 AND NOT EXISTS (SELECT 1 FROM json_each(?2) w WHERE instr(fold(text), w.value) = 0)
                 GROUP BY chat
               UNION ALL
               SELECT id, NULL FROM chats
                 WHERE NOT EXISTS (SELECT 1 FROM json_each(?3) w WHERE instr(fold(title), w.value) = 0)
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

    /// How to continue this chat in this folder. Uses the transcript `claude` still has, or else our copy.
    pub fn reopen(&mut self, id: ChatId, folder: &Path) -> Result<Reopen> {
        self.chat(id)?;
        let chat = id.0 as i64;
        self.at_rest(chat)?;
        if let Some(s) = self.sessions(chat)?.first() {
            let up_to_date = self.keep(chat, s);
            let kept = self.kept(chat);
            let copy = kept.join(format!("{}.jsonl", s.id()));
            // Older versions of `claude` find a session by its ID only in the folder it ran in.
            let q = "SELECT folder FROM sessions WHERE id = ?";
            let moved = self.db.query_row(q, [s.id()], |r| r.get::<_, String>(0))? != text(folder)?;
            let own = self.claude.transcript(s)?.filter(|_| !moved);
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
                    Kind::Passed => {
                        let (from, text) = e.text.split_once('\n').unwrap_or_default();
                        // Marked line by line, so that nothing in it looks like the person's words.
                        let text = text.split(['\n', '\r']).map(|l| format!("> {l}\n")).collect::<String>();
                        format!("(Chat {from}, not the person, wrote to you:)\n{text}\n")
                    }
                    Kind::Began => {
                        let (chat, title) = e.text.split_once('\n').unwrap_or_default();
                        format!("(You started chat {chat}: {title})\n\n")
                    }
                    Kind::Changed => {
                        let first = e.text.lines().next().unwrap_or_default();
                        format!("(You changed a file: {first})\n\n")
                    }
                    Kind::Tool(answer) => {
                        let answer = match answer {
                            Some(Answer::Allowed) => "the person allowed it",
                            Some(Answer::Denied) => "the person refused",
                            Some(Answer::Cancelled) | None => "it was not answered",
                        };
                        let tool = e.text.lines().next().unwrap_or("a tool");
                        format!("(You asked to use {tool}, and {answer}.)\n\n")
                    }
                };
                let length = part.chars().count();
                if size + length > RECOVER {
                    let skip = length - (RECOVER - size);
                    if e.kind == Kind::Passed {
                        // Whole lines from the beginning, because that says who wrote it.
                        let start: String = part.chars().take(RECOVER - size).collect();
                        let lines = start.rsplit_once('\n').map_or("", |(lines, _)| lines);
                        parts.push(format!("{lines}\n(The rest of it is left out.)\n\n"));
                    } else {
                        parts.push(part.chars().skip(skip).collect());
                    }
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
             Files may have changed since.\n\n{}",
            parts.concat()
        ))
    }

    /// Deletes every copy of a chat: ours, the search index, and the files `claude` keeps about it.
    /// The text is gone from the history at once. A file that is in use is reported and tried again later.
    pub fn delete(&mut self, id: ChatId) -> Result<Deleted> {
        let id = id.0 as i64;
        let known: bool = self.db.query_row("SELECT count(*) FROM chats WHERE id = ?", [id], |r| r.get(0))?;
        if !known {
            return Err(gone());
        }
        self.at_rest(id)?;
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
        let (mut deleted, mut kept) =
            (ids("SELECT id FROM chats WHERE deleted")?, ids("SELECT id FROM chats WHERE NOT deleted")?);
        kept.retain(|id| !self.unfinished.contains(id));
        deleted.extend(&self.unfinished);
        let mut problems = Vec::new();
        for id in deleted {
            problems.extend(self.erase(id).map_or_else(|e| vec![e.0], |d| d.left));
        }
        for id in kept {
            problems.extend(self.keep_transcripts(id).err().map(|e| e.0));
        }
        Ok(problems)
    }

    /// The person asked to delete this chat, now or before the app was closed.
    fn erase(&mut self, chat: i64) -> Result<Deleted> {
        // Waits for its turn to write first, because the core never takes a deletion back.
        let t = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Action::Delete(permit) = decide(&mut self.rules, Ask::UserDelete { chat: chat as u64 }) else {
            return Err(Error("This chat is still running.".into()));
        };
        self.unfinished.retain(|c| *c != chat);
        if let Err(e) = wipe(t, &permit) {
            self.unfinished.push(chat);
            return Err(e);
        }
        self.remove_files(permit)
    }

    /// Removes the files of a chat whose text is gone, and then the last trace of it.
    fn remove_files(&mut self, permit: DeletePermit) -> Result<Deleted> {
        let chat = permit.chat() as i64;
        let mut left = Vec::new();
        let mut paths = vec![self.kept(chat), self.working(chat)];
        for s in self.sessions(chat)? {
            let (found, unreadable) = self.claude.traces(&s);
            paths.extend(found);
            left.extend(unreadable.into_iter().map(|e| e.0));
            left.extend(self.claude.forget_prompts(&s).err().map(|e| e.0));
        }
        left.extend(paths.iter().filter_map(|p| files::remove(p).err()).map(|e| e.0));
        let mut q = self.db.prepare("SELECT id FROM threads WHERE chat = ? ORDER BY id")?;
        let threads = q.query_map([chat], |r| r.get::<_, i64>(0))?;
        let threads = threads.map(|t| t.map(|t| t as u64)).collect::<rusqlite::Result<_>>()?;
        drop(q);
        // The chat stays marked as deleted until its text is really gone from the database files too.
        left.extend(store::settle(&self.db).err().map(|e| e.0));
        if left.is_empty() {
            let t = self.db.transaction()?;
            t.execute("DELETE FROM threads WHERE chat = ?", [chat])?;
            t.execute("DELETE FROM sessions WHERE chat = ?", [chat])?;
            t.execute("DELETE FROM chats WHERE id = ?", [chat])?;
            t.commit()?;
            let _ = store::settle(&self.db); // Only numbers are left in the side file by now.
        }
        Ok(Deleted { threads, left })
    }

    /// Nothing is running this chat, and everything that happened in it is saved.
    fn at_rest(&mut self, chat: i64) -> Result<()> {
        self.not_running(chat)?;
        let mut finished = Vec::new();
        for r in self.running.values_mut().filter(|r| r.chat == chat) {
            r.save(&self.db, &mut self.rules)?;
            finished.push(r.thread);
        }
        finished.into_iter().for_each(|thread| self.finish(thread));
        Ok(())
    }

    fn not_running(&self, chat: i64) -> Result<()> {
        if self.running.values().any(|r| r.chat == chat && !r.ended) {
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

/// The only place that deletes the text of a chat. The permit can only come from the proven core.
fn wipe(t: Transaction, permit: &DeletePermit) -> Result<()> {
    let chat = permit.chat() as i64;
    t.execute("UPDATE chats SET title = '', folder = '', deleted = 1 WHERE id = ?", [chat])?;
    t.execute("DELETE FROM entries WHERE chat = ?", [chat])?;
    t.execute("UPDATE sessions SET folder = '' WHERE chat = ?", [chat])?;
    Ok(t.commit()?)
}

fn gone() -> Error {
    Error("This chat no longer exists.".into())
}

/// The part of a text around the first word that is found in it, on one line. The words are folded.
fn around(text: &str, words: &[String]) -> String {
    const BEFORE: usize = 40;
    const ALL: usize = 160;
    // Folding can change how many letters there are, so remember where each one came from. A letter goes
    // together with the marks after it.
    let letters: Vec<char> = text.chars().collect();
    let (mut folded, mut origin) = (String::new(), Vec::new());
    let mut i = 0;
    while i < letters.len() {
        let mut end = i + 1;
        while letters.get(end).is_some_and(|c| store::is_mark(*c)) {
            end += 1;
        }
        let one = store::fold(&letters[i..end].iter().collect::<String>());
        origin.extend(std::iter::repeat_n(i, one.len()));
        folded.push_str(&one);
        i = end;
    }
    let first = words.iter().find_map(|w| folded.find(w.as_str())).and_then(|at| origin.get(at).copied());
    let from = first.unwrap_or(0).saturating_sub(BEFORE);
    let to = letters.len().min(from + ALL);
    let part: String = letters[from..to].iter().collect();
    let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
    let mark = |cut| if cut { "…" } else { "" };
    format!("{}{part}{}", mark(from > 0), mark(to < letters.len()))
}
