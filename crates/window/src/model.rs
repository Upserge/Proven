//! Everything the window shows, and what each press asks for. It never decides what Claude may do: it
//! reports presses to the background process and shows what that says.
use crate::changes::Change;
use crate::files;
use crate::notes::{self, Notes};
use crate::pictures::Pictures;
use proven_link::{
    Card, Effort, Event, Found, Limit, Look, Message, Mode, Reply, Request, Span, State, Status, Team,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::time::{Duration, Instant};

/// A card that has only just come up cannot be allowed yet. Otherwise a press meant for the card
/// before it, or for something else, would allow this one. The same goes for trust and for "Resume".
pub const SETTLE: Duration = Duration::from_millis(600);

/// How many saved chats, or parts of one, are asked for at a time.
pub const PAGE: u32 = 200;
/// Stands for what is not loaded.
const EARLIER: &str = "The earlier part of this chat is not shown yet.";
const RUNNING: &str = "This chat was already running. What came before is not shown.";
const MISSED: &str = "Some of what happened here is not shown, because this window fell behind.";
const UNSURE: &str = "It is not known whether this chat was deleted, because the connection was lost.";
const RESTARTED: &str = "Claude goes on here with the model you chose.";
const PLAN_ON: &str = "The person wants to go on planning. Ask them what to change.";
const LOST: &str = "Part of this chat is missing here. The chat no longer exists, so it cannot be shown.";
/// More chats than this are only found by searching.
const LISTED: u32 = 2000;

/// What `claude` calls the model that it chooses by itself.
pub const USUAL: &str = "default";

/// What the chat history says about a chat that it does not have.
pub const GONE: &str = "This chat no longer exists.";

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Said(String),
    Reply {
        /// The number of the event it began with.
        began: u64,
        text: String,
    },
    Tool {
        call: String,
        tool: String,
        details: String,
        /// What the person answered, if they were asked.
        allowed: Option<bool>,
        done: Option<(bool, String)>,
        /// What it changed in a file.
        change: Option<Change>,
        open: bool,
    },
    Note(String),
    /// Another chat, by its number in the history, wrote this to Claude here. Not the person.
    Passed {
        from: u64,
        text: String,
        open: bool,
    },
    /// Claude started this chat from here.
    Began {
        chat: u64,
        title: String,
    },
    /// A press shows what was said before this entry.
    Earlier(u64),
}

#[derive(Debug, Clone)]
pub struct Chat {
    /// The window's own number, which stays the same when the chat is continued.
    pub id: u64,
    /// While it runs.
    pub thread: Option<u64>,
    /// The thread it runs in or last ran in.
    latest: Option<u64>,
    pub folder: String,
    /// The person chose the folder.
    chosen: bool,
    /// Its number in the chat history, by which it can go on after it ended.
    pub saved: Option<u64>,
    /// What the chat history calls it.
    name: String,
    /// What it has to do with other chats. Before it is saved, what the person began it as.
    pub team: Team,
    /// Is all of it here, or at least a way to show all of it?
    pub loaded: Loaded,
    /// Goes up with every event, and what it was when its contents were asked for.
    live: u64,
    asked: u64,
    /// The number of the last request for its contents. Answers to earlier ones are too old.
    request: u64,
    /// Something in the middle was missed.
    holes: bool,
    pub items: Vec<Item>,
    pub status: Status,
    /// The last turn ended in another way than it should.
    pub failed: bool,
    /// Open cards, oldest first, and when the first of them came up.
    pub cards: Vec<Card>,
    pub since: Instant,
    /// What the person still has to agree to, and since when they can see it.
    pub look: Option<Look>,
    seen: Instant,
    /// When Claude finished something here last.
    pub finished: Option<Instant>,
    /// Typed but not sent.
    pub draft: String,
    /// Files that go with it.
    pub files: Vec<String>,
    /// Goes up when the draft changes in another way than by typing, so that the box takes it over.
    pub given_back: u64,
    /// The model that the person chose for it, by the name `claude` knows it by.
    pub model: Option<String>,
    /// It began here without one, so `claude` chose.
    pub usual: bool,
    /// How much the person wants Claude to think before it answers.
    pub effort: Option<Effort>,
    /// They chose it while it ran, and Claude has not said that it does so.
    unconfirmed: bool,
    /// How much it does while it runs, and how full the conversation is, as Claude says.
    doing: Option<Effort>,
    pub context: Option<(u64, u64)>,
    /// How much Claude may do in it without asking, as the person chose or as Claude says. `None` until
    /// either did, and then it is what the person chose last in this folder.
    pub mode: Option<Mode>,
    /// What the person chose while it ran and Claude has not confirmed. A stricter one
    /// counts if the chat goes on later.
    wanted: Option<Mode>,
    /// What it is starting in, from the moment the person sends their words until it runs.
    going: Option<Mode>,
    /// The person chose the mode before the chat began.
    picked_mode: bool,
    /// It is ending to go on with another model. What the person says until then waits in `first`.
    restarting: bool,
    /// The last reply is finished, so the next text begins a new one.
    over: bool,
    /// Claude is told about shared notes with the next message.
    told: bool,
    /// To be said as soon as the thread runs.
    first: Option<String>,
    /// A start is on its way, so that a second press does nothing.
    pub starting: bool,
    /// To be deleted as soon as its thread has ended.
    doomed: bool,
    /// Goes up when anything in it changes.
    pub version: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Loaded {
    /// Only what happened while this window was looking is here, if anything.
    No,
    /// Asked for.
    Soon,
    Yes,
}

impl Chat {
    /// Nothing has happened in it, so its folder can still be chosen.
    pub fn fresh(&self) -> bool {
        self.items.is_empty() && self.thread.is_none() && !self.starting && self.saved.is_none()
    }

    /// Not while Claude is doing something in it.
    pub fn may_delete(&self) -> bool {
        self.saved.is_some()
            && !self.starting
            && !self.doomed
            && (self.thread.is_none() || self.status == Status::Idle)
    }

    /// A thread that another window started runs it.
    fn join(&mut self, thread: u64) {
        (self.thread, self.latest, self.status) = (Some(thread), Some(thread), Status::Starting);
        if !self.starting {
            // The other window chose the model, and does not say which.
            (self.model, self.usual) = (None, false);
        }
        if self.loaded != Loaded::Yes && self.items.is_empty() {
            self.note(EARLIER);
        }
    }

    pub fn title(&self) -> String {
        if !self.name.is_empty() {
            return named(&self.name);
        }
        let said = self.items.iter().find_map(|i| match i {
            Item::Said(s) => s.lines().map(str::trim).find(|l| !l.is_empty()),
            _ => None,
        });
        let first = || self.first.as_deref().and_then(|f| f.lines().next());
        // Until its name is known, a chat that Claude started is called after its task.
        let task = || {
            self.items.iter().find_map(|i| match i {
                Item::Passed { text, .. } => text.lines().map(str::trim).find(|l| !l.is_empty()),
                _ => None,
            })
        };
        match said.or_else(first).or_else(task) {
            Some(s) if s.starts_with("@\"") => named(s),
            Some(s) if s.chars().count() > 60 => s.chars().take(60).chain(['…']).collect(),
            Some(s) => s.to_owned(),
            None if self.folder.is_empty() => "New chat".into(),
            None => short_folder(&self.folder).into(),
        }
    }

    /// Claude says which mode it is in. A looser one than the person chose is news from before that.
    fn is_in(&mut self, mode: Mode) {
        self.mode = Some(mode);
        self.wanted = self.wanted.filter(|w| mode > *w);
    }

    /// Files that go with what was not sent yet.
    pub fn unsent(&self) -> Vec<String> {
        let first = self.first.iter().flat_map(|f| files::split(f).1).map(str::to_owned);
        self.files.iter().cloned().chain(first).collect()
    }

    /// The message box is empty again.
    fn sent(&mut self) {
        self.draft.clear();
        self.files.clear();
    }

    fn note(&mut self, text: impl Into<String>) {
        self.items.push(Item::Note(text.into()));
    }

    /// If it ends now, Claude was not done.
    fn cut_short(&self) -> bool {
        matches!(self.status, Status::Working | Status::Waiting) && !self.restarting && !self.doomed
    }

    fn stopped(&mut self) {
        self.over = true;
        // The next `claude` does not remember it, and the person was shown this one.
        let doing = self.doing.take();
        if !std::mem::take(&mut self.unconfirmed) {
            self.effort = doing.or(self.effort);
        }
        self.thread = None;
        self.cards.clear();
        self.starting = false;
        self.status = Status::Idle;
    }
}

/// A chat that begins with only a file is called after that file.
fn named(title: &str) -> String {
    match title.strip_prefix("@\"") {
        Some(path) => {
            files::label(path.lines().next().unwrap_or(path).trim_end_matches(['"', '…'])).to_owned()
        }
        None => title.to_owned(),
    }
}

/// The last part of a path.
pub fn short_folder(path: &str) -> &str {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().filter(|s| !s.is_empty()).unwrap_or(path)
}

/// Why something was asked, to know what its answer means.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    Look(u64),
    Trust(u64),
    Start(u64),
    Say(u64, String),
    /// A press on a card.
    Answer(u64),
    /// Saved chats after this many.
    Chats(u32),
    Search(String),
    /// What was said before this entry, or last.
    Entries(u64, Option<u64>, u64),
    Rename(u64, String),
    Delete(u64),
    /// Ending a thread to delete its chat.
    End(u64),
    /// Ending a thread so that its chat goes on with another model.
    Restart(u64),
    /// Something on the page with shared notes.
    Notes(notes::Why),
    Pictures,
    Other,
}

