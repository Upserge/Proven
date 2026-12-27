//! Hosts the notes that the chats in a folder share. Like the history, it has a thread of its own.
//!
//! What each running chat should be told next is worked out in advance and kept with its thread, so
//! that a message from the person never waits for a disk.
use crate::engine::Engine;
use crate::files::{private_folder, Projects};
use crate::record;
use proven_core::memory::{self, Action, Grants, ReadPermit};
use proven_link::{Author, NoteStatus};
use proven_memory::{Chat, Error, Fact, Memory, Saved, Status, Update};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Weak;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Error>;
type Job = Box<dyn FnOnce(&mut Host) -> Result<()> + Send>;

#[derive(Clone)]
pub struct Notes(Sender<Job>);

/// Its other end, until the engine is there.
pub struct Todo(Receiver<Job>);

/// How long to wait for a background process that is just ending to let go of the file.
const PATIENCE: Duration = Duration::from_secs(5);

/// A name that no tool has. The memory counts what it does not know as reading from outside.
const UNKNOWN: &str = "unknown";

struct Host {
    home: PathBuf,
    memory: Memory,
    /// `None` only while a decision is being made. If that were ever interrupted, nothing could be read
    /// again.
    grants: Option<Grants>,
    projects: Projects,
    engine: Weak<Engine>,
    /// Chats, by number, that used a tool which could not be written down. They may have read something
    /// from outside, so until it is written down they save nothing.
    unsaid: BTreeMap<u64, Chat>,
}

/// The chats that a change is about.
#[derive(Clone, Copy)]
enum Of {
    Project(u64),
    Chat(Chat),
}

fn open(folder: &Path) -> std::result::Result<Memory, String> {
    private_folder(folder).map_err(|e| e.to_string())?;
    let until = Instant::now() + PATIENCE;
    loop {
        match Memory::open(folder) {
            Err(Error::Storage(_)) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            done => return done.map_err(|e| e.to_string()),
        }
    }
}

impl Todo {
    pub fn run(self, home: PathBuf, engine: Weak<Engine>) -> std::io::Result<()> {
        std::thread::Builder::new().name("notes".into()).spawn(move || {
            let tell = |problem: Option<String>| {
                if let Some(e) = engine.upgrade() {
                    e.notes_trouble(problem);
                }
            };
            let opened =
                Projects::load(&home).and_then(|projects| Ok((projects, open(&home.join("memory"))?)));
            let (projects, memory) = match opened {
                Ok(o) => o,
                // Every job is dropped from here on, and whoever waits for one is told.
                Err(e) => return tell(Some(format!("Chats do not share notes: {e}"))),
            };
            let engine = Weak::clone(&engine);
            let grants = Some(memory::new());
            let mut host = Host { home, memory, grants, projects, engine, unsaid: BTreeMap::new() };
            let mut failed = false;
            let folders: Vec<_> = host.projects.all().map(|(_, n)| n).collect();
            let first: Job = Box::new(move |h| folders.into_iter().try_for_each(|n| h.count(n)));
            for job in std::iter::once(first).chain(self.0) {
                match host.catch_up().and(job(&mut host)) {
                    Err(e) => {
                        failed = true;
                        tell(Some(format!("The shared notes have a problem: {e}")));
                    }
                    Ok(()) if failed && host.unsaid.is_empty() => {
                        failed = false;
                        tell(None);
                    }
                    Ok(()) => {}
                }
            }
        })?;
        Ok(())
    }
}

/// The memory cannot be used. Everything else is a mistake that whoever asked can put right.
fn broken(e: &Error) -> bool {
    matches!(e, Error::Storage(_) | Error::Damaged | Error::Newer)
}

impl Host {
    /// Writes down what could not be written down before.
    fn catch_up(&mut self) -> Result<()> {
        for (n, chat) in std::mem::take(&mut self.unsaid) {
            if let Err(e) = self.memory.used_tool(chat, UNKNOWN, &Value::Null) {
                self.unsaid.insert(n, chat);
                // The job itself may still work, and says so if it does not.
                drop(e);
            }
        }
        Ok(())
    }

