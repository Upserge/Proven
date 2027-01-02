//! All threads, and what the person decided about them.
use crate::days::Days;
use crate::files::{Decisions, Trusted};
use crate::keeper::Keeper;
use crate::log::Log;
use crate::notes::{self, Notes, Past};
use crate::record::{now, Entry, Record, Removal};
use crate::team::{self, Report};
use proven_core::chats::{self, ChatPermit, Chats};
use proven_core::modes;
use proven_core::project::{self, Project, StartPermit};
use proven_harness::look::{self, look};
use proven_harness::session::{First, Options, Session, Tool, Tools, Update};
use proven_harness::text;
use proven_history::{ChatId, Reopen};
use proven_link::{
    Card, Effort, Event, Found, Limit, Look, Message, Mode, Reading, Reply, Request, Span, State, Status,
    Team, RUNNING, UNHEARD,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Threads that may run in one folder at the same time.
const LIMIT: u32 = 16;
/// Messages that the chats in one folder may send each other before the person has to say something.
pub const MESSAGES: u32 = 50;
/// Memory for recent events.
const LOG: usize = 16 << 20;
/// Saved chats or entries in one answer.
const MOST: u32 = 500;

pub struct Engine {
    home: PathBuf,
    all: Mutex<All>,
    changed: Condvar,
    pub history: Keeper,
    pub notes: Notes,
    /// How `claude` saves and reads notes.
    tools: Arc<Tools>,
    /// The same, and how it reaches other chats, for a chat that was started by another one.
    team_tools: Arc<Tools>,
    /// The same, and how it starts and ends others, for the main chat of a project.
    main_tools: Arc<Tools>,
}

/// Everything that changes. A slow disk or a new `claude` can hold this for a moment, but never a
/// window: sending happens without it.
pub struct All {
    desks: BTreeMap<String, Desk>,
    pub threads: BTreeMap<u64, Thread>,
    next_thread: u64,
    /// `None` only while a decision is being made. If that were ever interrupted, no chat could be
    /// opened again.
    chats: Option<Chats>,
    /// Our own number for each session ID and each saved chat.
    chat_numbers: HashMap<String, u64>,
    decisions: Decisions,
    looks: u64,
    trouble: Option<String>,
    history_trouble: Option<String>,
    notes_trouble: Option<String>,
    /// How many wait for the person, by folder.
    notes_waiting: BTreeMap<String, u32>,
    /// Chats whose session could not be resumed. Next time their saved text is used instead.
    retell: HashSet<u64>,
    history: Keeper,
    /// By the number of the chat that has something to say to its main chat.
    pub reports: BTreeMap<u64, Report>,
    /// How many are on their way to a main chat. They come back if it has just ended.
    pub passing: usize,
    limits: BTreeMap<Span, Limit>,
    /// `None` if what was kept could not be read. Then it is left alone.
    days: Option<Days>,
    days_trouble: Option<String>,
    pub log: Log,
    /// Goes up when something changed that no event tells.
    pub version: u64,
    pub windows: usize,
    /// Requests under way that wait for a disk.
    pub slow: usize,
    pub quitting: bool,
}

/// One folder.
pub struct Desk {
    /// `None` only while a decision is being made. If that were ever interrupted, nothing could be
    /// started here again.
    project: Option<Project>,
    look: Option<(u64, look::Look)>,
}

pub struct Thread {
    pub folder: String,
    pub chat: Option<u64>,
    pub team: Team,
    /// What the chat was called when this began. Only known for one that another chat started.
    pub title: String,
    /// The model it was started with.
    pub model: Option<String>,
    /// The person ended it, so its main chat is not told that it is done.
    pub quiet: bool,
    /// Its main chat is not told of the end of the turn that runs now.
    pub hush: Option<Hush>,
    /// For each message that may not have been answered yet, whether the person said it.
    asked: VecDeque<bool>,
    /// Claude did something in the turn that runs now.
    did: bool,
    /// How the last turn ended, in words for its main chat.
    pub outcome: &'static str,
    /// What Claude said since its last step in this turn. `reply` is what a window shows as one piece.
    last: String,
    /// It continues an earlier session.
    resumed: bool,
    /// The chat has something in it.
    used: bool,
    pub session: Session,
    /// It has been told to end. It stays here until it really has, because until then it must be
    /// recognised as claude's.
    pub ending: bool,
    session_id: Option<String>,
    chats: Vec<ChatPermit>,
    /// The chat's name in the shared notes. `None` if it has no part in them.
    pub member: Option<proven_memory::Chat>,
    /// What to tell it with the next message.
    notes: Option<proven_memory::Update>,
    /// The saved text of the chat, to be said in front of the first message.
    recap: Option<String>,
    /// Messages that it may not have read yet.
    unread: u32,
    /// How many threads have run its chat, with this one.
    run: u64,
    ready: bool,
    working: bool,
    /// As `claude` last said, like the two below.
    mode: Mode,
    pub effort: Option<Effort>,
    context: Option<(u64, u64)>,
    cards: Vec<Card>,
    reply: Option<Reading>,
    record: Record,
}

/// The model and the effort that the person chose.
pub type How = (Option<String>, Option<Effort>);
type Answer = Result<Reply, String>;

/// Why a main chat does not hear of a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hush {
    /// The person stopped it.
    Interrupted,
    /// Claude only read the saved text of the chat.
    Retold,
}

/// Who starts a thread, and what that decides.
pub enum Begin {
    Person {
        mode: Mode,
        /// A new chat becomes the main chat of a project.
        main: bool,
    },
    /// Claude does, from this main chat.
    Claude { main: u64, title: String, mode: First },
}

/// Said after the saved text of a chat, when nothing else is to be said yet.
const WAIT: &str = "Do not act on this yet: reply only that you are ready to continue.";

const NOT_OPEN: &str = "That card is no longer open.";
const NOT_RUNNING: &str = "That thread is no longer running.";

impl Thread {
    /// Ends it now. This only gives the order, so it is quick enough to do while holding `All`, and
    /// nothing `claude` started can use the moment in between.
    pub fn end(&mut self) {
        self.ending = true;
        self.session.end();
    }

    pub fn status(&self) -> Status {
        match () {
            () if !self.cards.is_empty() => Status::Waiting,
            () if self.working => Status::Working,
            () if !self.ready => Status::Starting,
            () => Status::Idle,
        }
    }
}

impl Desk {
    pub fn decide(&mut self, e: project::Event) -> project::Action {
        let Some(p) = self.project.take() else { return project::Action::Refuse };
        let (p, action) = project::step(p, e);
        self.project = Some(p);
        action
    }

    fn start(&mut self) -> Option<StartPermit> {
        match self.decide(project::Event::StartThread) {
            project::Action::Start(permit) => Some(permit),
            _ => None,
        }
    }
}

impl All {
    /// A folder that is new here first hears what the person decided earlier.
    pub fn desk(&mut self, folder: &str) -> &mut Desk {
        let (stopped, trusted) = (self.decisions.stopped, self.decisions.trusted.contains_key(folder));
        self.desks.entry(folder.to_owned()).or_insert_with(|| {
            let mut d = Desk { project: Some(project::new(LIMIT, MESSAGES)), look: None };
            if stopped {
                d.decide(project::Event::StopAll);
            }
            if trusted {
                d.decide(project::Event::TrustFolder);
            }
            d
        })
    }