/// Something that the person may want to hear about while they look at something else.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Alert {
    Done,
    /// The turn ended in another way than it should.
    Stopped,
    NeedsYou,
}

/// What the background process does not tell the other windows of this app, about a chat by its number in the
/// history.
#[derive(Debug, Clone, PartialEq)]
pub enum Tell {
    /// What a chat that does not run goes on with.
    Chosen {
        chat: u64,
        mode: Mode,
        model: Option<String>,
        effort: Option<Effort>,
    },
    Named {
        chat: u64,
        title: String,
    },
    Deleted {
        chat: u64,
    },
    /// Typed but not sent in a window that is closed.
    Draft {
        chat: u64,
        text: String,
        files: Vec<String>,
    },
    Problem(String),
}

#[derive(Debug, Default)]
pub struct Model {
    pub chats: Vec<Chat>,
    /// The chat that the person used last, which is what the next press is about.
    pub selected: Option<u64>,
    /// The one next to it, if two are shown, and whether `selected` is on the right.
    pub beside: Option<u64>,
    pub on_right: bool,
    pub trusted: Vec<String>,
    /// The model for new chats.
    pub model: Option<String>,
    /// The same for how much Claude thinks.
    pub effort: Option<Effort>,
    /// How much of the person's plan is used.
    pub limits: BTreeMap<Span, Limit>,
    pub pictures: Pictures,
    /// The mode that the person chose last in each folder. New chats there begin with it.
    pub modes: BTreeMap<String, Mode>,
    /// Changes of `modes` to keep for the next time.
    pub keep_modes: Vec<(String, Mode)>,
    /// "Stop everything" is in force.
    pub stopped: bool,
    /// Since when "Resume" is there.
    halted: Option<Instant>,
    /// A problem that the person should see until they close it.
    pub problem: Option<String>,
    /// A problem that the background process reports.
    pub trouble: Option<String>,
    pub connected: bool,
    /// Requests to send now.
    pub out: Vec<(Request, Why)>,
    /// Files that went with something that will never be sent.
    pub forgotten: Vec<String>,
    /// What the person looks for, and what was found. Only the newest words are looked for.
    pub words: String,
    /// `found` is the answer to `words`.
    pub searched: bool,
    pub found: Vec<Found>,
    /// The chats that the person may want to delete, and since when they are asked.
    deleting: Option<(Vec<u64>, Instant)>,
    /// The chats that the person picked in the list to do something with all of them.
    pub picked: Option<BTreeSet<u64>>,
    /// What happened in which chat, to be shown outside the window.
    pub alerts: Vec<(u64, Alert)>,
    /// To be passed on to the other windows.
    pub tell: Vec<Tell>,
    /// Chats that were deleted, with their numbers here and in the history. Nothing outside the window may
    /// show them any more.
    pub deleted: Vec<(u64, Option<u64>)>,
    /// The background process has said how things are now. What it says before that is old.
    current: bool,
    /// Chats whose deletion has not been asked for yet, because the background process does only some at once.
    queue: VecDeque<u64>,
    /// The page with shared notes, and how many wait for the person in each folder.
    pub notes: Notes,
    pub notes_waiting: BTreeMap<String, u32>,
    waiting: HashMap<u64, Why>,
    process: u32,
    last: u64,
    next: u64,
}

impl Model {
    /// A connection was made. Presses without an answer are forgotten, because a repeated one could
    /// reach something else.
    pub fn connect(&mut self, process: u32) {
        self.disconnect();
        self.connected = true;
        if self.process != process {
            self.process = process;
            self.another();
        }
        self.ask_chats(0);
        self.look_for();
        self.notes.ask();
        self.pass_on();
    }

    fn ask_chats(&mut self, skip: u32) {
        self.out.push((Request::Chats { most: PAGE, skip }, Why::Chats(skip)));
    }

    /// The page with all pictures is open.
    pub fn ask_pictures(&mut self) {
        if self.connected {
            self.out.push((Request::Pictures {}, Why::Pictures));
        }
    }

    /// Does something with the page of shared notes.
    pub fn on_notes(&mut self, f: impl FnOnce(&mut Notes)) {
        f(&mut self.notes);
        self.pass_on();
    }

    /// Sends what the page of shared notes asked for.
    fn pass_on(&mut self) {
        while !self.notes.out.is_empty() {
            let (request, why) = self.notes.out.remove(0);
            if self.connected {
                self.out.push((request, Why::Notes(why)));
            } else {
                self.notes.failed(why, Instant::now());
            }
        }
    }

    /// Shows the notes of the selected chat's folder.
    pub fn open_notes(&mut self, now: Instant) {
        if let Some(folder) = self.chat().filter(|c| !c.fresh()).map(|c| c.folder.clone()) {
            self.show_notes(&folder, now);
        }
    }

    fn show_notes(&mut self, folder: &str, now: Instant) {
        self.deleting = None;
        self.on_notes(|n| n.open(folder, now));
    }

    pub fn close_notes(&mut self, now: Instant) {
        self.notes.close();
        self.uncovered(now);
    }

    /// Shows notes that wait for the person: in the folder on the screen, or else in the next one.
    pub fn open_waiting(&mut self, now: Instant) {
        let (page, chat) = (self.notes.folder(), self.chat().map(|c| c.folder.as_str()));
        let wanted = |f: &&String| page.map_or(chat == Some(f), |p| f.as_str() > p);
        let next = self.notes_waiting.keys().find(wanted).or(self.notes_waiting.keys().next());
        if let Some(folder) = next.cloned() {
            self.show_notes(&folder, now);
        }
    }

    pub fn may_change_notes(&self, now: Instant) -> bool {
        self.connected && self.notes.may(now)
    }

    /// Another background process counts its events from 1 again.
    fn another(&mut self) {
        self.last = 0;
        self.current = false;
        for i in self.chats.iter_mut().flat_map(|c| &mut c.items) {
            if let Item::Reply { began, .. } = i {
                *began = 0;
            }
        }
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        let unsent = std::mem::take(&mut self.out).into_iter().map(|(_, why)| why);
        for why in std::mem::take(&mut self.waiting).into_values().chain(unsent).collect::<Vec<_>>() {
            self.unsent(why);
        }
        for id in std::mem::take(&mut self.queue) {
            self.failed(Why::Delete(id), "The background process stopped before it was asked.".into());
        }
    }

    /// A request got no answer and never will. Words go back to where they were typed.
    pub fn unsent(&mut self, why: Why) {
        if let Why::Delete(id) = why {
            // It may have been deleted all the same. Asking for what is in it tells.
            if let Some(c) = self.get(id) {
                (c.doomed, c.loaded, c.holes) = (false, Loaded::No, true);
                c.note(UNSURE);
            }
            return;
        }
        self.failed(why, "The background process stopped before it answered.".into());
    }

    /// `why` was sent with this number.
    pub fn sent(&mut self, id: u64, why: Why) {
        self.waiting.insert(id, why);
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chats.iter().find(|c| Some(c.id) == self.selected)
    }

    /// The chats on the screen, from left to right.
    pub fn shown(&self) -> Vec<&Chat> {
        let mut ids = vec![self.selected, self.beside];
        if self.on_right {
            ids.reverse();
        }
        ids.into_iter().filter_map(|id| self.chats.iter().find(|c| Some(c.id) == id)).collect()
    }

    /// The person goes on in the other chat on the screen. Both stay where they are, so nothing there has
    /// only just come up.
    pub fn turn(&mut self) {
        if let Some(other) = self.beside {
            self.beside = self.selected.replace(other);
            self.on_right = !self.on_right;
        }
    }

    /// Shows this chat where the selected one is, or goes to it if it is next to that one.
    fn show(&mut self, id: u64) {
        if self.beside == Some(id) {
            self.turn();
        } else {
            self.selected = Some(id);
        }
    }

    /// Shows this chat next to the selected one, on the right or in place of the one that is there.
    pub fn open_beside(&mut self, id: u64, now: Instant) {
        if !self.chats.iter().any(|c| c.id == id) {
            return;
        }
        if self.selected != Some(id) && self.beside != Some(id) {
            self.on_right &= self.beside.is_some();
            self.beside = Some(id);
            self.turn();
        }
        self.select(id, now);
    }

    /// Takes the selected chat off the screen, if there is another one.
    pub fn close_pane(&mut self, now: Instant) {
        if let Some(other) = self.beside.take() {
            self.on_right = false;
            self.select(other, now);
        }
    }

    /// These chats are gone or put away, so only another one can stay on the screen.
    fn leave(&mut self, gone: impl Fn(&Chat) -> bool, now: Instant) {
        let gone =
            |id: Option<u64>| id.is_some_and(|id| self.chats.iter().find(|c| c.id == id).is_none_or(&gone));
        let (selected, beside) = (gone(self.selected), gone(self.beside));
        if beside {
            (self.beside, self.on_right) = (None, false);
        }
        if selected {
            if self.beside.is_some() {
                self.close_pane(now);
            } else {
                self.new_chat(now);
            }
        } else if beside {
            // The other one has more room now.
            self.uncovered(now);
        }
    }

    /// The chat with the first number is the one with the second number now.
    fn became(&mut self, old: u64, new: u64, now: Instant) {
        if self.selected != Some(old) && self.beside != Some(old) {
            return;
        }
        for on in [&mut self.selected, &mut self.beside] {
            if *on == Some(old) {
                *on = Some(new);
            }
        }
        if self.selected == self.beside {
            (self.beside, self.on_right) = (None, false);
        }
        self.uncovered(now);
    }

    fn get(&mut self, id: u64) -> Option<&mut Chat> {
        let c = self.chats.iter_mut().find(|c| c.id == id)?;
        c.version += 1;
        Some(c)
    }