    /// Makes a change, and works out again what the running chats that it is about should be told. In the
    /// meantime they are told nothing, so that none is given a note that has just been removed.
    fn change<T>(&mut self, of: Of, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let Some(engine) = self.engine.upgrade() else { return f(self) };
        let chats = engine.take_notes(|c| match of {
            Of::Project(p) => c.project == p,
            Of::Chat(one) => *c == one,
        });
        let done = f(self);
        let mut problem = Ok(());
        for (thread, chat) in chats {
            match self.next(chat) {
                Ok(update) => engine.give_notes(thread, update),
                Err(e) => problem = Err(e),
            }
        }
        if let Of::Project(p) = of {
            problem = problem.and(self.count(p));
        }
        let done = done?;
        problem.map(|()| done)
    }

    /// Shows the person how many notes of a project wait for them.
    fn count(&mut self, project: u64) -> Result<()> {
        let waiting = self.memory.list(project)?.iter().filter(|f| f.status == Status::Waiting).count();
        let folder = self.projects.all().find(|(_, n)| *n == project).map(|(f, _)| f.clone());
        if let (Some(engine), Some(folder)) = (self.engine.upgrade(), folder) {
            engine.notes_waiting(folder, u32::try_from(waiting).unwrap_or(u32::MAX));
        }
        Ok(())
    }

    fn next(&mut self, chat: Chat) -> Result<Option<Update>> {
        let Self { memory, grants, .. } = self;
        memory.next_update(chat, &mut |reader, owner| may_read(grants, reader, owner))
    }

    /// A tool of a chat was used. Unless the memory knows, the chat may not save anything.
    fn used(&mut self, chat: Chat, tool: &str, input: &Value) -> Result<()> {
        let said = self.memory.used_tool(chat, tool, input);
        if said.is_err() {
            self.unsaid.insert(chat.id, chat);
        }
        said
    }

    fn answer(&mut self, thread: u64, ask: u64, chat: Chat, tool: &str, input: &Value) -> Result<()> {
        let Some(engine) = self.engine.upgrade() else { return Ok(()) };
        let sorry = |engine: &Engine| {
            engine.reply(thread, ask, "The project's notes cannot be used at the moment.", true);
        };
        if self.unsaid.contains_key(&chat.id) {
            sorry(&engine);
            return Ok(());
        }
        // Only `remember` changes what others are told. They have it before this chat hears that it is saved.
        let of = if tool == "recall" { Of::Chat(chat) } else { Of::Project(chat.project) };
        let answer = self.change(of, |h| {
            let Self { memory, grants, .. } = h;
            memory.answer(chat, tool, input, &mut |r, o| may_read(grants, r, o))
        });
        let answer = answer.inspect_err(|_| sorry(&engine))?;
        if engine.reply(thread, ask, &answer.text, answer.failed) {
            self.change(Of::Chat(chat), |h| h.memory.delivered(answer))?;
        }
        Ok(())
    }

    fn project(&self, folder: &str) -> Result<u64> {
        self.projects.get(folder).ok_or(Error::NoSuchFact)
    }
}

fn may_read(grants: &mut Option<Grants>, reader: u64, owner: u64) -> Option<ReadPermit> {
    let (g, action) = memory::step(grants.take()?, memory::Event::Read { reader, owner });
    *grants = Some(g);
    match action {
        Action::Read(permit) => Some(permit),
        Action::Nothing | Action::Refuse => None,
    }
}

/// How a chat that starts now has been until now.
pub struct Past {
    /// The first thread that ran it. Unlike a saved chat's number, a thread's is never used again.
    pub first: u64,
    /// Other threads that ran it.
    pub threads: Vec<u64>,
    /// `claude` will not remember what was said.
    pub forgotten: bool,
}

impl Notes {
    pub fn new() -> (Self, Todo) {
        let (jobs, todo) = channel();
        (Self(jobs), Todo(todo))
    }