    fn chat(&mut self, e: chats::Event) -> chats::Action {
        let Some(c) = self.chats.take() else { return chats::Action::Busy };
        let (c, action) = chats::step(c, e);
        self.chats = Some(c);
        action
    }

    /// Takes hold of a chat, so that no other thread can run it.
    fn open_chat(&mut self, name: &str, thread: u64) -> Option<ChatPermit> {
        let next = self.chat_numbers.len() as u64 + 1;
        let chat = *self.chat_numbers.entry(name.to_owned()).or_insert(next);
        match self.chat(chats::Event::Open { chat, holder: thread }) {
            chats::Action::Opened(permit) => Some(permit),
            _ => None,
        }
    }

    fn close_chats(&mut self, held: Vec<ChatPermit>) {
        for p in held {
            self.chat(chats::Event::Close { chat: p.chat(), holder: p.holder() });
        }
    }

    /// Records an event and shows it to every window.
    pub fn emit(&mut self, thread: u64, event: Event) {
        let number = self.log.last() + 1;
        if let Some(t) = self.threads.get_mut(&thread) {
            match &event {
                Event::Text { text } => t.last.push_str(text),
                Event::Tool { .. } | Event::ContextLost {} | Event::TurnEnded { .. } => t.last.clear(),
                _ => {}
            }
            match &event {
                Event::Text { text } => {
                    let r = t.reply.get_or_insert_with(|| Reading { began: number, text: String::new() });
                    r.text.push_str(text);
                }
                Event::Said { .. }
                | Event::Passed { .. }
                | Event::Tool { .. }
                | Event::ContextLost {}
                | Event::TurnEnded { .. } => {
                    t.reply = None;
                }
                _ => {}
            }
        }
        if self.threads.get(&thread).is_some_and(|t| t.chat.is_some()) {
            self.history.save(thread, &event);
        }
        // Reply text belongs to the chat history. The record is about what was done.
        if !matches!(event, Event::Text { .. }) {
            if let Some(t) = self.threads.get_mut(&thread) {
                if let Err(e) = t.record.add(Entry::Event(&event)) {
                    self.trouble = Some(format!("The activity record could not be written: {e}"));
                    self.version += 1;
                }
            }
        }
        self.show(thread, event);
    }

    /// Shows an event to every window.
    fn show(&mut self, thread: u64, event: Event) {
        let number = self.log.last() + 1;
        // These types always become JSON, but if one did not, its number must still be used up.
        let line = serde_json::to_string(&Message::Event { number, thread, event }).unwrap_or_default();
        self.log.add(line);
    }

    fn save(&mut self, home: &Path) -> Result<(), String> {
        self.version += 1;
        self.decisions.save(home).map_err(|e| format!("Your decision could not be saved: {e}"))
    }

    pub fn state(&self) -> State {
        State {
            number: self.log.last(),
            stopped: self.decisions.stopped,
            trusted: self.decisions.trusted.keys().cloned().collect(),
            threads: self
                .threads
                .iter()
                .map(|(n, t)| proven_link::Thread {
                    thread: *n,
                    folder: t.folder.clone(),
                    chat: t.chat,
                    session: t.session_id.clone(),
                    status: t.status(),
                    mode: t.mode,
                    team: t.team,
                    effort: t.effort,
                    context: t.context,
                    cards: t.cards.clone(),
                    reply: t.reply.clone(),
                })
                .collect(),
            notes_waiting: self.notes_waiting.clone(),
            limits: self.limits.clone(),
            picture: self.days.as_ref().map(|d| d.picture(proven_link::today())),
            trouble: {
                let all = [&self.trouble, &self.history_trouble, &self.notes_trouble, &self.days_trouble];
                let all: Vec<_> = all.into_iter().flatten().map(String::as_str).collect();
                (!all.is_empty()).then(|| all.join("\n"))
            },
        }
    }

    pub fn idle(&self) -> bool {
        self.windows == 0 && self.threads.is_empty()
    }

    /// Is this process one that `claude` started? Such a process must not act for the person.
    pub fn owns(&self, pid: u32) -> bool {
        self.threads.values().any(|t| t.session.owns(pid))
    }

    pub fn stopped(&self) -> bool {
        self.decisions.stopped
    }

    pub fn running(&mut self, thread: u64) -> Result<&mut Thread, String> {
        self.threads.get_mut(&thread).filter(|t| !t.ending).ok_or_else(|| NOT_RUNNING.into())
    }
}

impl Engine {
    pub fn new(home: &Path) -> io::Result<Arc<Self>> {
        let (history, todo) = Keeper::new();
        let (notes, notes_todo) = Notes::new();
        let tools = |all: &[&[proven_memory::Tool]]| {
            let tools = all.iter().copied().flatten().map(|t| {
                Ok(Tool { name: t.name, description: t.description, input: serde_json::from_str(t.input)? })
            });
            let tools = tools.collect::<io::Result<_>>()?;
            io::Result::Ok(Arc::new(Tools::new("proven-memory", tools, home.join("tools.json"))))
        };
        let team_tools = tools(&[proven_memory::TOOLS, team::TALK])?;
        let main_tools = tools(&[proven_memory::TOOLS, team::TALK, team::LEAD])?;
        let tools = tools(&[proven_memory::TOOLS])?;
        let (decisions, trouble) = match Decisions::load(home) {
            Ok(d) => (d, None),
            // The person may have stopped everything, so that is what counts until they say otherwise.
            Err(e) => (
                Decisions { stopped: true, ..Decisions::default() },
                Some(format!("Your earlier decisions could not be read, so everything is stopped: {e}")),
            ),
        };
        let (days, days_trouble) = match Days::load(home) {
            Ok(d) => (Some(d), None),
            Err(e) => (None, Some(format!("Your pictures could not be read: {e}"))),
        };
        // Starting from the clock keeps numbers from being used again after a restart, so an old click
        // cannot reach a new thread or a new look. It stays below 2^53, the most that JSON is sure to
        // keep.
        let numbers = now().saturating_mul(1000);
        let all = All {
            desks: BTreeMap::new(),
            threads: BTreeMap::new(),
            next_thread: numbers,
            chats: Some(chats::new()),
            chat_numbers: HashMap::new(),
            decisions,
            looks: numbers,
            trouble,
            history_trouble: None,
            notes_trouble: None,
            notes_waiting: BTreeMap::new(),
            limits: BTreeMap::new(),
            days,
            days_trouble,
            retell: HashSet::new(),
            history: history.clone(),
            reports: BTreeMap::new(),
            passing: 0,
            log: Log::new(LOG),
            version: 0,
            windows: 0,
            slow: 0,
            quitting: false,
        };
        let (all, changed) = (Mutex::new(all), Condvar::new());
        let me = Arc::new(Self {
            home: home.to_owned(),
            all,
            changed,
            history,
            notes,
            tools,
            team_tools,
            main_tools,
        });
        todo.run(home.join("history"), Arc::downgrade(&me))?;
        notes_todo.run(home.to_owned(), Arc::downgrade(&me))?;
        Ok(me)
    }

    /// Finishes deletions that a crash interrupted.
    pub fn tidy(&self) {
        for removal in Removal::interrupted(&self.home) {
            self.settle(removal);
        }
    }