    fn add(&mut self, folder: String, thread: Option<u64>, now: Instant) -> u64 {
        self.next += 1;
        self.chats.push(Chat {
            id: self.next,
            thread,
            latest: thread,
            folder,
            chosen: false,
            saved: None,
            name: String::new(),
            team: Team::Alone,
            loaded: Loaded::Yes,
            live: 0,
            asked: 0,
            request: 0,
            holes: false,
            items: vec![],
            status: Status::Starting,
            failed: false,
            cards: vec![],
            since: now,
            look: None,
            seen: now,
            finished: None,
            draft: String::new(),
            files: vec![],
            given_back: 0,
            model: None,
            usual: false,
            effort: None,
            unconfirmed: false,
            doing: None,
            context: None,
            mode: None,
            wanted: None,
            going: None,
            picked_mode: false,
            restarting: false,
            over: false,
            told: false,
            first: None,
            starting: false,
            doomed: false,
            version: 0,
        });
        self.next
    }

    // What the person does.

    /// Opens an empty chat, or the one that is already there. It begins in the folder that was used last,
    /// unless the person chose one.
    pub fn new_chat(&mut self, now: Instant) {
        self.begin(Team::Alone, now);
    }

    /// The same for the main chat of a project. There is one empty chat of each sort at most.
    pub fn new_project(&mut self, now: Instant) {
        self.begin(Team::Main, now);
    }

    fn begin(&mut self, team: Team, now: Instant) {
        self.notes.close();
        self.deleting = None;
        let same = |c: &Chat| c.fresh() && (c.team == Team::Main) == (team == Team::Main);
        if self.chat().is_some_and(same) {
            return;
        }
        let last = self.chat().or_else(|| self.chats.iter().rev().find(|c| !c.fresh()));
        let folder = last.map(|c| c.folder.clone()).unwrap_or_default();
        let id = match self.chats.iter_mut().find(|c| same(c)) {
            Some(c) => {
                if !c.chosen {
                    c.folder = folder;
                }
                c.id
            }
            None => {
                let id = self.add(folder, None, now);
                let (model, effort) = (self.model.clone(), self.effort);
                if let Some(c) = self.get(id) {
                    (c.model, c.effort, c.team) = (model, effort, team);
                }
                id
            }
        };
        self.show(id);
        self.uncovered(now);
    }

    /// Goes to the chat that many places further in this list, and around at its ends.
    pub fn step(&mut self, by: i32, list: &[u64], now: Instant) {
        let at = list.iter().position(|id| Some(*id) == self.selected);
        let next = match at {
            Some(at) => (at as i64 + i64::from(by)).rem_euclid(list.len() as i64) as usize,
            None => 0,
        };
        if let Some(id) = list.get(next) {
            self.select(*id, now);
        }
    }

    pub fn select(&mut self, id: u64, now: Instant) {
        self.show(id);
        self.notes.close();
        self.deleting = None;
        self.uncovered(now);
        self.load();
    }

    /// Asks for what is in the chats on the screen, if that is not here yet. It replaces what is here, so this
    /// waits until Claude does nothing in it.
    fn load(&mut self) {
        for id in [self.selected, self.beside].into_iter().flatten() {
            self.load_one(id);
        }
    }

    fn load_one(&mut self, id: u64) {
        let connected = self.connected;
        let Some(c) = self.get(id).filter(|_| connected) else { return };
        let quiet = !c.starting
            && !c.doomed
            && (c.thread.is_none() || (c.status == Status::Idle && c.cards.is_empty()));
        if let (Some(chat), Loaded::No, true) = (c.saved, c.loaded, quiet) {
            c.loaded = Loaded::Soon;
            c.asked = c.live;
            c.request += 1;
            let (id, request) = (c.id, c.request);
            self.out
                .push((Request::Entries { chat, before: None, most: PAGE }, Why::Entries(id, None, request)));
        }
    }

    /// Opens a saved chat, such as one that was found or that Claude started.
    pub fn open(&mut self, saved: u64, now: Instant) {
        let known = self.chats.iter().find(|c| c.saved == Some(saved)).map(|c| c.id);
        let known = known.or_else(|| {
            let found = self.found.iter().find(|f| f.chat.chat == saved)?.chat.clone();
            Some(self.list(found, now))
        });
        match known {
            Some(id) => self.select(id, now),
            None => self.problem = Some("This chat is not in the list. It may have been deleted.".into()),
        }
    }

    /// A model with only this chat, for a window of its own. It knows what this one knows, as if its connection
    /// had been lost and came back. What is not sent yet stays here.
    pub fn alone(&self, id: u64, now: Instant) -> Option<Self> {
        let here = self.chats.iter().find(|c| c.id == id && c.saved.is_some() && !c.doomed)?;
        let mut c = here.clone();
        c.mode = c.mode.filter(|_| c.thread.is_some()).or(Some(self.mode_of(here)));
        (c.look, c.first, c.going) = (None, None, None);
        (c.starting, c.restarting, c.picked_mode) = (false, false, false);
        (c.since, c.seen) = (now, now);
        c.sent();
        if c.loaded == Loaded::Soon {
            c.loaded = Loaded::No;
        }
        Some(Self {
            chats: vec![c],
            selected: Some(id),
            limits: self.limits.clone(),
            process: self.process,
            last: self.last,
            next: self.next,
            ..Self::default()
        })
    }

    /// Another window says what the person did there.
    pub fn told(&mut self, t: Tell, now: Instant) {
        let chat = match &t {
            Tell::Problem(p) => return self.problem = Some(p.clone()),
            Tell::Chosen { chat, .. }
            | Tell::Named { chat, .. }
            | Tell::Deleted { chat }
            | Tell::Draft { chat, .. } => *chat,
        };
        let Some(id) = self.chats.iter().find(|c| c.saved == Some(chat)).map(|c| c.id) else { return };
        let Some(c) = self.get(id) else { return };
        match t {
            Tell::Chosen { mode, model, effort, .. } if c.thread.is_none() && !c.starting => {
                (c.mode, c.wanted, c.model, c.effort) = (Some(mode), None, model, effort);
            }
            Tell::Named { title, .. } => c.name = title,
            // One that is starting finds out by itself.
            Tell::Deleted { .. } if !c.starting => {
                c.stopped();
                let before = self.tell.len();
                self.vanished(id, now);
                // The other window knows.
                self.tell.truncate(before);
            }
            Tell::Draft { text, files, .. } => {
                let parts = [c.draft.as_str(), &text].into_iter().filter(|p| !p.is_empty());
                c.draft = parts.collect::<Vec<_>>().join("\n");
                c.files.retain(|f| !files.contains(f));
                c.files.extend(files);
                c.given_back += 1;
            }
            _ => {}
        }
    }

    /// Tells the other windows what this chat goes on with, if it does not run.
    fn chosen(&mut self, id: u64) {
        let Some(c) = self.chats.iter().find(|c| c.id == id && c.thread.is_none()) else { return };
        if let Some(chat) = c.saved {
            let (mode, model, effort) = (self.mode_of(c), c.model.clone(), c.effort);
            self.tell.push(Tell::Chosen { chat, mode, model, effort });
        }
    }

    /// The window is closed, and others are open. Is something under way that the person sent or confirmed?
    pub fn closing(&mut self) -> bool {
        // Nobody can answer this here any more.
        let asked: Vec<_> = self.chats.iter().filter(|c| c.look.is_some()).map(|c| c.id).collect();
        asked.into_iter().for_each(|id| self.give_back(id));
        let mut waiting = self.waiting.values().chain(self.out.iter().map(|(_, w)| w));
        self.connected
            && (self.busy_deleting()
                || self.chats.iter().any(|c| c.starting)
                || waiting.any(|w| matches!(w, Why::Say(..))))
    }

    /// The window is closed and done. What is not sent goes to another one.
    pub fn leave_drafts(&mut self) {
        for c in &mut self.chats {
            let Some(chat) = c.saved.filter(|_| !(c.draft.is_empty() && c.files.is_empty())) else {
                continue;
            };
            let (text, files) = (std::mem::take(&mut c.draft), std::mem::take(&mut c.files));
            self.tell.push(Tell::Draft { chat, text, files });
        }
        self.tell.extend(self.problem.take().filter(|_| self.connected).map(Tell::Problem));
    }

    /// Adds a saved chat, below those that are here. Returns the window's number for it.
    fn list(&mut self, saved: proven_link::Chat, now: Instant) -> u64 {
        if let Some(c) = self.chats.iter_mut().find(|c| c.saved == Some(saved.chat)) {
            (c.name, c.team) = (saved.title, saved.team);
            return c.id;
        }
        let id = self.add(saved.folder, None, now);
        if let Some(mut c) = self.chats.pop() {
            (c.saved, c.name, c.loaded, c.status) = (Some(saved.chat), saved.title, Loaded::No, Status::Idle);
            c.team = saved.team;
            self.chats.insert(0, c);
        }
        id
    }

    pub fn search(&mut self, words: &str) {
        words.trim().clone_into(&mut self.words);
        self.searched = false;
        if self.words.is_empty() {
            self.found.clear();
        }
        self.look_for();
    }

    /// One search at a time. The next one begins when the answer to the last one is here.
    fn look_for(&mut self) {
        let busy = |w: &Why| matches!(w, Why::Search(_));
        if self.connected
            && !self.words.is_empty()
            && !self.waiting.values().chain(self.out.iter().map(|(_, w)| w)).any(busy)
        {
            let words = self.words.clone();
            self.out.push((Request::Search { words: words.clone(), most: 50 }, Why::Search(words)));
        }
    }

