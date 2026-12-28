//! Hosts the notes that the chats in a folder share. Like the history, it has a thread of its own.
//!
//! What each running chat should be told next is worked out in advance and kept with its thread, so
//! that a message from the person never waits for a disk.
use crate::engine::Engine;
use crate::files::{private_folder, Projects};
use crate::team::Report;
use proven_core::facts::PassPermit;
use proven_core::memory::{self, Action, Grants, ReadPermit};
use proven_core::project::MessagePermit;
use proven_harness::protocol::is_ours;
use proven_link::{Author, NoteStatus};
use proven_memory::{Chat, Error, Fact, Memory, Saved, Status, Update};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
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

/// How long to wait before something is tried again.
const AGAIN: Duration = Duration::from_secs(5);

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
    /// What could not be written down yet, by chat.
    owed: BTreeMap<u64, Owed>,
    /// What went wrong beside the job itself.
    problem: Option<Error>,
}

struct Owed {
    chat: Chat,
    /// It may have read something from outside. Until that is written down, it saves nothing.
    mark: bool,
    /// It no longer remembers what it was told.
    forgotten: bool,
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
            let mut host =
                Host { home, memory, grants, projects, engine, owed: BTreeMap::new(), problem: None };
            let mut failed = false;
            let count = || -> Job {
                Box::new(|h| {
                    let folders: Vec<_> = h.projects.all().map(|(_, n)| n).collect();
                    folders.into_iter().try_for_each(|n| h.count(n))
                })
            };
            let mut next = Some(count());
            loop {
                let job = match next.take().map_or_else(|| self.0.recv_timeout(AGAIN), Ok) {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) if failed => count(),
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                host.catch_up();
                let done = job(&mut host);
                match done.and(host.problem.take().map_or(Ok(()), Err)) {
                    Err(e) => {
                        failed = true;
                        tell(Some(format!("The shared notes have a problem: {e}")));
                    }
                    Ok(()) if failed && host.owed.is_empty() => {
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
    /// Writes down what could not be written down before. What is still owed keeps the problem in sight.
    fn catch_up(&mut self) {
        for (n, mut o) in std::mem::take(&mut self.owed) {
            let done = self.change(Of::Chat(o.chat), |h| {
                if o.mark {
                    h.memory.used_tool(o.chat, UNKNOWN, &Value::Null)?;
                    o.mark = false;
                }
                if o.forgotten {
                    h.memory.context_lost(o.chat)?;
                    o.forgotten = false;
                }
                Ok(())
            });
            if done.is_err() {
                self.owed.insert(n, o);
            }
        }
    }

    fn owe(&mut self, chat: Chat) -> &mut Owed {
        self.owed.entry(chat.id).or_insert(Owed { chat, mark: false, forgotten: false })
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
        for (thread, chat) in chats {
            match self.next(chat) {
                Ok(update) => engine.give_notes(thread, update),
                // The change itself may be done, so this is not its result.
                Err(e) => {
                    self.problem = Some(e);
                    self.owe(chat);
                }
            }
        }
        if let Of::Project(p) = of {
            if let Err(e) = self.count(p) {
                self.problem = Some(e);
            }
        }
        done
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
            self.owe(chat).mark = true;
        }
        said
    }

    fn answer(&mut self, thread: u64, ask: u64, chat: Chat, tool: &str, input: &Value) -> Result<()> {
        let Some(engine) = self.engine.upgrade() else { return Ok(()) };
        let sorry = |engine: &Engine| {
            engine.reply(thread, ask, "The project's notes cannot be used at the moment.", true);
        };
        if self.owed.get(&chat.id).is_some_and(|o| o.mark) {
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

    /// Asks whether one chat may write to another, and marks the receiver if the sender is marked.
    fn pass(&mut self, from: Chat, to: Chat) -> Result<Option<PassPermit>> {
        // It may have read something that is not written down yet.
        if self.owed.get(&from.id).is_some_and(|o| o.mark) {
            return Err(Error::Storage("what a chat read is not written down yet".into()));
        }
        self.change(Of::Chat(to), |h| h.memory.message(from, to))
    }

    /// Says how many threads had run this chat when one last ended as it should.
    fn closed(&self, chat: u64) -> PathBuf {
        self.home.join("memory").join("closed").join(chat.to_string())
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
    /// How many threads ran it, without this one.
    pub runs: u64,
    /// Something was said to it outside this app, or that is not known.
    pub others: bool,
    /// `claude` will not remember what was said.
    pub forgotten: bool,
}

/// Commands of `claude`'s own that bring nothing into a chat from outside.
const COMMANDS: &[&str] = &["/clear", "/compact", "/context", "/cost", "/usage"];

/// Can this message bring something into the chat that no tool use tells of? A command can run programs
/// or ask a connected tool server, and so can a mention such as `@server:page`.
pub fn brings_more(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or_default();
    // `/home/me/file` is not a command, but `/apps/web:deploy` can be a skill in a subfolder.
    let command = first.strip_prefix('/').is_some_and(|name| !name.contains('/') || name.contains(':'));
    let mention = |word: &str| {
        // In `me@example.com:` it is not a mention.
        let word = word.trim_start_matches(|c: char| c != '@' && !c.is_alphanumeric());
        let Some(what) = word.strip_prefix('@').map(|w| w.trim_start_matches('"')) else { return false };
        // `@C:\file` is a file, and `@\\server\file` is one on another computer.
        what.starts_with(r"\\")
            || what.starts_with("//")
            || what.split_once(':').is_some_and(|(server, page)| server.len() > 1 && !page.is_empty())
    };
    (command && !COMMANDS.contains(&first)) || text.split_whitespace().any(mention)
}

/// Is this message in a transcript from this app, or one that brings nothing in, whoever sent it? `claude`
/// 2.1.128 does not keep our ID for its own commands.
pub fn known(id: &str, text: &str) -> bool {
    let command = || {
        let (name, rest) = text.strip_prefix("<command-name>")?.split_once("</command-name>")?;
        rest.trim_start().starts_with("<command-message>").then_some(name)
    };
    is_ours(id) || command().is_some_and(|c| COMMANDS.contains(&c))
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

    /// A chat is about to start in this folder. Once it has, `refresh` works out what to tell it.
    pub fn begin(&self, folder: &str, past: Past) -> std::result::Result<Chat, String> {
        let folder = folder.to_owned();
        self.ask(move |h| {
            let project = h.projects.number(&folder, &h.home).map_err(|e| Error::Storage(e.to_string()))?;
            let chat = Chat { id: past.first, project };
            let ended =
                || std::fs::read_to_string(h.closed(chat.id)).is_ok_and(|n| n == past.runs.to_string());
            let unseen = past.others || (past.runs > 0 && !ended());
            if unseen {
                h.memory.used_tool(chat, UNKNOWN, &Value::Null)?;
            }
            if past.forgotten || unseen {
                h.memory.context_lost(chat)?;
            }
            // Refused if the chat belongs to another folder.
            h.next(chat).map(|_| chat)
        })
    }

    /// A main chat has started this chat.
    pub fn join(&self, main: Chat, chat: Chat) -> std::result::Result<(), String> {
        let joined = self.ask(move |h| h.memory.started(main, chat))?;
        joined.then_some(()).ok_or_else(|| "a chat that was started by another one cannot start more".into())
    }

    /// Which of these chats, by their numbers here, count as having read from outside? One that nothing is
    /// known about is not in the answer.
    pub fn marked(&self, chats: Vec<u64>) -> std::result::Result<HashMap<u64, bool>, String> {
        self.ask(move |h| {
            let mut all = HashMap::new();
            for chat in chats {
                let owed = h.owed.get(&chat).is_some_and(|o| o.mark).then_some(true);
                if let Some(marked) = owed.map_or_else(|| h.memory.marked(chat), |o| Ok(Some(o)))? {
                    all.insert(chat, marked);
                }
            }
            Ok(all)
        })
    }

    /// One chat writes to another.
    pub fn pass(&self, from: Chat, to: Chat) -> std::result::Result<PassPermit, String> {
        self.ask(move |h| h.pass(from, to))?
            .ok_or_else(|| "these two chats cannot write to each other".into())
    }

    /// The same for a chat's last reply, which goes to thread `to` once everything that the chat read before
    /// is written down.
    pub fn report(&self, to: u64, chat: u64, main: Chat, one: MessagePermit, report: Report) {
        self.tell(move |h| {
            let pass = h.pass(report.from(), main);
            let (pass, problem) = match pass {
                Ok(pass) => (pass, Ok(())),
                Err(e) => (None, Err(e)),
            };
            if let Some(engine) = h.engine.upgrade() {
                engine.arrive(to, chat, one, pass, report);
            }
            problem
        });
    }

    /// Works out what to tell this chat next, and waits for it.
    pub fn refresh(&self, chat: Chat) {
        // A problem is shown to the person by the other side.
        let _ = self.ask(move |h| h.change(Of::Chat(chat), |_| Ok(())));
    }

    /// The thread that ran this chat has ended, and all it did is written down. It was number `run` of those
    /// that ran it. If there are more when the chat goes on, then one ran without the notes, or this app
    /// ended before it could say so. Nobody knows what the chat read then.
    pub fn closed(&self, chat: Chat, run: u64) {
        self.tell(move |h| {
            if !h.owed.contains_key(&chat.id) {
                let file = h.closed(chat.id);
                let folder = file.parent().unwrap_or(&h.home);
                // Without it, the chat only shares less.
                let _ = private_folder(folder).and_then(|()| std::fs::write(&file, run.to_string()));
            }
            Ok(())
        });
    }

    /// Waits until everything so far is written down.
    pub fn finish(&self) {
        let _ = self.ask(|_| Ok(()));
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
        self.tell(move |h| {
            let done = h.change(Of::Chat(chat), |h| h.memory.context_lost(chat));
            if done.is_err() {
                h.owe(chat).forgotten = true;
            }
            done
        });
    }

    /// The person sent something that can bring more into the chat than its tools tell of.
    pub fn brought_more(&self, chat: Chat) {
        self.used(chat, UNKNOWN.into(), Value::Null);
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