    /// Finishes a removal if the chat is gone, and calls it off if the chat is still there.
    fn settle(&self, removal: Removal) {
        let Some(thread) = removal.thread() else { return removal.cancel() };
        match self.history.ask(move |h| h.chat_of(thread)) {
            Ok(Some(_)) => removal.cancel(),
            Ok(None) => drop(removal.carry_out(&self.home)),
            // Tried again next time.
            Err(_) => {}
        }
    }

    /// Waits until everything that happened is saved.
    pub fn save_all(&self) {
        // An error has been shown to the person already, if there was anyone to see it.
        let _ = self.history.ask(|h| h.flush());
        self.notes.finish();
    }

    pub fn history_trouble(&self, problem: Option<String>) {
        let mut all = self.lock();
        all.history_trouble = problem;
        all.version += 1;
        drop(all);
        self.wake();
    }

    pub fn notes_trouble(&self, problem: Option<String>) {
        let mut all = self.lock();
        // A window asks for the notes after every change, so saying the same again would never end.
        if all.notes_trouble == problem {
            return;
        }
        all.notes_trouble = problem;
        all.version += 1;
        drop(all);
        self.wake();
    }

    /// Something about the notes of this folder changed.
    pub fn notes_waiting(&self, folder: String, waiting: u32) {
        let mut all = self.lock();
        if waiting == 0 {
            all.notes_waiting.remove(&folder);
        } else {
            all.notes_waiting.insert(folder, waiting);
        }
        all.version += 1;
        drop(all);
        self.wake();
    }

    /// Takes back what these chats would have been told next, and lists their threads.
    pub fn take_notes(&self, of: impl Fn(&proven_memory::Chat) -> bool) -> Vec<(u64, proven_memory::Chat)> {
        let mut all = self.lock();
        let some = all.threads.iter_mut().filter_map(|(n, t)| {
            let chat = t.member.filter(&of)?;
            t.notes = None;
            Some((*n, chat))
        });
        some.collect()
    }

    pub fn give_notes(&self, thread: u64, notes: Option<proven_memory::Update>) {
        if let Some(t) = self.lock().threads.get_mut(&thread) {
            t.notes = notes;
        }
    }

    /// Answers a call of one of our own tools. Returns false if `claude` no longer waits for it.
    pub fn reply(&self, thread: u64, ask: u64, text: &str, failed: bool) -> bool {
        self.lock().threads.get(&thread).is_some_and(|t| t.session.reply(ask, text, failed))
    }