    pub fn rename(&mut self, title: &str) {
        let title = title.trim();
        if let Some((id, chat)) = self.chat().filter(|c| !c.doomed).and_then(|c| Some((c.id, c.saved?))) {
            if self.connected && !title.is_empty() {
                let request = Request::RenameChat { chat, title: title.to_owned() };
                self.out.push((request, Why::Rename(id, title.to_owned())));
            }
        }
    }

    /// The person may want to delete the picked chats, or else the selected one, and is asked first.
    pub fn ask_delete(&mut self, now: Instant) {
        let ids: Vec<u64> = match &self.picked {
            Some(picked) => {
                self.chats.iter().filter(|c| picked.contains(&c.id) && c.may_delete()).map(|c| c.id).collect()
            }
            None => self.chat().filter(|c| c.may_delete()).map(|c| c.id).into_iter().collect(),
        };
        let picked = self.picked.as_ref().map_or(0, BTreeSet::len);
        if ids.is_empty() {
            self.stay(picked);
            self.deleting = None;
        } else {
            self.deleting = Some((ids, now));
        }
    }

    /// Says that this many of the picked chats are left as they are.
    fn stay(&mut self, chats: usize) {
        self.problem = match chats {
            0 => return,
            1 => Some("1 chat stays, because Claude is busy in it.".into()),
            n => Some(format!("{n} chats stay, because Claude is busy in them.")),
        };
    }

    /// The titles of the chats that the question is about.
    pub fn to_delete(&self) -> Vec<String> {
        let ids = self.deleting.as_ref().map_or(&[][..], |(ids, _)| ids);
        self.chats.iter().rev().filter(|c| ids.contains(&c.id)).map(Chat::title).collect()
    }

    /// Begins or ends picking several chats.
    pub fn pick_some(&mut self, on: bool) {
        self.deleting = None;
        self.picked = on.then(BTreeSet::new);
    }

    pub fn pick(&mut self, id: u64) {
        let saved = self.chats.iter().any(|c| c.id == id && c.saved.is_some());
        if let Some(picked) = self.picked.as_mut().filter(|_| saved && self.deleting.is_none()) {
            if !picked.remove(&id) {
                picked.insert(id);
            }
        }
    }

    /// Puts these chats away, and ends those that run. Returns their numbers in the history. A chat in which
    /// Claude is busy stays.
    pub fn archive(&mut self, ids: &[u64], now: Instant) -> Vec<u64> {
        let mut saved = vec![];
        for c in self.chats.iter().filter(|c| ids.contains(&c.id) && c.may_delete()) {
            if let Some(thread) = c.thread {
                if !self.connected {
                    continue;
                }
                self.out.push((Request::End { thread }, Why::Other));
            }
            saved.extend(c.saved);
        }
        self.leave(|c| c.saved.is_some_and(|s| saved.contains(&s)), now);
        self.picked = None;
        self.stay(ids.len().saturating_sub(saved.len()));
        saved
    }

    pub fn keep(&mut self) {
        self.deleting = None;
    }

    /// Is a deletion that the person confirmed still under way?
    pub fn busy_deleting(&self) -> bool {
        self.chats.iter().any(|c| c.doomed)
    }

    /// No chat runs or is about to, and nothing that was asked for is under way.
    pub fn at_rest(&self) -> bool {
        self.connected
            && self.waiting.is_empty()
            && self.out.is_empty()
            && !self.chats.iter().any(|c| {
                c.thread.is_some() || c.starting || c.doomed || c.look.is_some() || c.first.is_some()
            })
    }

    /// The person wrote something that Claude does not have yet: a message, its files, or a note.
    pub fn has_unsent(&self) -> bool {
        let written = |c: &Chat| !(c.draft.is_empty() && c.files.is_empty() && c.first.is_none());
        let mut asked = self.waiting.values().chain(self.out.iter().map(|(_, w)| w));
        self.chats.iter().any(written) || self.notes.unsaved() || asked.any(|w| matches!(w, Why::Say(..)))
    }

    /// The window is closing, so nothing new begins.
    pub fn start_nothing(&mut self) {
        self.out.retain(|(_, why)| !matches!(why, Why::Start(_)));
    }

    /// Is the person being asked, and for long enough to mean the answer?
    pub fn deleting(&self, now: Instant) -> Option<bool> {
        let (ids, since) = self.deleting.as_ref()?;
        (self.picked.is_some() || ids.iter().all(|id| self.selected == Some(*id)))
            .then(|| self.connected && now.duration_since(*since) >= SETTLE)
    }

    pub fn delete(&mut self, now: Instant) {
        if self.deleting(now) != Some(true) {
            return;
        }
        self.picked = None;
        for id in self.deleting.take().map(|(ids, _)| ids).unwrap_or_default() {
            self.delete_one(id);
        }
    }

    fn delete_one(&mut self, id: u64) {
        let Some(c) = self.get(id).filter(|c| c.may_delete()) else { return };
        // Until the answer is here, nothing else can be done with it.
        c.doomed = true;
        let thread = c.thread;
        if let Some(thread) = thread {
            // Claude waits for the next message in it, so it has to end first.
            self.out.push((Request::End { thread }, Why::End(id)));
        } else {
            self.delete_now(id);
        }
    }

    fn delete_now(&mut self, id: u64) {
        self.queue.push_back(id);
        self.delete_next();
    }

    /// Asks for the next deletions, a few at a time.
    fn delete_next(&mut self) {
        let asked = self.out.iter().map(|(_, why)| why).chain(self.waiting.values());
        let mut room = 4usize.saturating_sub(asked.filter(|why| matches!(why, Why::Delete(_))).count());
        while room > 0 {
            let Some(id) = self.queue.pop_front() else { return };
            if let Some(chat) = self.get(id).and_then(|c| c.saved) {
                self.out.push((Request::DeleteChat { chat }, Why::Delete(id)));
                room -= 1;
            }
        }
    }

    /// Closes every step that the person opened, because another view opens or hides them by itself.
    pub fn close_tools(&mut self) {
        for c in &mut self.chats {
            c.version += 1;
            for i in &mut c.items {
                if let Item::Tool { open, .. } | Item::Passed { open, .. } = i {
                    *open = false;
                }
            }
        }
    }

    /// The person may want to know this, if they do not see it.
    fn alert(&mut self, id: u64, what: Alert) {
        if self.current {
            self.alerts.push((id, what));
        }
    }

    /// What is on the screen was not there until now, or was in another place. What it asks has only just
    /// come up, however long it waited.
    pub fn uncovered(&mut self, now: Instant) {
        for id in [self.selected, self.beside].into_iter().flatten() {
            if let Some(c) = self.get(id) {
                (c.since, c.seen) = (now, now);
            }
        }
        self.notes.uncovered(now);
        if let Some((_, since)) = &mut self.deleting {
            *since = now;
        }
    }

    pub fn draft(&mut self, text: &str) {
        if let Some(c) = self.chats.iter_mut().find(|c| Some(c.id) == self.selected) {
            text.clone_into(&mut c.draft);
        }
    }

    /// These files go with the next message. Returns false if one of them cannot.
    pub fn attach(&mut self, id: u64, files: Vec<String>) -> bool {
        let Some(c) = self.get(id) else { return false };
        let mut all = true;
        for f in files {
            if !files::may_attach(&f) {
                all = false;
            } else if !c.files.contains(&f) {
                c.files.push(f);
            }
        }
        all
    }

    /// Takes a file away again.
    pub fn detach(&mut self, at: usize) -> Option<String> {
        let c = self.selected.and_then(|id| self.get(id))?;
        (at < c.files.len()).then(|| c.files.remove(at))
    }

    /// Chooses the folder of a chat that has not begun. Kept as typed, because the person may not be done.
    pub fn folder(&mut self, id: u64, folder: &str) {
        if let Some(c) = self.get(id).filter(|c| c.fresh()) {
            folder.clone_into(&mut c.folder);
            c.chosen = !folder.trim().is_empty();
        }
    }

    /// Can the model of the selected chat be chosen now? One that runs has to end first, so Claude may not
    /// be busy in it, and it must be saved to go on.
    pub fn may_choose_model(&self) -> bool {
        self.chat().is_some_and(|c| self.may_choose_model_of(c))
    }

    pub fn may_choose_model_of(&self, c: &Chat) -> bool {
        let idle = c.saved.is_some() && c.status == Status::Idle && c.cards.is_empty() && self.connected;
        !c.starting && !c.doomed && (c.thread.is_none() || idle)
    }

    /// Chooses the model of the selected chat.
    pub fn choose_model(&mut self, name: &str) {
        if !self.may_choose_model() {
            return;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return };
        // Without a model, the person's own settings count too. A chat that goes on would keep its old one.
        let model = Some(name.to_owned()).filter(|n| n != USUAL || !c.fresh());
        if c.model == model || (name == USUAL && c.usual && c.model.is_none()) {
            return;
        }
        c.model.clone_from(&model);
        let id = c.id;
        match c.thread {
            // Its thread is ended already.
            Some(_) if c.restarting => {}
            Some(thread) => {
                c.restarting = true;
                self.out.push((Request::End { thread }, Why::Restart(id)));
            }
            None if c.fresh() => self.model = model,
            None => self.chosen(id),
        }
    }

    /// How much Claude thinks before it answers in this chat, if that is known.
    pub fn effort_of(c: &Chat) -> Option<Effort> {
        c.doing.filter(|_| c.thread.is_some()).or(c.effort)
    }

    /// Can that be chosen now? It counts from the next message, so also while Claude is busy.
    pub fn may_choose_effort(&self) -> bool {
        self.may_choose_mode()
    }

