//! All threads, and what the person decided about them.
use crate::files::{Decisions, Trusted};
use crate::log::Log;
use crate::record::{now, Entry, Record};
use proven_core::chats::{self, ChatPermit, Chats};
use proven_core::project::{self, Project, StartPermit};
use proven_harness::look::{self, look};
use proven_harness::session::{Options, Session, Update};
use proven_harness::text;
use proven_link::{Card, Event, Look, Message, Reading, Reply, Request, State, Status};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Threads that may run in one folder at the same time.
const LIMIT: u32 = 16;
/// Memory for recent events.
const LOG: usize = 16 << 20;

pub struct Engine {
    home: PathBuf,
    all: Mutex<All>,
    changed: Condvar,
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
    /// Our own number for each session ID.
    chat_numbers: HashMap<String, u64>,
    decisions: Decisions,
    looks: u64,
    trouble: Option<String>,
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
    fn open_chat(&mut self, session: &str, thread: u64) -> Option<ChatPermit> {
        let next = self.chat_numbers.len() as u64 + 1;
        let chat = *self.chat_numbers.entry(session.to_owned()).or_insert(next);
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
                    session: t.session_id.clone(),
                    status: status(t),
                    cards: t.cards.clone(),
                    reply: t.reply.clone(),
                })
                .collect(),
            trouble: self.trouble.clone(),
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
    pub fn new(home: &Path) -> Self {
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
            log: Log::new(LOG),
            version: 0,
            windows: 0,
            quitting: false,
        };
        Self { home: home.to_owned(), all: Mutex::new(all), changed: Condvar::new() }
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
            Request::Start { folder, resume, model } => self.start(&folder, resume, model),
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

    fn start(self: &Arc<Self>, folder: &str, resume: Option<String>, model: Option<String>) -> Answer {
        let resume = resume.map(|r| session_id(&r).ok_or("That is not a session ID.")).transpose()?;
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
        let thread = all.next_thread;
        all.next_thread += 1;
        let mut record = Record::new(&self.home, thread).map_err(|e| {
            format!("Nothing was started, because the activity record cannot be written: {e}")
        })?;
        let chats = match &resume {
            None => vec![],
            Some(r) => vec![all.open_chat(r, thread).ok_or("Another thread is running this chat.")?],
        };
        let Some(permit) = all.desk(folder).start() else {
            all.close_chats(chats);
            return Err(if all.decisions.stopped {
                "Everything is stopped. Resume first.".into()
            } else {
                format!("This folder already has {LIMIT} threads running.")
            });
        };

        let started = Event::Started {
            folder: folder.to_owned(),
            program: agreed.program,
            resume: resume.clone(),
            findings: agreed.findings,
        };
        let (updates, from_claude) = channel();
        // One argument, so a name that starts with a dash cannot become an option.
        let extra = model.map(|m| format!("--model={m}")).into_iter().collect();
        let o = Options { program: found.program, folder: found.folder, path, resume, extra };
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
                all.close_chats(chats);
                let text = format!("claude did not start: {e}");
                let _ = record.add(Entry::Event(&Event::Notice { text: text.clone() }));
                return Err(text);
            }
        };
        let t = Thread {
            folder: folder.to_owned(),
            session,
            ending: false,
            session_id: None,
            chats,
            ready: false,
            working: false,
            cards: vec![],
            reply: None,
            record,
        };
        all.threads.insert(thread, t);
        all.show(thread, started);
        Ok(Reply::Started { thread })
    }

    fn say(&self, thread: u64, text: String) -> Result<(), String> {
        let mut all = self.lock();
        let t = all.running(thread)?;
        if !t.session.say(&text) {
            return Err(NOT_RUNNING.into());
        }
        t.working = true;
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
                let before = t.session_id.replace(session.clone());
                if before.as_ref().is_some_and(|b| *b != session) {
                    // This is what "/clear" does.
                    all.emit(thread, Event::ContextLost {});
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
        if self.threads.contains_key(&thread) {
            self.emit(thread, Event::Ended { code });
        }
        let Some(t) = self.threads.remove(&thread) else { return };
        self.desk(&t.folder).decide(project::Event::ThreadEnded);
        self.close_chats(t.chats);
    }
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