    pub fn lock(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn wake(&self) {
        self.changed.notify_all();
    }

    pub fn wait<'a>(&self, all: MutexGuard<'a, All>) -> MutexGuard<'a, All> {
        self.changed.wait(all).unwrap_or_else(PoisonError::into_inner)
    }

    pub fn wait_for<'a>(&self, all: MutexGuard<'a, All>, most: Duration) -> MutexGuard<'a, All> {
        self.changed.wait_timeout(all, most).unwrap_or_else(PoisonError::into_inner).0
    }

    /// Does what the person asked.
    pub fn request(self: &Arc<Self>, r: Request) -> Answer {
        let done = Ok(Reply::Done {});
        let answer = match r {
            Request::Look { folder, program } => self.look(&folder, program.as_deref()),
            Request::Trust { folder, seen } => self.trust(&folder, seen).and(done),
            Request::Distrust { folder } => {
                let mut all = self.lock();
                all.desk(&folder).decide(project::Event::DistrustFolder);
                all.decisions.trusted.remove(&folder);
                all.save(&self.home).and(done)
            }
            Request::Start { folder, chat, model, effort, mode, main } => {
                self.start(&folder, chat, (model, effort), Begin::Person { mode, main })
            }
            Request::SetEffort { thread, effort } => {
                let mut all = self.lock();
                let t = all.running(thread)?;
                t.session.set_effort(effort.name()).then_some(()).ok_or(NOT_RUNNING.into()).and(done)
            }
            Request::Pictures {} => {
                Ok(Reply::Pictures(self.lock().days.as_ref().map(Days::all).unwrap_or_default()))
            }
            Request::SetMode { thread, mode } => self.set_mode(thread, mode).and(done),
            Request::KeepMode { chat, mode } => {
                let all = self.lock();
                let runs = |(_, t): &(&u64, &Thread)| t.chat == Some(chat) && !t.ending;
                let thread = all.threads.iter().find(runs).map(|(n, _)| *n);
                if thread.is_none() {
                    self.history.keep_mode(chat, mode as u8);
                }
                drop(all);
                // Its main chat was faster.
                thread.map_or(Ok(()), |t| self.set_mode(t, mode)).and(done)
            }
            Request::Say { thread, text } => self.say(thread, text).and(done),
            Request::Allow { thread, card, then } => self.answer(thread, card, Ok(then)).and(done),
            Request::Deny { thread, card, why } => self.answer(thread, card, Err(&why)).and(done),
            Request::Interrupt { thread } => {
                let mut all = self.lock();
                let t = all.running(thread)?;
                if t.working {
                    t.hush = Some(Hush::Interrupted);
                }
                t.session.stop();
                done
            }
            Request::Close { thread } => {
                let mut all = self.lock();
                all.running(thread)?.quiet = true;
                all.close(thread).and(done)
            }
            Request::End { thread } => {
                // Also when it is already closing, because it may be taking too long.
                let mut all = self.lock();
                let t = all.threads.get_mut(&thread).ok_or(NOT_RUNNING)?;
                t.quiet = true;
                t.end();
                done
            }
            Request::StopEverything {} => self.stop_everything().and(done),
            Request::Resume {} => {
                let mut all = self.lock();
                all.decisions.stopped = false;
                if let Err(e) = all.save(&self.home) {
                    // Still in force, as the file says.
                    all.decisions.stopped = true;
                    return Err(e);
                }
                for d in all.desks.values_mut() {
                    d.decide(project::Event::Resume);
                }
                done
            }
            Request::Chats { most, skip } => {
                let chats = self.history.ask(move |h| h.list(most.min(MOST), skip));
                chats.map(|c| Reply::Chats(c.into_iter().map(shown_chat).collect()))
            }
            Request::Search { words, most } => {
                let found = self.history.ask(move |h| h.search(&words, most.min(MOST)));
                found.map(|f| {
                    let one = |f: proven_history::Found| Found {
                        chat: shown_chat(f.chat),
                        entry: f.entry.map(|(n, words)| (n, text::reveal(&words))),
                    };
                    Reply::Found(f.into_iter().map(one).collect())
                })
            }
            Request::Entries { chat, before, most } => {
                let entries = self.history.ask(move |h| {
                    h.chat(ChatId(chat))?;
                    h.entries(ChatId(chat), before, most.min(MOST))
                });
                entries.map(|e| Reply::Entries(e.into_iter().map(shown_entry).collect()))
            }
            Request::RenameChat { chat, title } => {
                self.history.ask(move |h| h.rename(ChatId(chat), &title)).and(done)
            }
            Request::DeleteChat { chat } => self.delete(chat),
            Request::Notes { folder } => self.notes.list(folder).map(|all| {
                let chat = |t| self.history.ask(move |h| h.chat_of(t)).ok().flatten().map(|c| c.0);
                Reply::Notes(all.into_iter().map(|f| notes::shown(f, chat)).collect())
            }),
            Request::SaveNote { folder, text, replaces } => {
                if !self.lock().decisions.trusted.contains_key(&folder) {
                    return Err("You have not trusted this folder.".into());
                }
                self.notes.save(folder, text, replaces).map(|note| Reply::NoteSaved { note })
            }
            Request::ApproveNote { folder, note, replaces, text } => {
                self.notes.approve(folder, note, replaces, text).map(|note| Reply::NoteSaved { note })
            }
            Request::RemoveNote { folder, note, status } => self.notes.remove(folder, note, status).and(done),
            Request::Quit {} => {
                self.drop_lost_reports();
                let mut all = self.lock();
                // First, because more is lost with them.
                if !all.reports.is_empty() || all.passing > 0 {
                    Err(UNHEARD.into())
                } else if !all.threads.is_empty() {
                    Err(RUNNING.into())
                } else if all.slow > 0 {
                    Err("Still busy with earlier requests.".into())
                } else {
                    all.quitting = true;
                    done
                }
            }
            Request::MakeWay {} => {
                // Unlike after "Stop everything", chats can start again as soon as a new one runs.
                let mut all = self.lock();
                all.quitting = true;
                all.reports.clear();
                for t in all.threads.values_mut() {
                    t.quiet = true;
                    t.end();
                }
                done
            }
            Request::Bye {} => done,
        };
        self.wake();
        answer
    }

    fn look(&self, folder: &str, program: Option<&str>) -> Answer {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let found = look(Path::new(folder), program.map(Path::new), &path)?;
        // Requests name a folder by its text, so a name that text cannot hold would name another one.
        let folder = found.folder.to_str().ok_or("This folder's name cannot be used.")?.to_owned();
        let program = found.program.to_str().ok_or("This program's name cannot be used.")?.to_owned();
        for (what, name) in [("folder", &folder), ("program", &program)] {
            if text::reveal(name) != *name || name.contains(['\n', '\t']) {
                let shown = text::line(name);
                return Err(format!("This {what}'s name has hidden characters in it: {shown}"));
            }
        }
        let findings = found.findings.clone();
        let mut all = self.lock();
        let trusted = all.decisions.trusted.get(&folder) == trusted(&found).as_ref();
        let next = all.looks + 1;
        let desk = all.desk(&folder);
        let seen = match &desk.look {
            Some((seen, old)) if *old == found => *seen,
            _ => {
                desk.look = Some((next, found));
                next
            }
        };
        all.looks = all.looks.max(seen);
        Ok(Reply::Look(Look { folder, program, findings, seen, trusted }))
    }

    fn trust(&self, folder: &str, seen: u64) -> Result<(), String> {
        let mut all = self.lock();
        let found = match &all.desk(folder).look {
            Some((n, found)) if *n == seen => trusted(found),
            _ => return Err("This folder has changed since you were shown it. Look at it again.".into()),
        };
        let found = found.ok_or("This program's name cannot be used.")?;
        let before = all.decisions.trusted.insert(folder.to_owned(), found);
        if let Err(e) = all.save(&self.home) {
            match before {
                Some(b) => all.decisions.trusted.insert(folder.to_owned(), b),
                None => all.decisions.trusted.remove(folder),
            };
            return Err(e);
        }
        all.desk(folder).decide(project::Event::TrustFolder);
        Ok(())
    }

    pub fn start(self: &Arc<Self>, folder: &str, chat: Option<u64>, how: How, begin: Begin) -> Answer {
        let mut all = self.lock();
        if !all.decisions.trusted.contains_key(folder) {
            return Err("You have not trusted this folder.".into());
        }
        let chosen = matches!(begin, Begin::Person { .. });
        let (mode, by, title) = match begin {
            Begin::Person { mode, main } => {
                let mode = First::chosen(core_mode(mode)).ok_or("No mode was chosen.")?;
                (mode, if main { Team::Main } else { Team::Alone }, String::new())
            }
            Begin::Claude { main, title, mode } => (mode, Team::StartedBy(main), title),
        };
        self.may_accept_edits(folder, shown_mode(mode.mode()))?;
        let thread = all.next_thread;
        all.next_thread += 1;
        // Held from here on, so that nothing else can run, reopen or delete this chat meanwhile.
        let mut held = match chat {
            None => vec![],
            Some(c) => {
                vec![all.open_chat(&chat_name(c), thread).ok_or("Another thread is running this chat.")?]
            }
        };
        drop(all);
        let answer = self.prepare(thread, chat, folder, (by, title), &mut held).and_then(|mut from| {
            self.join_notes(thread, folder, &mut from);
            let new = from.chat.filter(|_| from.new);
            let (member, run) = (from.member, from.runs + 1);
            let started = self.launch(thread, folder, from, (how, mode, chosen), &mut held);
            if let (Ok(_), Some(chat)) = (&started, member) {
                // Only now, because a change made before the thread was there would have missed it.
                self.notes.refresh(chat);
            }
            if started.is_err() {
                // Nothing happened in it, so a new chat leaves no trace and an old one is free again.
                let _ = self.history.ask(move |h| {
                    h.record(thread, proven_history::Event::Ended)?;
                    new.map_or(Ok(()), |c| h.delete(ChatId(c)).map(drop))
                });
                if let (Some(member), None) = (member, new) {
                    self.notes.closed(member, run);
                }
            }
            started
        });
        if answer.is_ok() {
            // What other chats had to say while this one did not run.
            self.lock().send_reports(folder, &self.notes);
        }
        // Empty if the thread has them now.
        self.lock().close_chats(held);
        answer
    }

    /// The chat takes part in the notes of its folder. It can go on without them. The person is told.
    fn join_notes(&self, thread: u64, folder: &str, from: &mut From) {
        let joined = self.tools.write().map_err(|e| format!("claude cannot be told of them: {e}"));
        let joined = joined.and_then(|()| {
            let past = Past {
                first: from.first.unwrap_or(thread),
                runs: from.runs,
                others: from.others,
                forgotten: from.tell.is_some(),
            };
            self.notes.begin(folder, past)
        });
        match joined {
            Ok(chat) => from.member = Some(chat),
            Err(e) => from.alone = Some(format!("This chat has no part in the project's notes. {e}")),
        }
    }

    /// Finds out how to continue the chat, and starts saving.
    fn prepare(
        &self,
        thread: u64,
        chat: Option<u64>,
        folder: &str,
        (team, title): (Team, String),
        held: &mut Vec<ChatPermit>,
    ) -> Result<From, String> {
        let at = PathBuf::from(folder);
        let Some(chat) = chat else {
            // A new chat can go on without being saved. The person is told.
            let called = title.clone();
            let begun = self.history.ask_and_report(move |h| {
                let id = h.begin(thread, None, &at)?;
                let named = h.join(id, saved_team(team)).and_then(|()| match called.as_str() {
                    "" => Ok(()),
                    name => h.rename(id, name),
                });
                if let Err(e) = named {
                    // Otherwise it would count as running.
                    h.record(thread, proven_history::Event::Ended)?;
                    h.delete(id)?;
                    return Err(e);
                }
                Ok(id)
            });
            return match begun {
                Ok(ChatId(c)) => {
                    held.extend(self.lock().open_chat(&chat_name(c), thread));
                    Ok(From { chat: Some(c), new: true, team, title, ..From::default() })
                }
                // Another chat could neither write to it again nor hear from it.
                Err(e) if matches!(team, Team::StartedBy(_)) => Err(e),
                Err(_) => Ok(From::default()),
            };
        };
        let retell = self.lock().retell.contains(&chat);
        let (reopened, threads, others, saved) = self.history.ask(move |h| {
            let id = ChatId(chat);
            let threads = h.threads(id)?;
            let others = !h.only_known(id, &notes::known).unwrap_or(false);
            let how = if retell { Reopen::Recover(h.recover(id)?) } else { h.reopen(id, &at)? };
            let saved = h.chat(id)?;
            h.begin(thread, Some(id), &at)?;
            Ok((how, threads, others, saved))
        })?;
        let (resume, tell) = match reopened {
            Reopen::Resume(r) => (Some(r), None),
            Reopen::Recover(t) => (None, Some(t)),
        };
        let (first, runs) = threads.map_or((None, 0), |(first, runs)| (Some(first), runs));
        let (team, title) = (shown_team(saved.team), saved.title);
        Ok(From { chat: Some(chat), resume, tell, first, runs, others, team, title, ..From::default() })
    }

    /// Forgets what waits for a main chat that was deleted, because nobody can get it any more.
    fn drop_lost_reports(&self) {
        let mut mains: Vec<u64> = self.lock().reports.values().map(Report::main).collect();
        mains.sort_unstable();
        mains.dedup();
        for main in mains {
            // If that cannot be found out, it stays.
            if self.history.ask(move |h| h.has(ChatId(main))) == Ok(false) {
                self.lock().reports.retain(|_, r| r.main() != main);
            }
        }
    }

    fn delete(&self, chat: u64) -> Answer {
        let mut all = self.lock();
        // A number that no thread has, so that the chat is held by nobody else.
        let holder = all.next_thread;
        all.next_thread += 1;
        let held =
            all.open_chat(&chat_name(chat), holder).ok_or("A thread is running this chat. End it first.")?;
        all.reports.remove(&chat);
        drop(all);
        let ours = |thread| self.history.ask(move |h| h.chat_of(thread)).map(|c| c == Some(ChatId(chat)));
        let pictures = self.history.ask({
            let folder = self.home.join(proven_link::PICTURES);
            move |h| {
                let (mut all, mut before) = (vec![], None);
                loop {
                    let some = h.entries(ChatId(chat), before, MOST)?;
                    let Some(first) = some.first() else { return Ok(all) };
                    before = Some(first.id);
                    let said = some.iter().filter(|e| e.kind == proven_history::Kind::Said);
                    all.extend(said.flat_map(|e| pictures(&e.text, &folder)));
                }
            }
        });
        let removal = pictures.and_then(|pictures| Removal::plan(&self.home, chat, pictures, ours));
        let answer = match removal {
            Err(e) => {
                Err(format!("Nothing was deleted, because not all that belongs to it could be found: {e}"))
            }
            Ok(removal) => match self.history.ask(move |h| h.delete(ChatId(chat))) {
                Ok(deleted) => {
                    let mut left = deleted.left;
                    left.extend(removal.carry_out(&self.home));
                    // What was said in it may still be here, for windows that open later.
                    self.lock().log.clear();
                    Ok(Reply::Deleted { left })
                }
                Err(e) => {
                    self.settle(removal);
                    Err(e)
                }
            },
        };
        self.lock().close_chats(vec![held]);
        answer
    }

    /// Starts `claude`. Takes what is in `held` if that works. `chosen` says that the person chose the mode.
    fn launch(
        self: &Arc<Self>,
        thread: u64,
        folder: &str,
        from: From,
        ((model, effort), mode, chosen): (How, First, bool),
        held: &mut Vec<ChatPermit>,
    ) -> Answer {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let Some(agreed) = self.lock().decisions.trusted.get(folder).cloned() else {
            return Err("You have not trusted this folder.".into());
        };
        // Looked at again without holding anything up. The person agreed to what they were shown, not
        // to whatever is in the folder now.
        let now = look(Path::new(folder), Some(Path::new(&agreed.program)), &path);

        let mut all = self.lock();
        let found = match now {
            Ok(l)
                if l.folder.to_str() == Some(folder)
                    && trusted(&l) == all.decisions.trusted.get(folder).cloned() =>
            {
                l
            }
            other => {
                all.desk(folder).decide(project::Event::DistrustFolder);
                all.decisions.trusted.remove(folder);
                // Even if this is not saved, the next start looks again.
                let _ = all.save(&self.home);
                return Err(other.err().unwrap_or_else(|| {
                    "This folder has changed since you trusted it. Look at it again.".into()
                }));
            }
        };
        if all.quitting {
            return Err("The background process is ending. Try again.".into());
        }
        let mut record = Record::new(&self.home, thread).map_err(|e| {
            format!("Nothing was started, because the activity record cannot be written: {e}")
        })?;
        let Some(permit) = all.desk(folder).start() else {
            return Err(if all.decisions.stopped {
                "Everything is stopped. Resume first.".into()
            } else {
                format!("This folder already has {LIMIT} threads running.")
            });
        };

        let shown = shown_mode(mode.mode());
        let started = Event::Started {
            folder: folder.to_owned(),
            program: agreed.program,
            chat: from.chat,
            resume: from.resume.as_deref().map(text::line),
            findings: agreed.findings,
            notes: from.member.is_some(),
            mode: shown,
            team: from.team,
        };
        let (updates, from_claude) = channel();
        // One argument, so a name that starts with a dash cannot become an option.
        let effort = effort.map(|e| format!("--effort={}", e.name()));
        let extra = model.iter().map(|m| format!("--model={m}")).chain(effort).collect();
        let o = Options {
            program: found.program,
            folder: found.folder,
            path,
            resume: from.resume.clone(),
            extra,
            mode,
            settings: self.home.join("settings.json"),
            tools: from
                .member
                .map(|_| match from.team {
                    Team::Alone => &self.tools,
                    Team::StartedBy(_) => &self.team_tools,
                    Team::Main => &self.main_tools,
                })
                .cloned(),
        };
        let session = record.add_for_sure(Entry::Event(&started)).and_then(|()| {
            let me = Arc::clone(self);
            // Ready before `claude` is, so that a session never runs without anyone listening.
            std::thread::Builder::new()
                .name("thread".into())
                .spawn(move || me.follow(thread, from_claude))?;
            Session::start(permit, o, updates)
        });
        let session = match session {
            Ok(s) => s,
            Err(e) => {
                all.desk(folder).decide(project::Event::ThreadEnded);
                let text = format!("claude did not start: {e}");
                let _ = record.add(Entry::Event(&Event::Notice { text: text.clone() }));
                return Err(text);
            }
        };
        let t = Thread {
            folder: folder.to_owned(),
            chat: from.chat,
            team: from.team,
            title: from.title,
            model,
            quiet: false,
            hush: None,
            asked: VecDeque::new(),
            did: false,
            outcome: "is ready",
            last: String::new(),
            resumed: from.resume.is_some(),
            used: !from.new,
            session,
            ending: false,
            session_id: None,
            chats: std::mem::take(held),
            member: from.member,
            notes: None,
            recap: None,
            unread: 0,
            run: from.runs + 1,
            ready: false,
            working: false,
            mode: shown,
            effort: None,
            context: None,
            cards: vec![],
            reply: None,
            record,
        };
        all.threads.insert(thread, t);
        if chosen {
            all.keep_mode(thread, shown);
        }
        all.show(thread, started);
        if from.chat.is_none() {
            all.emit(thread, Event::Notice { text: "This chat is not being saved.".into() });
        }
        if let Some(text) = from.alone {
            all.emit(thread, Event::Notice { text });
        }
        if let Some(words) = from.tell {
            // Not `Said`, because the person did not say it.
            if let Some(t) = all.threads.get_mut(&thread) {
                if chosen {
                    t.working = t.session.say_after(Some(&words), WAIT);
                    t.unread = 1;
                    t.asked.push_back(false);
                    t.hush = Some(Hush::Retold);
                } else {
                    // Another chat's message follows at once, and what Claude says to that is what counts.
                    t.recap = Some(words);
                }
            }
            let text = "This chat could not be reopened, so Claude was given its saved text.".into();
            all.emit(thread, Event::Notice { text });
        }
        Ok(Reply::Started { thread, chat: from.chat })
    }

    /// Says this to `claude`, with whatever is new in the project's notes. Returns false if it is too late.
    fn speak(&self, all: &mut All, thread: u64, text: &str) -> bool {
        // `claude` carries out a command such as "/clear" without reading what is in front of it.
        let command = text.trim_start().starts_with('/');
        if !self.send(all, thread, !command, |session, notes| session.say_after(notes, text)) {
            return false;
        }
        let member = all.threads.get(&thread).and_then(|t| t.member);
        if let Some(chat) = member.filter(|_| notes::brings_more(text)) {
            self.notes.brought_more(chat);
        }
        true
    }

    /// Sends one message to `claude`. `say` gets what is new in the project's notes, if `notes` allows it.
    pub fn send(
        &self,
        all: &mut All,
        thread: u64,
        notes: bool,
        say: impl FnOnce(&Session, Option<&str>) -> bool,
    ) -> bool {
        let Some(t) = all.threads.get_mut(&thread) else { return false };
        let update = if notes { t.notes.take() } else { None };
        let recap = if notes { t.recap.take() } else { None };
        let before: Vec<_> =
            recap.as_deref().into_iter().chain(update.as_ref().map(|n| n.text.as_str())).collect();
        if !say(&t.session, (!before.is_empty()).then(|| before.join("\n\n")).as_deref()) {
            return false;
        }
        (t.working, t.used) = (true, true);
        t.asked.push_back(false);
        // One turn can answer both.
        t.hush = t.hush.filter(|h| *h != Hush::Retold);
        t.unread += 1;
        if let (Some(n), Some(chat)) = (update, t.member) {
            // Only the numbers, so that a note the person deletes is not kept here.
            all.emit(thread, Event::Notes { notes: n.numbers() });
            self.notes.delivered(chat, n);
        }
        true
    }

    fn say(&self, thread: u64, text: String) -> Result<(), String> {
        let mut all = self.lock();
        all.running(thread)?;
        if !self.speak(&mut all, thread, &text) {
            return Err(NOT_RUNNING.into());
        }
        let t = all.running(thread)?;
        if let Some(a) = t.asked.back_mut() {
            *a = true;
        }
        let folder = t.folder.clone();
        all.desk(&folder).decide(project::Event::UserSpoke);
        all.emit(thread, Event::Said { text });
        // Some may have waited for the person to say something.
        all.send_reports(&folder, &self.notes);
        Ok(())
    }

    /// Without being asked, Claude must not change what this app knows about the person's decisions.
    fn may_accept_edits(&self, folder: &str, mode: Mode) -> Result<(), String> {
        if mode != Mode::Edits {
            return Ok(());
        }
        let apart = |a: &Path, b: &Path| !a.starts_with(b) && !b.starts_with(a);
        match (&self.home.canonicalize(), &Path::new(folder).canonicalize()) {
            (Ok(home), Ok(folder)) if apart(home, folder) => Ok(()),
            (Ok(_), Ok(_)) => {
                Err("Claude cannot accept edits by itself in this folder, because this app keeps \
                its own files there. Choose another mode."
                    .into())
            }
            (Err(e), _) | (_, Err(e)) => Err(format!("This folder cannot be checked: {e}")),
        }
    }

    fn set_mode(&self, thread: u64, mode: Mode) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        self.may_accept_edits(&t.folder, mode)?;
        let written = t.record.add_for_sure(Entry::PersonChose { mode });
        // Being asked more always works.
        if mode == Mode::Edits || mode > t.mode {
            written
                .map_err(|e| format!("Not changed, because the activity record cannot be written: {e}"))?;
        }
        t.session.set_mode(core_mode(mode)).then_some(()).ok_or(NOT_RUNNING)?;
        all.keep_mode(thread, mode);
        Ok(())
    }

    /// The person answered a card: how to go on, if it is a plan, or why not.
    fn answer(&self, thread: u64, card: u64, answer: Result<Option<Mode>, &str>) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        let at = t.cards.iter().position(|c| c.card == card).ok_or(NOT_OPEN)?;
        let then = answer.unwrap_or_default();
        if then.is_some() && !t.cards[at].plan {
            return Err("That card is not about a plan.".into());
        }
        self.may_accept_edits(&t.folder, then.unwrap_or_default())?;
        let written = t.record.add_for_sure(Entry::PersonPressed { card, allow: answer.is_ok(), then });
        let allowed = match answer {
            Ok(then) => {
                written.map_err(|e| {
                    format!("Not allowed, because the activity record cannot be written: {e}")
                })?;
                t.session.allow_plan(card, core_mode(then.unwrap_or_default()))
            }
            // Saying no always works.
            Err(why) => {
                t.session.deny(card, if why.is_empty() { "The person said no." } else { why });
                false
            }
        };
        if t.cards.remove(at).plan && allowed {
            all.keep_mode(thread, then.unwrap_or_default());
        }
        all.emit(thread, Event::Answered { card, allowed });
        if answer.is_ok() && !allowed {
            return Err(NOT_OPEN.into());
        }
        Ok(())
    }

    fn stop_everything(&self) -> Result<(), String> {
        let mut all = self.lock();
        for d in all.desks.values_mut() {
            d.decide(project::Event::StopAll);
        }
        all.decisions.stopped = true;
        all.reports.clear();
        for t in all.threads.values_mut() {
            t.quiet = true;
            t.end();
        }
        for thread in all.threads.keys().copied().collect::<Vec<_>>() {
            all.emit(thread, Event::Notice { text: "The person stopped everything.".into() });
        }
        all.save(&self.home)
    }

    /// Passes on everything one `claude` does, until it ends.
    fn follow(self: &Arc<Self>, thread: u64, updates: Receiver<Update>) {
        for u in updates {
            self.update(thread, u);
            self.wake();
        }
        // Normally already done by `Update::Ended`.
        self.lock().ended(thread, None);
        self.wake();
    }

    fn update(self: &Arc<Self>, thread: u64, u: Update) {
        let mut all = self.lock();
        let Some(t) = all.threads.get_mut(&thread) else { return };
        let mut cleared = false;
        // What its main chat hears, if this is the end of its turn.
        let mut last = None;
        let mut finished = false;
        let event = match u {
            Update::Ready => {
                t.ready = true;
                Event::Ready {}
            }
            Update::HandshakeFailed => {
                t.end();
                Event::Notice { text: "claude refused the connection, so this thread was ended.".into() }
            }
            Update::Loaded { session, version, mode } => {
                let session = text::line(&session);
                let chat = t.chat;
                let before = t.session_id.replace(session.clone());
                if before.as_ref().is_some_and(|b| *b != session) {
                    // This is what "/clear" does.
                    cleared = true;
                    all.now(thread, |t| t.context = None);
                    all.emit(thread, Event::ContextLost {});
                }
                if let Some(c) = chat {
                    all.retell.remove(&c);
                }
                if before.as_ref() != Some(&session) {
                    all.hold(thread, &session);
                }
                Event::Loaded { session, version: text::line(&version), mode: text::line(&mode) }
            }
            // Work can go on after the end of a turn, when the person has said more in the meantime.
            Update::Text(text) => {
                t.working = true;
                Event::Text { text }
            }
            Update::Tool { call, tool, details, input } => {
                t.working = true;
                if let Some(chat) = t.member.filter(|_| !self.main_tools.has(&tool)) {
                    self.notes.used(chat, tool.clone(), input);
                }
                Event::Tool { call, tool, details }
            }
            Update::Asked { ask, tool, input }
                if team::TALK.iter().chain(team::LEAD).any(|t| t.name == tool) =>
            {
                return self.coordinate(thread, ask, tool, input);
            }
            Update::Asked { ask, tool, input } => {
                match t.member {
                    Some(chat) => self.notes.answer(thread, ask, chat, tool, input),
                    None => {
                        let _ = t.session.reply(ask, "This tool is not available.", true);
                    }
                }
                return;
            }
            Update::ToolDone { call, ok, result } => {
                t.did |= ok;
                Event::ToolDone { call, ok, result }
            }
            Update::Changed { call, change } => Event::Changed { call, change },
            Update::Compacted => {
                all.now(thread, |t| t.context = None);
                Event::ContextLost {}
            }
            // These say how things are now, so they are part of the state and not of what happened.
            Update::Context { used, most } => return all.now(thread, |t| t.context = Some((used, most))),
            Update::Effort(name) => return all.now(thread, |t| t.effort = Effort::read(&name)),
            Update::Limits(limits) => {
                for l in limits {
                    let span = match l.name.as_str() {
                        "five_hour" => Span::FiveHours,
                        "seven_day" => Span::Week,
                        _ => continue,
                    };
                    let new = Limit { percent: l.percent, resets: l.resets };
                    if all.limits.insert(span, new) != Some(new) {
                        all.version += 1;
                    }
                }
                return;
            }
            Update::Mode(mode) => {
                let mode = shown_mode(mode);
                if std::mem::replace(&mut t.mode, mode) == mode {
                    return;
                }
                Event::Mode { mode }
            }
            Update::WrongMode(mode) => {
                t.end();
                let text = format!("claude was in a mode that you did not choose ({mode}), so it was ended.");
                Event::Notice { text }
            }
            // Nobody can answer it any more.
            Update::Card { .. } if t.ending => return,
            Update::Card { card, tool, details, call, plan } => {
                let c = Card { card, tool, details, call, plan };
                t.cards.push(c.clone());
                Event::Card(c)
            }
            Update::CardGone { card } => {
                let Some(at) = t.cards.iter().position(|c| c.card == card) else { return };
                t.cards.remove(at);
                Event::CardGone { card }
            }
            Update::TurnEnded { ok, reason, .. } => {
                t.working = false;
                // One turn can answer several messages, so this can stay above 0. That only means that some
                // notes are given twice.
                t.unread = t.unread.saturating_sub(1);
                let reason = text::line(&reason);
                let hush = t.hush.take();
                let did = std::mem::take(&mut t.did) && ok && hush.is_none();
                finished = answered(&mut t.asked, did);
                t.outcome = match hush {
                    Some(Hush::Interrupted) => "was stopped by the person",
                    Some(Hush::Retold) => "is ready",
                    None if ok => "is done",
                    None => "stopped before it was done",
                };
                if hush.is_none() {
                    last = Some(if ok {
                        std::mem::take(&mut t.last)
                    } else {
                        format!("(It stopped before it was done: {reason})")
                    });
                }
                Event::TurnEnded { ok, reason }
            }
            Update::Unknown(what) => Event::Unknown { what },
            Update::Complaint(text) => Event::Complaint { text },
            Update::Ended { code } => {
                let early = t.working && t.hush.is_none();
                // It may have ended before it read the last message.
                if let Some(chat) = t.member.filter(|_| t.unread > 0) {
                    self.notes.forgotten(chat);
                }
                // Everything it did has been passed on by now.
                if let Some(member) = t.member {
                    self.notes.closed(member, t.run);
                }
                if early {
                    all.report(thread, "(It ended before it was done.)", &self.notes);
                }
                all.ended(thread, code);
                return;
            }
        };
        if event == (Event::ContextLost {}) || cleared {
            if let Some(chat) = all.threads.get(&thread).and_then(|t| t.member) {
                self.notes.forgotten(chat);
            }
        }
        all.emit(thread, event);
        if finished {
            all.paint(thread, &self.home);
        }
        if let Some(text) = last {
            all.report(thread, &text, &self.notes);
        }
    }
}