    /// `None` leaves it to Claude, which only a chat that does not run can go back to.
    pub fn choose_effort(&mut self, effort: Option<Effort>) {
        if !self.may_choose_effort() {
            return;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return };
        match (c.thread, effort) {
            (Some(thread), Some(effort)) => {
                self.out.push((Request::SetEffort { thread, effort }, Why::Other));
            }
            (Some(_), None) => return,
            (None, _) if c.fresh() => self.effort = effort,
            (None, _) => {}
        }
        if let Some(c) = self.selected.and_then(|id| self.get(id)) {
            c.effort = effort;
            c.unconfirmed = c.thread.is_some();
            let id = c.id;
            self.chosen(id);
        }
    }

    /// The mode that Claude is in, or will start in.
    pub fn mode_of(&self, c: &Chat) -> Mode {
        // The choice may also have been refused, so it only ever makes this stricter.
        let wanted = c.wanted.filter(|w| c.thread.is_none() && c.mode.is_none_or(|m| *w < m));
        let folder = || self.modes.get(c.folder.trim()).copied();
        c.going.or(wanted).or(c.mode).or_else(folder).unwrap_or_default()
    }

    /// Can the mode of the selected chat be chosen now? Also while Claude is busy in it.
    pub fn may_choose_mode(&self) -> bool {
        self.chat().is_some_and(|c| self.may_choose_mode_of(c))
    }

    /// The same goes for the effort.
    pub fn may_choose_mode_of(&self, c: &Chat) -> bool {
        self.connected && !c.starting && !c.restarting && !c.doomed
    }

    /// Chooses the mode of the selected chat. What is shown changes once Claude says that it is in it.
    pub fn choose_mode(&mut self, mode: Mode) {
        if !self.may_choose_mode() {
            return;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return };
        let folder = c.folder.trim().to_owned();
        if let Some(thread) = c.thread {
            c.wanted = Some(mode);
            self.out.push((Request::SetMode { thread, mode }, Why::Other));
        } else {
            (c.mode, c.wanted, c.picked_mode) = (Some(mode), None, true);
            let id = c.id;
            // Its main chat can start it again without this window.
            if let Some(chat) = c.saved {
                self.out.push((Request::KeepMode { chat, mode }, Why::Other));
            }
            self.chosen(id);
        }
        self.keep_mode(folder, mode);
    }

    fn keep_mode(&mut self, folder: String, mode: Mode) {
        if !folder.is_empty() && self.modes.insert(folder.clone(), mode) != Some(mode) {
            self.keep_modes.push((folder, mode));
        }
    }

    /// Says something in the selected chat, and starts the chat first if it is not running. Returns
    /// false when it was not taken, so that the words stay where they are.
    pub fn say(&mut self, text: &str) -> bool {
        if !self.connected {
            return false;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return false };
        let text = files::join(text.trim(), &c.files);
        let text = text.as_str();
        if text.is_empty() {
            return false;
        }
        let id = c.id;
        if c.restarting && !c.starting && !c.doomed {
            c.first = Some(text.to_owned());
            c.sent();
            c.starting = true;
            return true;
        }
        if let Some(thread) = c.thread.filter(|_| !c.doomed && !c.restarting) {
            c.sent();
            let request = Request::Say { thread, text: text.to_owned() };
            self.out.push((request, Why::Say(id, text.to_owned())));
            return true;
        }
        if c.starting || c.doomed || (c.loaded == Loaded::Soon && c.items.is_empty()) {
            return false;
        }
        if c.folder.trim().is_empty() {
            let known = c.items.is_empty();
            self.problem = Some(if known {
                "Choose a folder first.".into()
            } else {
                "The folder of this chat is no longer known, so it cannot go on. Start a new chat.".into()
            });
            return false;
        }
        c.first = Some(text.to_owned());
        c.sent();
        self.go_on(id);
        true
    }

    /// Starts the chat, if the person has said something for it.
    fn go_on(&mut self, id: u64) {
        // From here on it is what the person saw when they pressed, whatever the folder turns out to be.
        let mode = self.chats.iter().find(|c| c.id == id).map(|c| self.mode_of(c));
        let Some(c) = self.get(id).filter(|c| c.first.is_some() && !c.doomed) else { return };
        c.going = mode;
        c.starting = true;
        c.look = None;
        let folder = c.folder.trim().to_owned();
        self.out.push((Request::Look { folder, program: None }, Why::Look(id)));
    }

    /// Has the question about trust been on the screen long enough to be meant?
    pub fn may_trust(&self, now: Instant) -> bool {
        self.chat().is_some_and(|c| self.may_trust_in(c, now))
    }

    pub fn may_trust_in(&self, c: &Chat, now: Instant) -> bool {
        self.connected && c.look.is_some() && now.duration_since(c.seen) >= SETTLE
    }

    /// The person agrees to exactly what `look` showed them.
    pub fn trust(&mut self, now: Instant) {
        if !self.may_trust(now) {
            return;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return };
        let id = c.id;
        if let Some(l) = c.look.take() {
            self.out.push((Request::Trust { folder: l.folder, seen: l.seen }, Why::Trust(id)));
        }
    }

    pub fn do_not_trust(&mut self) {
        if let Some(id) = self.selected {
            self.give_back(id);
        }
    }

    /// Nothing was started, so the words go back to where they were typed.
    fn give_back(&mut self, id: u64) {
        if let Some(c) = self.get(id) {
            c.starting = false;
            c.going = None;
            c.look = None;
            if let Some(first) = c.first.take() {
                c.given_back += 1;
                let (words, files) = files::split(&first);
                let files: Vec<_> = files.into_iter().map(str::to_owned).collect();
                c.files.retain(|f| !files.contains(f));
                c.files.splice(..0, files);
                let parts = [words, c.draft.as_str()].into_iter().filter(|p| !p.is_empty());
                c.draft = parts.collect::<Vec<_>>().join("\n");
            }
        }
        self.load();
    }

    /// The card that is shown, if it may be answered with "Allow" now.
    pub fn may_allow(&self, now: Instant) -> bool {
        self.chat().is_some_and(|c| self.may_allow_in(c, now))
    }

    pub fn may_allow_in(&self, c: &Chat, now: Instant) -> bool {
        let answered = |w: &Why| *w == Why::Answer(c.id);
        self.connected
            && !c.cards.is_empty()
            && now.duration_since(c.since) >= SETTLE
            && !self.waiting.values().chain(self.out.iter().map(|(_, w)| w)).any(answered)
    }

    /// The person answered this card, which must be the one that is shown. Every thread counts its cards
    /// from 1.
    pub fn answer(&mut self, thread: u64, card: u64, allow: bool, now: Instant) {
        self.press(thread, card, allow, None, now);
    }

    /// The same, for a plan and how to carry it out.
    pub fn begin_plan(&mut self, thread: u64, card: u64, then: Mode, now: Instant) {
        self.press(thread, card, true, Some(then), now);
    }

    fn press(&mut self, thread: u64, card: u64, allow: bool, then: Option<Mode>, now: Instant) {
        if allow && !self.may_allow(now) {
            return;
        }
        let shown = |c: &&Chat| c.thread == Some(thread) && c.cards.first().is_some_and(|f| f.card == card);
        let Some(c) = self.chat().filter(shown) else { return };
        let (id, plan) = (c.id, c.cards.first().is_some_and(|c| c.plan));
        if allow && plan {
            if let Some(c) = self.get(id) {
                c.wanted = then;
            }
        }
        let request = if allow {
            Request::Allow { thread, card, then: then.filter(|_| plan) }
        } else {
            Request::Deny { thread, card, why: if plan { PLAN_ON.into() } else { String::new() } }
        };
        self.out.push((request, Why::Answer(id)));
    }

    pub fn interrupt(&mut self) {
        if let Some(thread) = self.chat().and_then(|c| c.thread) {
            self.out.push((Request::Interrupt { thread }, Why::Other));
        }
    }

    /// Ends the thread. The chat stays, and can be continued.
    pub fn end(&mut self) {
        if let Some(thread) = self.chat().and_then(|c| c.thread) {
            self.out.push((Request::End { thread }, Why::Other));
        }
    }

    pub fn stop_everything(&mut self) {
        self.out.push((Request::StopEverything {}, Why::Other));
    }

    /// "Resume" takes the place of "Stop everything", so a double click must not reach it.
    pub fn may_resume(&self, now: Instant) -> bool {
        self.connected && self.halted.is_some_and(|t| now.duration_since(t) >= SETTLE)
    }

    pub fn resume(&mut self, now: Instant) {
        if !self.may_resume(now) {
            return;
        }
        self.out.push((Request::Resume {}, Why::Other));
    }

    /// Shows or hides what a tool was given and what came back, or all of what another chat wrote.
    pub fn open_tool(&mut self, item: usize) {
        if let Some(c) = self.selected.and_then(|id| self.get(id)) {
            if let (Some(Item::Earlier(before)), Some(chat), Loaded::Yes) =
                (c.items.get(item), c.saved, c.loaded)
            {
                let (id, before, request) = (c.id, Some(*before), c.request + 1);
                c.request = request;
                c.loaded = Loaded::Soon;
                self.out
                    .push((Request::Entries { chat, before, most: PAGE }, Why::Entries(id, before, request)));
                return;
            }
            if let Some(Item::Tool { open, .. } | Item::Passed { open, .. }) = c.items.get_mut(item) {
                *open = !*open;
            }
        }
    }

    // What the background process says.

