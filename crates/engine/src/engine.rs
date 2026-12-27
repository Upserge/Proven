//! All threads, and what the person decided about them.
use crate::files::{Decisions, Trusted};
use crate::keeper::Keeper;
use crate::log::Log;
use crate::record::{now, Entry, Record, Removal};
use proven_core::chats::{self, ChatPermit, Chats};
use proven_core::project::{self, Project, StartPermit};
use proven_harness::look::{self, look};
use proven_harness::session::{Options, Session, Update};
use proven_harness::text;
use proven_history::{ChatId, Reopen};
use proven_link::{Card, Event, Found, Look, Message, Reading, Reply, Request, State, Status};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Threads that may run in one folder at the same time.
const LIMIT: u32 = 16;
/// Memory for recent events.
const LOG: usize = 16 << 20;
/// Saved chats or entries in one answer.
const MOST: u32 = 500;

pub struct Engine {
    home: PathBuf,
    all: Mutex<All>,
    changed: Condvar,
    history: Keeper,
}

/// Everything that changes. A slow disk or a new `claude` can hold this for a moment, but never a
/// window: sending happens without it.
pub struct All {
    desks: BTreeMap<String, Desk>,
    threads: BTreeMap<u64, Thread>,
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
    /// Chats whose session could not be resumed. Next time their saved text is used instead.
    retell: HashSet<u64>,
    history: Keeper,
    pub log: Log,
    /// Goes up when something changed that no event tells.
    pub version: u64,
    pub windows: usize,
    pub quitting: bool,
}

/// One folder.
struct Desk {
    /// `None` only while a decision is being made. If that were ever interrupted, nothing could be
    /// started here again.
    project: Option<Project>,
    look: Option<(u64, look::Look)>,
}

struct Thread {
    folder: String,
    chat: Option<u64>,
    /// It continues an earlier session.
    resumed: bool,
    /// The chat has something in it.
    used: bool,
    session: Session,
    /// It has been told to end. It stays here until it really has, because until then it must be
    /// recognised as claude's.
    ending: bool,
    session_id: Option<String>,
    chats: Vec<ChatPermit>,
    ready: bool,
    working: bool,
    cards: Vec<Card>,
    reply: Option<Reading>,
    record: Record,
}

type Answer = Result<Reply, String>;

const NOT_OPEN: &str = "That card is no longer open.";
const NOT_RUNNING: &str = "That thread is no longer running.";

impl Thread {
    /// Ends it now. This only gives the order, so it is quick enough to do while holding `All`, and
    /// nothing `claude` started can use the moment in between.
    fn end(&mut self) {
        self.ending = true;
        self.session.end();
    }
}