/// A turn has ended, and Claude did something in it or not. Returns whether that gives the picture a layer.
///
/// Words alone are not enough, and what chats tell each other is not either. Otherwise the picture would
/// reward saying a lot. Nobody tells how many messages a turn answered: what is said while Claude works can
/// get a turn of its own or not. So what the person asked for counts for the first turn that did something,
/// and there are never more layers than things that the person said.
fn answered(asked: &mut VecDeque<bool>, did: bool) -> bool {
    let person = asked.iter().position(|a| *a).filter(|_| did);
    asked.drain(..asked.len().min(person.map_or(1, |i| i + 1)));
    person.is_some()
}

impl All {
    /// Lets `claude` finish what it is writing and end.
    pub fn close(&mut self, thread: u64) -> Result<(), String> {
        let t = self.running(thread)?;
        // From here on nothing reaches claude, so nothing may be reported as said or allowed.
        t.ending = true;
        t.session.close();
        for c in std::mem::take(&mut t.cards) {
            self.emit(thread, Event::CardGone { card: c.card });
        }
        Ok(())
    }

    /// Something was finished, so the picture of the day gets another layer.
    fn paint(&mut self, thread: u64, home: &Path) {
        let Some(days) = &mut self.days else { return };
        let today = proven_link::today();
        let trouble = days.add(today, home).err().map(|e| format!("Your picture could not be saved: {e}"));
        let picture = days.picture(today);
        if self.days_trouble != trouble {
            self.days_trouble = trouble;
            self.version += 1;
        }
        self.show(thread, Event::Painted { picture });
    }