    pub fn receive(&mut self, m: Message, now: Instant) {
        match m {
            Message::Welcome { .. } => {}
            Message::Answer { id, result } => {
                let Some(why) = self.waiting.remove(&id) else { return };
                match result {
                    Ok(reply) => self.answered(why, reply, now),
                    // Someone else was faster, or nothing was ever said in it.
                    Err(e) if e == GONE && matches!(why, Why::Delete(_)) => {
                        self.answered(why, Reply::Deleted { left: vec![] }, now);
                    }
                    Err(e) => match why {
                        Why::Entries(id, _, request) if e == GONE => {
                            if self.get(id).is_some_and(|c| c.request == request) {
                                self.gone(id, now);
                            }
                        }
                        why => self.failed(why, e),
                    },
                }
                self.delete_next();
            }
            Message::Event { number, thread, event } => {
                // After a reconnection the recent events come again.
                if number > self.last {
                    let missed = self.last > 0 && number > self.last + 1;
                    self.last = number;
                    if missed {
                        self.gap();
                    }
                    self.event(number, thread, event, now);
                }
            }
            Message::State(s) => self.state(s, now),
        }
    }

    /// Moves a chat above the others, which is the end of this list.
    fn first(&mut self, id: u64) {
        if let Some(at) = self.chats.iter().position(|c| c.id == id) {
            self.chats[at..].rotate_left(1);
        }
    }

    fn gap(&mut self) {
        for c in &mut self.chats {
            c.version += 1;
            if c.saved.is_some() {
                // It can have gone on in another window, even if it does not run now.
                (c.loaded, c.holes) = (Loaded::No, true);
            }
            if c.thread.is_some() {
                c.over = true;
                c.note(MISSED);
            }
        }
    }

    fn answered(&mut self, why: Why, reply: Reply, now: Instant) {
        match (why, reply) {
            (Why::Look(id), Reply::Look(l)) => {
                let Some(c) = self.get(id).filter(|c| c.starting) else { return };
                c.folder.clone_from(&l.folder);
                if l.trusted {
                    self.start(id);
                } else {
                    (c.look, c.seen) = (Some(l), now);
                }
            }
            (Why::Trust(id), _) => self.start(id),
            (Why::Start(id), Reply::Started { thread, chat }) => {
                self.started(id, thread, now);
                if let Some(c) = self.get(id) {
                    c.saved = chat.or(c.saved);
                }
                self.only(id, now);
            }
            (Why::Chats(skip), Reply::Chats(chats)) => {
                let more = chats.len() as u32 >= PAGE && skip + PAGE < LISTED;
                // A new chat begins in the folder that was used last, unless the person chose one.
                let last = chats.first().filter(|_| skip == 0).map(|c| c.folder.clone());
                if let Some(last) = last {
                    let empty = self.chats.iter_mut().filter(|c| c.fresh() && c.folder.is_empty());
                    empty.for_each(|c| c.folder.clone_from(&last));
                }
                for c in chats {
                    self.list(c, now);
                }
                if more {
                    self.ask_chats(skip + PAGE);
                }
                // The selected one may have waited for a connection.
                self.load();
            }
            (Why::Search(words), Reply::Found(found)) => {
                if self.words == words {
                    (self.found, self.searched) = (found, true);
                } else {
                    self.look_for();
                }
            }
            (Why::Entries(id, before, request), Reply::Entries(entries)) => {
                if self.get(id).is_some_and(|c| c.request == request) {
                    self.entries(id, before, entries);
                }
            }
            (Why::Rename(id, title), _) => {
                if let Some(c) = self.get(id) {
                    c.name.clone_from(&title);
                    let chat = c.saved;
                    self.tell.extend(chat.map(|chat| Tell::Named { chat, title }));
                }
                self.look_for();
            }
            (Why::Delete(id), Reply::Deleted { left }) => {
                if !left.is_empty() {
                    self.problem = Some(format!(
                        "The chat is deleted, but these could not be removed yet and will be tried again:\n{}",
                        left.join("\n")
                    ));
                }
                self.remove(id, now);
            }
            (Why::Pictures, Reply::Pictures(days)) => self.pictures.days(days),
            (Why::Notes(notes::Why::List(folder)), Reply::Notes(all)) => {
                self.problem = self.notes.listed(&folder, all, now).or(self.problem.take());
                self.pass_on();
            }
            (Why::Notes(why), _) => self.on_notes(|n| n.done(why, now)),
            _ => {}
        }
    }

    /// The history no longer has this chat.
    fn remove(&mut self, id: u64, now: Instant) {
        let saved = self.chats.iter().find(|c| c.id == id).and_then(|c| c.saved);
        self.found.retain(|f| Some(f.chat.chat) != saved);
        self.deleted.push((id, saved));
        self.tell.extend(saved.map(|chat| Tell::Deleted { chat }));
        if let Some(at) = self.chats.iter().position(|c| c.id == id) {
            let c = self.chats.remove(at);
            self.forgotten.extend(c.unsent());
        }
        self.leave(|_| false, now);
    }

    /// The same, found out by asking for what is in it.
    fn gone(&mut self, id: u64, now: Instant) {
        let Some(c) = self.get(id).filter(|c| c.loaded == Loaded::Soon) else { return self.load() };
        if c.thread.is_some() || c.starting || c.live != c.asked {
            // Something happened since, so this answer may be out of date.
            let again = c.live != c.asked;
            c.loaded = Loaded::No;
            // Without news, the next event or a refused start asks again. Asking now could go on forever.
            if again {
                self.load();
            }
            return;
        }
        self.vanished(id, now);
    }

    /// The chat is not in the history any more. It goes, unless something is typed there.
    fn vanished(&mut self, id: u64, now: Instant) {
        let Some(c) = self.get(id) else { return };
        c.items.retain(|i| !is_ours(i));
        if c.items.is_empty() && c.draft.is_empty() && c.files.is_empty() {
            return self.remove(id, now);
        }
        c.not_saved();
        if c.items.iter().any(|i| !matches!(i, Item::Note(_))) {
            if c.draft.is_empty() && c.files.is_empty() {
                return self.remove(id, now);
            }
            // What the person is typing stays, and starts a new chat when it is sent.
            c.items.clear();
        }
        // A chat that ended before anything was said in it is forgotten too. Its notes say why it ended.
        c.note(GONE);
    }

    /// Puts what was said earlier above what is here.
    fn entries(&mut self, id: u64, before: Option<u64>, entries: Vec<proven_link::Entry>) {
        use proven_link::Kind;
        let Some(c) = self.get(id).filter(|c| c.loaded == Loaded::Soon) else { return };
        let first = entries.first().map(|e| e.entry).filter(|_| entries.len() as u32 >= PAGE);
        let mut entries = entries;
        let mut here = std::mem::take(&mut c.items);
        if before.is_some() {
            if matches!(here.first(), Some(Item::Earlier(_))) {
                here.remove(0);
            }
        } else if c.live != c.asked {
            // Something happened since, which may or may not be in this answer.
            (c.items, c.loaded) = (here, Loaded::No);
            return self.load();
        } else {
            here.retain(|i| !is_ours(i));
            if let Some((saved, live)) = overlap(&entries, &here).filter(|_| !c.holes) {
                // What happened while this window was looking says more than what is saved.
                entries.truncate(saved);
                here.drain(..live);
            } else {
                // Notes are not saved. Those at the end say how things are now.
                let end = here.iter().rposition(|i| !matches!(i, Item::Note(_))).map_or(0, |i| i + 1);
                here.drain(..end);
                c.over = true;
            }
            c.holes = false;
        }
        c.loaded = Loaded::Yes;
        let mut old: Vec<Item> = vec![];
        for e in entries {
            let tool = |allowed| {
                let (tool, details) = e.text.split_once('\n').unwrap_or((&e.text, ""));
                let (tool, details) = (tool.to_owned(), details.to_owned());
                Item::Tool {
                    call: String::new(),
                    tool,
                    details,
                    allowed,
                    done: None,
                    change: None,
                    open: false,
                }
            };
            let item = match e.kind {
                Kind::Said => Item::Said(e.text),
                Kind::Reply => Item::Reply { began: 0, text: e.text },
                Kind::Allowed => tool(Some(true)),
                Kind::Denied => tool(Some(false)),
                Kind::Unanswered => tool(None),
                Kind::Passed => match numbered(&e.text) {
                    Some((from, text)) => Item::Passed { from, text: text.to_owned(), open: false },
                    None => Item::Passed { from: 0, text: e.text, open: false },
                },
                Kind::Began => match numbered(&e.text) {
                    Some((chat, title)) => Item::Began { chat, title: title.to_owned() },
                    None => continue,
                },
                Kind::Changed => match Change::read(&e.text) {
                    Some(new) => {
                        if let Some(change) = asked_for(&mut old, &new.file) {
                            *change = Some(new);
                            continue;
                        }
                        changed(new)
                    }
                    None => continue,
                },
            };
            old.push(item);
        }
        c.items = first.map(Item::Earlier).into_iter().chain(old).chain(here).collect();
        self.name_started();
    }

    fn start(&mut self, id: u64) {
        let Some(mode) = self.chats.iter().find(|c| c.id == id).map(|c| self.mode_of(c)) else { return };
        let Some(c) = self.get(id) else { return };
        let (folder, chat, model, effort) = (c.folder.clone(), c.saved, c.model.clone(), c.effort);
        let main = chat.is_none() && c.team == Team::Main;
        let picked = std::mem::take(&mut c.picked_mode);
        c.usual |= chat.is_none() && model.is_none();
        if chat.is_none() && !c.items.is_empty() {
            c.note("This chat is not saved, so Claude does not know what is above.");
        }
        if picked {
            // Its usual name is only known now.
            self.keep_mode(folder.clone(), mode);
        }
        self.out.push((Request::Start { folder, chat, model, effort, mode, main }, Why::Start(id)));
    }