    /// Asks something and waits. Never call this while holding `All`: the other side needs that too.
    fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Host) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, String> {
        let (answer, wait) = channel();
        let job: Job = Box::new(move |h| {
            let done = f(h);
            let problem = done.as_ref().err().filter(|e| broken(e)).map(|e| Error::Storage(e.to_string()));
            let _ = answer.send(done.map_err(|e| e.to_string()));
            problem.map_or(Ok(()), Err)
        });
        let gone = "The shared notes are not available.";
        self.0.send(job).map_err(|_| gone)?;
        wait.recv().map_err(|_| gone)?
    }

    fn tell(&self, job: impl FnOnce(&mut Host) -> Result<()> + Send + 'static) {
        // If the notes have stopped, that has been reported already.
        let _ = self.0.send(Box::new(job));
    }

    /// A chat is about to start in this folder. Returns what to tell it first.
    pub fn begin(&self, folder: &str, past: Past) -> std::result::Result<(Chat, Option<Update>), String> {
        let folder = folder.to_owned();
        self.ask(move |h| {
            let project = h.projects.number(&folder, &h.home).map_err(|e| Error::Storage(e.to_string()))?;
            let chat = Chat { id: past.first, project };
            for t in past.threads {
                // If that cannot be found out, it counts too.
                if record::ran_without_notes(&h.home, t).unwrap_or(true) {
                    h.memory.used_tool(chat, UNKNOWN, &Value::Null)?;
                }
            }
            if past.forgotten {
                h.memory.context_lost(chat)?;
            }
            Ok((chat, h.next(chat)?))
        })
    }

    /// Claude uses a tool that is not one of the memory's own.
    pub fn used(&self, chat: Chat, tool: String, input: Value) {
        self.tell(move |h| h.used(chat, &tool, &input));
    }

    /// Claude calls one of the memory's own tools.
    pub fn answer(&self, thread: u64, ask: u64, chat: Chat, tool: &'static str, input: Value) {
        self.tell(move |h| h.answer(thread, ask, chat, tool, &input));
    }

    /// `claude` has been given this.
    pub fn delivered(&self, chat: Chat, update: Update) {
        self.tell(move |h| h.change(Of::Chat(chat), |h| h.memory.delivered(update)));
    }

    /// `claude` no longer remembers what was said, or may not have received it.
    pub fn forgotten(&self, chat: Chat) {
        self.tell(move |h| h.change(Of::Chat(chat), |h| h.memory.context_lost(chat)));
    }

    /// Everything the person can look at.
    pub fn list(&self, folder: String) -> std::result::Result<Vec<Fact>, String> {
        self.ask(move |h| h.projects.get(&folder).map_or(Ok(vec![]), |p| h.memory.list(p)))
    }

    pub fn save(
        &self,
        folder: String,
        text: String,
        replaces: Option<u64>,
    ) -> std::result::Result<u64, String> {
        self.ask(move |h| {
            let p = h.projects.number(&folder, &h.home).map_err(|e| Error::Storage(e.to_string()))?;
            h.change(Of::Project(p), |h| h.memory.save_for_person(p, &text, replaces)).map(number)
        })
    }

    pub fn approve(
        &self,
        folder: String,
        note: u64,
        replaces: Option<u64>,
        text: Option<String>,
    ) -> std::result::Result<u64, String> {
        self.ask(move |h| {
            let p = h.project(&folder)?;
            h.change(Of::Project(p), |h| match text {
                Some(text) => h.memory.approve_as(p, note, replaces, &text).map(number),
                None => h.memory.approve(p, note, replaces).map(|()| note),
            })
        })
    }

    pub fn remove(&self, folder: String, note: u64, shown: NoteStatus) -> std::result::Result<(), String> {
        let shown = match shown {
            NoteStatus::Waiting => Status::Waiting,
            NoteStatus::InUse => Status::InUse,
            NoteStatus::Replaced => Status::Replaced,
        };
        self.ask(move |h| {
            let p = h.project(&folder)?;
            h.change(Of::Project(p), |h| h.memory.remove(p, note, shown))
        })
    }
}

fn number(s: Saved) -> u64 {
    match s {
        Saved::InUse(n) | Saved::Waits(n) | Saved::Already(n) => n,
    }
}

/// `chat` finds the saved chat that a thread belongs to.
pub fn shown(f: Fact, chat: impl Fn(u64) -> Option<u64>) -> proven_link::Note {
    proven_link::Note {
        note: f.id,
        text: f.text,
        from: f.chat.map_or(Author::Person, |thread| Author::Chat(chat(thread))),
        at: u64::try_from(f.saved_at).unwrap_or(0).saturating_mul(1000),
        status: match f.status {
            Status::Waiting => NoteStatus::Waiting,
            Status::InUse => NoteStatus::InUse,
            Status::Replaced => NoteStatus::Replaced,
        },
        replaces: f.replaces,
        replaced_by: f.replaced_by,
    }
}