    /// Keeps what the person chose for this chat, for when another chat starts it again.
    pub fn keep_mode(&self, thread: u64, mode: Mode) {
        if let Some(chat) = self.threads.get(&thread).and_then(|t| t.chat) {
            self.history.keep_mode(chat, mode as u8);
        }
    }

    /// Something about a thread is different now. Every window gets a new state.
    fn now(&mut self, thread: u64, change: impl FnOnce(&mut Thread)) {
        let Some(t) = self.threads.get_mut(&thread) else { return };
        let before = (t.effort, t.context);
        change(t);
        if (t.effort, t.context) != before {
            self.version += 1;
        }
    }

    /// A thread turned out to be running this chat. If another thread already is, this one must end,
    /// because the two would lose each other's messages.
    fn hold(&mut self, thread: u64, session: &str) {
        // The same form as in `start`, so that the two are recognised as one chat.
        let session = session_id(session).unwrap_or_else(|| session.to_owned());
        let number = self.chat_numbers.get(&session).copied();
        let mine = |t: &Thread| t.chats.iter().any(|p| Some(p.chat()) == number);
        if self.threads.get(&thread).is_some_and(mine) {
            return;
        }
        let permit = self.open_chat(&session, thread);
        let Some(t) = self.threads.get_mut(&thread) else { return };
        match permit {
            Some(p) => t.chats.push(p),
            None => {
                t.end();
                let text = "Another thread is running this chat, so this one was ended.".into();
                self.emit(thread, Event::Notice { text });
            }
        }
    }