    fn started(&mut self, id: u64, thread: u64, now: Instant) {
        // Its first events can arrive before the answer that says whose it is, and so can its end.
        let early = self.chats.iter().position(|c| c.latest == Some(thread) && c.id != id);
        let early = early.map(|i| self.chats.remove(i));
        if let Some(e) = &early {
            self.became(e.id, id, now);
        }
        let Some(c) = self.get(id) else { return };
        c.starting = false;
        let going = c.going.take();
        if let Some(e) = early {
            c.mode = e.mode.or(going);
            c.items.extend(e.items);
            (c.cards, c.since, c.status, c.over) = (e.cards, now, e.status, e.over);
            c.failed = e.failed;
            if e.team != Team::Alone {
                c.team = e.team;
            }
            (c.thread, c.latest) = (e.thread, e.latest);
            c.saved = e.saved.or(c.saved);
        } else if c.latest != Some(thread) {
            (c.thread, c.latest) = (Some(thread), Some(thread));
            c.mode = going;
            c.status = Status::Starting;
        }
        if c.thread.is_none() {
            self.give_back(id);
        } else if let Some(text) = c.first.take() {
            self.out.push((Request::Say { thread, text: text.clone() }, Why::Say(id, text)));
        }
    }

    fn failed(&mut self, why: Why, problem: String) {
        if let (Why::Start(id), GONE) = (&why, problem.as_str()) {
            // It was deleted, or it ended before anything was said in it. The person still wants an answer
            // to what they wrote, so it goes on as a new chat, which says that Claude knows nothing.
            if let Some(c) = self.get(*id).filter(|c| c.saved.is_some()) {
                c.not_saved();
                for i in c.items.iter_mut().filter(|i| is_ours(i)) {
                    let unsure = matches!(i, Item::Note(n) if n == UNSURE);
                    *i = Item::Note(if unsure { GONE } else { LOST }.into());
                }
                return self.start(*id);
            }
        }
        match why {
            // It has already ended by itself, and the deletion goes on.
            Why::End(id) | Why::Restart(id) if self.get(id).is_none_or(|c| c.thread.is_none()) => return,
            Why::Restart(id) => {
                if let Some(c) = self.get(id) {
                    // It may go on as it was.
                    (c.restarting, c.model, c.usual) = (false, None, false);
                }
                self.give_back(id);
            }
            Why::Look(id) | Why::Trust(id) | Why::Start(id) => self.give_back(id),
            Why::Say(id, text) => {
                if let Some(c) = self.get(id) {
                    c.first = Some(text);
                    let starting = c.starting;
                    self.give_back(id);
                    if let Some(c) = self.get(id) {
                        c.starting = starting;
                    }
                }
            }
            Why::Entries(id, before, request) => {
                let same = |c: &&mut Chat| c.loaded == Loaded::Soon && c.request == request;
                if let Some(c) = self.get(id).filter(same) {
                    // Pressing it again tries again.
                    c.loaded = if before.is_some() { Loaded::Yes } else { Loaded::No };
                }
            }
            Why::Search(words) => {
                if self.words != words {
                    self.look_for();
                }
            }
            Why::End(id) | Why::Delete(id) => {
                if let Some(c) = self.get(id) {
                    c.doomed = false;
                    // Stays, unlike a problem with the connection, which goes when that is back.
                    c.note(format!("This chat was not deleted. {problem}"));
                }
            }
            Why::Notes(why) => self.on_notes(|n| n.failed(why, Instant::now())),
            Why::Answer(_) | Why::Other | Why::Pictures | Why::Chats(_) | Why::Rename(..) => {}
        }
        self.problem = Some(problem);
    }

    fn event(&mut self, number: u64, thread: u64, e: Event, now: Instant) {
        let known = self.chats.iter().find(|c| c.thread == Some(thread)).map(|c| c.id);
        let id = known.unwrap_or_else(|| match &e {
            // A chat that goes on after it ended stays one chat.
            Event::Started { chat, .. } => {
                let same = |c: &&mut Chat| c.thread.is_none() && chat.is_some() && c.saved == *chat;
                match self.chats.iter_mut().find(same) {
                    Some(c) => {
                        c.join(thread);
                        c.id
                    }
                    None => self.beginning_unknown(thread, now),
                }
            }
            _ => {
                let id = self.beginning_unknown(thread, now);
                if let Some(c) = self.get(id) {
                    c.note(EARLIER);
                }
                id
            }
        });
        let ended = matches!(e, Event::TurnEnded { .. } | Event::Ended { .. });
        let Some(c) = self.get(id) else { return };
        c.live += 1;
        match e {
            Event::Mode { mode } => c.is_in(mode),
            Event::Started { folder, chat, mode, team, .. } => {
                (c.folder, c.team) = (folder, team);
                c.is_in(mode);
                c.saved = chat.or(c.saved);
                self.only(id, now);
                self.name_started();
            }
            Event::Ready {} => {
                if c.status == Status::Starting {
                    c.status = Status::Idle;
                }
            }
            Event::Loaded { .. } => {}
            Event::Said { text } => self.heard(id, Item::Said(text)),
            Event::Passed { from, text } => self.heard(id, Item::Passed { from, text, open: false }),
            Event::Began { chat, title } => {
                c.items.push(Item::Began { chat, title });
                self.name_started();
            }
            Event::Text { text } => {
                c.working();
                // A note in the middle of a reply does not split it.
                match c.items.iter_mut().rev().find(|i| !matches!(i, Item::Note(_))) {
                    Some(Item::Reply { text: t, .. }) if !c.over => t.push_str(&text),
                    _ => {
                        c.over = false;
                        c.items.push(Item::Reply { began: number, text });
                    }
                }
            }
            Event::Tool { call, tool, details } => {
                c.working();
                c.items.push(Item::Tool {
                    call,
                    tool,
                    details,
                    allowed: None,
                    done: None,
                    change: None,
                    open: false,
                });
            }
            Event::ToolDone { call, ok, result } => {
                if let Some(Item::Tool { done, .. }) = c.tool(&call) {
                    *done = Some((ok, result));
                }
            }
            Event::Changed { call, change } => {
                if let Some(new) = Change::read(&change) {
                    match c.tool(&call) {
                        // A press shows the change from now on, so it could not be closed.
                        Some(Item::Tool { change, open, .. }) => (*change, *open) = (Some(new), false),
                        _ => c.items.push(changed(new)),
                    }
                }
            }
            Event::Card(card) => {
                if c.cards.is_empty() {
                    c.since = now;
                }
                c.cards.push(card);
                c.status = Status::Waiting;
                self.alert(id, Alert::NeedsYou);
            }
            Event::CardGone { card } => {
                c.close(card, now);
            }
            Event::Answered { card, allowed: yes } => {
                let Some(card) = c.close(card, now) else { return };
                match c.tool(&card.call) {
                    Some(Item::Tool { allowed, .. }) => *allowed = Some(yes),
                    _ if card.plan => {
                        c.note(if yes { "You approved the plan." } else { "You went on planning." })
                    }
                    _ => c.note(format!("You {} {}.", if yes { "allowed" } else { "denied" }, card.tool)),
                }
            }
            Event::TurnEnded { ok, reason } => {
                (c.over, c.failed) = (true, !ok);
                c.status = if c.cards.is_empty() { Status::Idle } else { Status::Waiting };
                if !ok {
                    c.note(format!("Stopped: {reason}"));
                }
                let (quiet, team) = (c.cards.is_empty(), c.team);
                // Its main chat hears that it is done, and the person hears when that one is.
                let hears = |c: &Chat| c.thread.is_some() && c.saved.map(Team::StartedBy) == Some(team);
                if quiet && !(ok && self.chats.iter().any(hears)) {
                    self.alert(id, if ok { Alert::Done } else { Alert::Stopped });
                }
            }
            Event::ContextLost {} => {
                c.over = true;
                c.context = None;
                c.note("Claude no longer has the full conversation above. It was cleared or summarised.");
            }
            Event::Unknown { what } => {
                c.note(format!("claude sent something this app does not know, so it was refused: {what}"));
            }
            Event::Complaint { text } => c.note(format!("claude: {text}")),
            Event::Held {} => {
                c.note(
                    "The chats of this project have sent each other as many messages as they may since you last \
                     said something, so the next ones wait. Say something here to let them go on.",
                );
                self.alert(id, Alert::NeedsYou);
            }
            Event::Notice { text } => c.note(text),
            Event::Notes { .. } => c.told = true,
            Event::Painted { picture } => {
                c.finished = Some(now);
                self.pictures.latest(Some(picture));
            }
            Event::Ended { code } => {
                let early = c.cut_short();
                c.stopped();
                let again = std::mem::take(&mut c.restarting);
                match code {
                    _ if again => c.note(RESTARTED),
                    Some(0) => c.note("Claude has ended. Say something to continue."),
                    Some(code) => {
                        c.note(format!("Claude ended with code {code}. Say something to continue."))
                    }
                    None => c.note("Claude was ended. Say something to continue."),
                }
                if c.doomed {
                    self.delete_now(id);
                } else if again {
                    self.go_on(id);
                }
                if early {
                    self.alert(id, Alert::Stopped);
                }
            }
        }
        if ended {
            self.load();
        }
    }

    /// The person or another chat said something to Claude in this chat.
    fn heard(&mut self, id: u64, item: Item) {
        let Some(c) = self.get(id) else { return };
        c.working();
        c.items.push(item);
        if std::mem::take(&mut c.told) {
            c.note("With this message, Claude was told what is new in the shared notes.");
        }
        self.first(id);
    }