impl Desk {
    fn decide(&mut self, e: project::Event) -> project::Action {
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
    fn desk(&mut self, folder: &str) -> &mut Desk {
        let (stopped, trusted) = (self.decisions.stopped, self.decisions.trusted.contains_key(folder));
        self.desks.entry(folder.to_owned()).or_insert_with(|| {
            let mut d = Desk { project: Some(project::new(LIMIT, 0)), look: None };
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
    fn emit(&mut self, thread: u64, event: Event) {
        let number = self.log.last() + 1;
        if let Some(t) = self.threads.get_mut(&thread) {
            match &event {
                Event::Text { text } => {
                    let r = t.reply.get_or_insert_with(|| Reading { began: number, text: String::new() });
                    r.text.push_str(text);
                }
                Event::Said { .. } | Event::Tool { .. } | Event::ContextLost {} | Event::TurnEnded { .. } => {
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
        let status = |t: &Thread| match () {
            () if !t.cards.is_empty() => Status::Waiting,
            () if t.working => Status::Working,
            () if !t.ready => Status::Starting,
            () => Status::Idle,
        };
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
                    status: status(t),
                    cards: t.cards.clone(),
                    reply: t.reply.clone(),
                })
                .collect(),
            trouble: match (&self.trouble, &self.history_trouble) {
                (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
                (a, b) => a.clone().or(b.clone()),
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

    fn running(&mut self, thread: u64) -> Result<&mut Thread, String> {
        self.threads.get_mut(&thread).filter(|t| !t.ending).ok_or_else(|| NOT_RUNNING.into())
    }
}

impl Engine {
    pub fn new(home: &Path) -> io::Result<Arc<Self>> {
        let (history, todo) = Keeper::new();
        let (decisions, trouble) = match Decisions::load(home) {
            Ok(d) => (d, None),
            // The person may have stopped everything, so that is what counts until they say otherwise.
            Err(e) => (
                Decisions { stopped: true, ..Decisions::default() },
                Some(format!("Your earlier decisions could not be read, so everything is stopped: {e}")),
            ),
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
            retell: HashSet::new(),
            history: history.clone(),
            log: Log::new(LOG),
            version: 0,
            windows: 0,
            quitting: false,
        };
        let (all, changed) = (Mutex::new(all), Condvar::new());
        let me = Arc::new(Self { home: home.to_owned(), all, changed, history });
        todo.run(home.join("history"), Arc::downgrade(&me))?;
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
    }

    pub fn history_trouble(&self, problem: Option<String>) {
        let mut all = self.lock();
        all.history_trouble = problem;
        all.version += 1;
        drop(all);
        self.wake();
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
            Request::Start { folder, chat, model } => self.start(&folder, chat, model),
            Request::Say { thread, text } => self.say(thread, text).and(done),
            Request::Allow { thread, card } => self.answer(thread, card, None).and(done),
            Request::Deny { thread, card, why } => self.answer(thread, card, Some(&why)).and(done),
            Request::Interrupt { thread } => self.lock().running(thread).map(|t| t.session.stop()).and(done),
            Request::Close { thread } => self.close(thread).and(done),
            Request::End { thread } => {
                // Also when it is already closing, because it may be taking too long.
                self.lock().threads.get_mut(&thread).map(Thread::end).ok_or(NOT_RUNNING.into()).and(done)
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
            Request::Quit {} => {
                let mut all = self.lock();
                if all.threads.is_empty() {
                    all.quitting = true;
                    done
                } else {
                    Err("Threads are still running.".into())
                }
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

    fn start(self: &Arc<Self>, folder: &str, chat: Option<u64>, model: Option<String>) -> Answer {
        let mut all = self.lock();
        if !all.decisions.trusted.contains_key(folder) {
            return Err("You have not trusted this folder.".into());
        }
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
        let answer = self.prepare(thread, chat, folder, &mut held).and_then(|from| {
            let new = from.chat.filter(|_| from.new);
            let started = self.launch(thread, folder, from, model, &mut held);
            if started.is_err() {
                // Nothing happened in it, so a new chat leaves no trace and an old one is free again.
                let _ = self.history.ask(move |h| {
                    h.record(thread, proven_history::Event::Ended)?;
                    new.map_or(Ok(()), |c| h.delete(ChatId(c)).map(drop))
                });
            }
            started
        });
        // Empty if the thread has them now.
        self.lock().close_chats(held);
        answer
    }

    /// Finds out how to continue the chat, and starts saving.
    fn prepare(
        &self,
        thread: u64,
        chat: Option<u64>,
        folder: &str,
        held: &mut Vec<ChatPermit>,
    ) -> Result<From, String> {
        let at = PathBuf::from(folder);
        let Some(chat) = chat else {
            // A new chat can go on without being saved. The person is told.
            return Ok(match self.history.ask_and_report(move |h| h.begin(thread, None, &at)) {
                Ok(ChatId(c)) => {
                    held.extend(self.lock().open_chat(&chat_name(c), thread));
                    From { chat: Some(c), new: true, ..From::default() }
                }
                Err(_) => From::default(),
            });
        };
        let retell = self.lock().retell.contains(&chat);
        let reopened = self.history.ask(move |h| {
            let id = ChatId(chat);
            let how = if retell { Reopen::Recover(h.recover(id)?) } else { h.reopen(id, &at)? };
            h.begin(thread, Some(id), &at)?;
            Ok(how)
        })?;
        Ok(match reopened {
            Reopen::Resume(r) => From { chat: Some(chat), resume: Some(r), ..From::default() },
            Reopen::Recover(t) => From { chat: Some(chat), tell: Some(t), ..From::default() },
        })
    }

    fn delete(&self, chat: u64) -> Answer {
        let mut all = self.lock();
        // A number that no thread has, so that the chat is held by nobody else.
        let holder = all.next_thread;
        all.next_thread += 1;
        let held =
            all.open_chat(&chat_name(chat), holder).ok_or("A thread is running this chat. End it first.")?;
        drop(all);
        let ours = |thread| self.history.ask(move |h| h.chat_of(thread)).map(|c| c == Some(ChatId(chat)));
        let removal = Removal::plan(&self.home, chat, ours);
        let answer = match removal {
            Err(e) => {
                Err(format!("Nothing was deleted, because its activity record could not be found: {e}"))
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

    /// Starts `claude`. Takes what is in `held` if that works.
    fn launch(
        self: &Arc<Self>,
        thread: u64,
        folder: &str,
        from: From,
        model: Option<String>,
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

        let started = Event::Started {
            folder: folder.to_owned(),
            program: agreed.program,
            chat: from.chat,
            resume: from.resume.as_deref().map(text::line),
            findings: agreed.findings,
        };
        let (updates, from_claude) = channel();
        // One argument, so a name that starts with a dash cannot become an option.
        let extra = model.map(|m| format!("--model={m}")).into_iter().collect();
        let o = Options {
            program: found.program,
            folder: found.folder,
            path,
            resume: from.resume.clone(),
            extra,
        };
        let session = record.add_for_sure(Entry::Event(&started)).and_then(|()| {
            let me = Arc::clone(self);
            // Ready before `claude` is, so that a session never runs without anyone listening.
            std::thread::Builder::new()
                .name("thread".into())
                .spawn(move || me.follow(thread, from_claude))?;
            Session::start(permit, &o, updates)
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
            resumed: from.resume.is_some(),
            used: !from.new,
            session,
            ending: false,
            session_id: None,
            chats: std::mem::take(held),
            ready: false,
            working: false,
            cards: vec![],
            reply: None,
            record,
        };
        all.threads.insert(thread, t);
        all.show(thread, started);
        if from.chat.is_none() {
            all.emit(thread, Event::Notice { text: "This chat is not being saved.".into() });
        }
        if let Some(words) = from.tell {
            // Not `Said`, because the person did not say it.
            if let Some(t) = all.threads.get_mut(&thread) {
                t.working = t.session.say(&words);
            }
            let text = "This chat could not be reopened, so Claude was given its saved text.".into();
            all.emit(thread, Event::Notice { text });
        }
        Ok(Reply::Started { thread, chat: from.chat })
    }

    fn say(&self, thread: u64, text: String) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        if !t.session.say(&text) {
            return Err(NOT_RUNNING.into());
        }
        (t.working, t.used) = (true, true);
        let folder = t.folder.clone();
        all.desk(&folder).decide(project::Event::UserSpoke);
        all.emit(thread, Event::Said { text });
        Ok(())
    }

    fn close(&self, thread: u64) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        // From here on nothing reaches claude, so nothing may be reported as said or allowed.
        t.ending = true;
        t.session.close();
        for c in std::mem::take(&mut t.cards) {
            all.emit(thread, Event::CardGone { card: c.card });
        }
        Ok(())
    }

    /// The person answered a card. `deny` holds the reason if they said no.
    fn answer(&self, thread: u64, card: u64, deny: Option<&str>) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        let at = t.cards.iter().position(|c| c.card == card).ok_or(NOT_OPEN)?;
        let written = t.record.add_for_sure(Entry::PersonPressed { card, allow: deny.is_none() });
        let allowed = match deny {
            None => {
                written.map_err(|e| {
                    format!("Not allowed, because the activity record cannot be written: {e}")
                })?;
                t.session.allow(card)
            }
            // Saying no always works.
            Some(why) => {
                t.session.deny(card, if why.is_empty() { "The person said no." } else { why });
                false
            }
        };
        t.cards.remove(at);
        all.emit(thread, Event::Answered { card, allowed });
        if deny.is_none() && !allowed {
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
        all.threads.values_mut().for_each(Thread::end);
        for thread in all.threads.keys().copied().collect::<Vec<_>>() {
            all.emit(thread, Event::Notice { text: "The person stopped everything.".into() });
        }
        all.save(&self.home)
    }

    /// Passes on everything one `claude` does, until it ends.
    fn follow(&self, thread: u64, updates: Receiver<Update>) {
        for u in updates {
            self.update(thread, u);
            self.wake();
        }
        // Normally already done by `Update::Ended`.
        self.lock().ended(thread, None);
        self.wake();
    }

    fn update(&self, thread: u64, u: Update) {
        let mut all = self.lock();
        let Some(t) = all.threads.get_mut(&thread) else { return };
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
            Update::Tool { call, tool, details } => {
                t.working = true;
                Event::Tool { call, tool, details }
            }
            Update::ToolDone { call, ok, result } => Event::ToolDone { call, ok, result },
            Update::Compacted => Event::ContextLost {},
            // Nobody can answer it any more.
            Update::Card { .. } if t.ending => return,
            Update::Card { card, tool, details, call } => {
                let c = Card { card, tool, details, call };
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
                Event::TurnEnded { ok, reason: text::line(&reason) }
            }
            Update::Unknown(what) => Event::Unknown { what },
            Update::Complaint(text) => Event::Complaint { text },
            Update::Ended { code } => {
                all.ended(thread, code);
                return;
            }
        };
        all.emit(thread, event);
    }
}

impl All {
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
    resume: Option<String>,
    /// Said to `claude` first, when there is nothing to resume.
    tell: Option<String>,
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