    /// `claude` has ended, and so has everything it started.
    fn ended(&mut self, thread: u64, code: Option<i32>) {
        if let Some(t) = self.threads.get(&thread) {
            // A session that cannot be resumed ends before it is ready.
            if let (true, false, false, Some(chat)) = (t.resumed, t.ready, t.ending, t.chat) {
                self.retell.insert(chat);
                let text = "This chat could not be reopened. Start it again to continue from its saved text.";
                self.emit(thread, Event::Notice { text: text.into() });
            }
            self.emit(thread, Event::Ended { code });
        }
        let Some(t) = self.threads.remove(&thread) else { return };
        self.desk(&t.folder).decide(project::Event::ThreadEnded);
        self.close_chats(t.chats);
        if let (Some(chat), false) = (t.chat, t.used) {
            self.history.forget(chat);
        }
    }
}

/// How a thread begins.
#[derive(Default)]
struct From {
    chat: Option<u64>,
    /// The chat did not exist before.
    new: bool,
    team: Team,
    title: String,
    resume: Option<String>,
    /// Said to `claude` first, when there is nothing to resume.
    tell: Option<String>,
    /// The first thread that ran it.
    first: Option<u64>,
    /// How many threads ran it before.
    runs: u64,
    /// Something was said to it outside this app, or that is not known.
    others: bool,
    /// Its name in the project's notes.
    member: Option<proven_memory::Chat>,
    /// Why it has no part in them.
    alone: Option<String>,
}