    /// Adds a chat that another window began. More may have been said in it than this window will hear.
    fn beginning_unknown(&mut self, thread: u64, now: Instant) -> u64 {
        let id = self.add(String::new(), Some(thread), now);
        if let Some(c) = self.get(id) {
            c.loaded = Loaded::No;
        }
        id
    }

    /// Chats that Claude started are called what it called them, until the history says more.
    fn name_started(&mut self) {
        let began = self.chats.iter().flat_map(|c| &c.items).filter_map(|i| match i {
            Item::Began { chat, title } => Some((*chat, title.clone())),
            _ => None,
        });
        for (chat, title) in began.collect::<Vec<_>>() {
            let new = |c: &&mut Chat| c.saved == Some(chat) && c.name.is_empty();
            if let Some(c) = self.chats.iter_mut().find(new) {
                (c.name, c.version) = (title, c.version + 1);
            }
        }
    }

    /// One saved chat is shown once. It can be there twice when its start was missed.
    fn only(&mut self, id: u64, now: Instant) {
        let Some(saved) = self.chats.iter().find(|c| c.id == id).and_then(|c| c.saved) else { return };
        let other = |c: &Chat| c.id != id && c.saved == Some(saved) && c.thread.is_none() && !c.starting;
        while let Some(at) = self.chats.iter().position(other) {
            let old = self.chats.remove(at);
            self.became(old.id, id, now);
            if let Some(c) = self.get(id) {
                (c.loaded, c.holes) = (Loaded::No, true);
                c.name = old.name;
                if c.team == Team::Alone {
                    c.team = old.team;
                }
                c.files.splice(..0, old.files);
                if !old.draft.is_empty() {
                    c.given_back += 1;
                    c.draft =
                        if c.draft.is_empty() { old.draft } else { format!("{}\n{}", old.draft, c.draft) };
                }
            }
        }
    }

    /// The background process always knows better than what the events added up to.
    fn state(&mut self, s: State, now: Instant) {
        if s.number < self.last {
            // Numbers never go down, so this is another process that was given the same process number.
            self.another();
        } else if s.number > self.last && self.last > 0 {
            self.gap();
        }
        self.last = s.number;
        self.halted = if s.stopped { self.halted.or(Some(now)) } else { None };
        self.stopped = s.stopped;
        self.trusted = s.trusted;
        self.trouble = s.trouble;
        self.notes_waiting = s.notes_waiting;
        self.limits = s.limits;
        self.pictures.latest(s.picture);
        self.on_notes(Notes::news);
        let (mut ended, mut again, mut early) = (Vec::new(), Vec::new(), Vec::new());
        for c in &mut self.chats {
            if c.thread.is_some_and(|t| !s.threads.iter().any(|x| x.thread == t)) {
                c.version += 1;
                early.extend(c.cut_short().then_some(c.id));
                c.stopped();
                if c.doomed {
                    ended.push(c.id);
                }
                if std::mem::take(&mut c.restarting) {
                    again.push(c.id);
                    c.note(RESTARTED);
                } else {
                    c.note("Claude is no longer running here. Say something to continue.");
                }
            }
        }
        for t in s.threads {
            let here = self.chats.iter().position(|c| c.thread == Some(t.thread)).or_else(|| {
                let same = |c: &Chat| c.thread.is_none() && c.saved.is_some() && c.saved == t.chat;
                let at = self.chats.iter().position(same)?;
                self.chats[at].join(t.thread);
                Some(at)
            });
            let id = match here {
                Some(at) => self.chats[at].id,
                None => {
                    let id = self.beginning_unknown(t.thread, now);
                    if let Some(c) = self.get(id) {
                        c.note(RUNNING);
                    }
                    id
                }
            };
            let Some(c) = self.get(id) else { continue };
            (c.folder, c.status, c.team) = (t.folder, t.status, t.team);
            c.failed &= c.status == Status::Idle;
            (c.doing, c.context) = (t.effort, t.context.or(c.context));
            c.unconfirmed &= c.doing != c.effort;
            c.is_in(t.mode);
            c.saved = t.chat.or(c.saved);
            self.only(id, now);
            let Some(c) = self.get(id) else { continue };
            if c.cards.first() != t.cards.first() {
                c.since = now;
            }
            c.cards = t.cards;
            c.over = t.reply.is_none();
            if let Some(r) = t.reply {
                // Notes can stand between its pieces, and its beginning can have been missed. The whole of
                // it goes where it began, and pieces that came later are part of it.
                c.items.retain(|i| !matches!(i, Item::Reply { began, .. } if *began > r.began));
                let same = |i: &&mut Item| matches!(i, Item::Reply { began, .. } if *began == r.began);
                match c.items.iter_mut().find(same) {
                    Some(Item::Reply { text, .. }) => *text = r.text,
                    _ => c.items.push(Item::Reply { began: r.began, text: r.text }),
                }
            }
        }
        self.name_started();
        if self.selected.is_none() {
            self.selected = self.chats.last().map(|c| c.id);
        }
        self.current = true;
        early.into_iter().for_each(|id| self.alert(id, Alert::Stopped));
        ended.into_iter().for_each(|id| self.delete_now(id));
        again.into_iter().for_each(|id| self.go_on(id));
        self.load();
    }
}

impl Chat {
    /// The history does not have it any more, and no main chat hears from it when it goes on as a new one.
    fn not_saved(&mut self) {
        // What is here is all there is, so nothing that is saved later may replace it.
        (self.saved, self.loaded, self.holes) = (None, Loaded::Yes, false);
        if self.team != Team::Main {
            self.team = Team::Alone;
        }
    }

    fn working(&mut self) {
        self.failed = false;
        if self.cards.is_empty() {
            self.status = Status::Working;
        }
    }

    fn tool(&mut self, call: &str) -> Option<&mut Item> {
        let same = |i: &&mut Item| matches!(i, Item::Tool { call: c, .. } if c == call && !call.is_empty());
        self.items.iter_mut().rev().find(same)
    }

    /// Takes a card away. The next one has only just come up.
    fn close(&mut self, card: u64, now: Instant) -> Option<Card> {
        let at = self.cards.iter().position(|c| c.card == card)?;
        if at == 0 {
            self.since = now;
        }
        let card = self.cards.remove(at);
        if self.cards.is_empty() {
            self.status = Status::Working;
        }
        Some(card)
    }
}

/// A change that needed no answer, or whose tool is not here.
fn changed(new: Change) -> Item {
    let details = format!("{{\n  \"file_path\": {}\n}}", serde_json::json!(new.file));
    let (call, tool) = (String::new(), "Edit".to_owned());
    Item::Tool {
        call,
        tool,
        details,
        allowed: None,
        done: Some((true, String::new())),
        change: Some(new),
        open: false,
    }
}

/// The request about this file that the person allowed last, if what it changed is not known yet.
fn asked_for<'a>(items: &'a mut [Item], file: &str) -> Option<&'a mut Option<Change>> {
    let file = serde_json::json!(file).to_string();
    items
        .iter_mut()
        .rev()
        .find_map(|i| match i {
            Item::Tool { tool, details, allowed: Some(true), change, .. }
                if ["Edit", "Write", "NotebookEdit"].contains(&tool.as_str()) && details.contains(&file) =>
            {
                Some(change)
            }
            _ => None,
        })
        .filter(|c| c.is_none())
}

/// Is it a note about what this window does not know, which ends once it knows?
fn is_ours(i: &Item) -> bool {
    matches!(i, Item::Note(n) if [EARLIER, RUNNING, MISSED, UNSURE].contains(&n.as_str()))
}

/// The letters and digits of a text. Saved text has hidden characters replaced with their numbers, such
/// as `<U+FE0F>`, so it is not the same as what was heard.
fn letters(s: &str) -> String {
    let mut parts = s.split("<U+");
    let first = parts.next().unwrap_or_default().to_owned();
    let shown = parts.fold(first, |all, p| all + p.split_once('>').map_or(p, |(_, rest)| rest));
    shown.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The number in the first line of a saved entry, and the rest.
fn numbered(s: &str) -> Option<(u64, &str)> {
    let (number, rest) = s.split_once('\n')?;
    Some((number.parse().ok()?, rest))
}

/// Where the first thing that anyone said to Claude in `live` is in `saved`, and where in `live`. That is the
/// person, or another chat. None unless both go on with the same words from there.
fn overlap(saved: &[proven_link::Entry], live: &[Item]) -> Option<(usize, usize)> {
    use proven_link::Kind;
    let heard = |i: &Item| match i {
        Item::Said(s) => Some((None, letters(s))),
        Item::Passed { from, text, .. } => Some((Some(*from), letters(text))),
        _ => None,
    };
    let kept = |e: &proven_link::Entry| match e.kind {
        Kind::Said => Some((None, letters(&e.text))),
        Kind::Passed => numbered(&e.text).map(|(from, text)| (Some(from), letters(text))),
        _ => None,
    };
    let words: Vec<_> = live.iter().filter_map(heard).collect();
    let all: Vec<_> = saved.iter().enumerate().filter_map(|(at, e)| Some((at, kept(e)?))).collect();
    let same = all.get(all.len().checked_sub(words.len())?..)?;
    let equal = same.iter().zip(&words).all(|((_, e), w)| e == w);
    let at = same.first().filter(|_| equal)?.0;
    Some((at, live.iter().position(|i| heard(i).is_some())?))
}

/// One line that says what a tool is doing: the first text in its request.
pub fn summary(details: &str) -> String {
    let first = details.lines().find_map(|l| {
        let (_, v) = l.trim().trim_end_matches(',').split_once("\": ")?;
        serde_json::from_str::<String>(v).ok()
    });
    let s = first.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 90 {
        s.chars().take(90).chain(['…']).collect()
    } else {
        s
    }
}