fn core_mode(m: Mode) -> modes::Mode {
    match m {
        Mode::Plan => modes::Mode::Plan,
        Mode::Ask => modes::Mode::Ask,
        Mode::Edits => modes::Mode::Edits,
    }
}

/// What `All::keep_mode` kept.
pub fn kept_mode(number: Option<u8>) -> Result<Option<modes::Mode>, String> {
    let Some(number) = number else { return Ok(None) };
    let known = [Mode::Plan, Mode::Ask, Mode::Edits].into_iter().find(|m| *m as u8 == number);
    known.map(|m| Some(core_mode(m))).ok_or_else(|| "This chat was in a mode that is not known.".into())
}

fn saved_team(t: Team) -> proven_history::Team {
    match t {
        Team::Alone => proven_history::Team::Alone,
        Team::Main => proven_history::Team::Main,
        Team::StartedBy(main) => proven_history::Team::StartedBy(ChatId(main)),
    }
}

fn shown_team(t: proven_history::Team) -> Team {
    match t {
        proven_history::Team::Alone => Team::Alone,
        proven_history::Team::Main => Team::Main,
        proven_history::Team::StartedBy(main) => Team::StartedBy(main.0),
    }
}

pub fn shown_mode(m: modes::Mode) -> Mode {
    match m {
        modes::Mode::Plan => Mode::Plan,
        modes::Mode::Ask => Mode::Ask,
        modes::Mode::Edits => Mode::Edits,
    }
}

/// The pasted pictures that this text names. They are directly in `folder`, and called by a number.
fn pictures(text: &str, folder: &Path) -> Vec<PathBuf> {
    let begins = format!("@\"{}", folder.join("").display());
    let names =
        text.split(begins.as_str()).skip(1).filter_map(|t| t.split_once(".png\"").map(|(name, _)| name));
    let ours = names.filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    ours.map(|n| folder.join(format!("{n}.png"))).collect()
}

fn chat_name(chat: u64) -> String {
    format!("chat {chat}")
}

fn millis(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn shown_chat(c: proven_history::Chat) -> proven_link::Chat {
    proven_link::Chat {
        chat: c.id.0,
        title: text::line(&c.title),
        // Unchanged for every folder that can be trusted, so it can be used to start the chat again.
        folder: text::reveal(&c.folder.to_string_lossy()),
        changed: millis(c.changed),
        team: shown_team(c.team),
    }
}

fn shown_entry(e: proven_history::Entry) -> proven_link::Entry {
    use proven_history::{Answer, Kind};
    use proven_link::Kind as Shown;
    let kind = match e.kind {
        Kind::Said => Shown::Said,
        Kind::Reply => Shown::Reply,
        Kind::Tool(Some(Answer::Allowed)) => Shown::Allowed,
        Kind::Tool(Some(Answer::Denied)) => Shown::Denied,
        Kind::Tool(Some(Answer::Cancelled) | None) => Shown::Unanswered,
        Kind::Changed => Shown::Changed,
        Kind::Passed => Shown::Passed,
        Kind::Began => Shown::Began,
    };
    proven_link::Entry { entry: e.id, kind, at: millis(e.at), text: text::reveal(&e.text) }
}

fn trusted(l: &look::Look) -> Option<Trusted> {
    Some(Trusted { program: l.program.to_str()?.to_owned(), findings: l.findings.clone() })
}

/// A session ID in its one usual form. `claude` also accepts names and file paths, which could be
/// second names for a chat that is already open.
fn session_id(s: &str) -> Option<String> {
    let parts: Vec<_> = s.split('-').collect();
    let good = parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_hexdigit()));
    good.then(|| s.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::answered;

    /// How many layers these turns give, after these messages. `P` is one of the person, `c` one of another chat.
    /// `D` is a turn in which Claude did something, `t` one in which it only talked.
    fn layers(order: &str) -> usize {
        let mut asked = std::collections::VecDeque::new();
        let mut turn = |c| match c {
            'P' | 'c' => {
                asked.push_back(c == 'P');
                false
            }
            _ => answered(&mut asked, c == 'D'),
        };
        order.chars().filter(|c| turn(*c)).count()
    }

    #[test]
    fn a_layer_is_for_something_that_the_person_asked_for() {
        // One after the other.
        assert_eq!(["PD", "Pt", "cD", "PDPD", "PtcD", "cDPD"].map(layers), [1, 0, 0, 2, 0, 1]);
        // Said while Claude worked, and answered in turns of their own.
        assert_eq!(["PPDD", "PcDD", "cPtD", "cPDD", "PPtD"].map(layers), [2, 1, 1, 1, 1]);
        // Two that one turn answered, and then another chat or the person.
        assert_eq!(["cPDcD", "PcDcD", "cPDPD", "PPDPD"].map(layers), [1, 1, 2, 2]);
        assert_eq!(layers("D"), 0);
    }
}
