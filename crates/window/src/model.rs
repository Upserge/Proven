//! Everything the window shows, and what each press asks for. It never decides what Claude may do: it
//! reports presses to the background process and shows what that says.
use proven_link::{Card, Event, Look, Message, Reply, Request, State, Status};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A card that has only just come up cannot be allowed yet. Otherwise a press meant for the card
/// before it, or for something else, would allow this one.
pub const SETTLE: Duration = Duration::from_millis(600);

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
        open: bool,
    },
    Note(String),
}

#[derive(Debug)]
pub struct Chat {
    /// The window's own number, which stays the same when the chat is continued.
    pub id: u64,
    /// While it runs.
    pub thread: Option<u64>,
    pub folder: String,
    pub session: Option<String>,
    pub items: Vec<Item>,
    pub status: Status,
    /// Open cards, oldest first, and when the first of them came up.
    pub cards: Vec<Card>,
    pub since: Instant,
    /// What the person still has to agree to.
    pub look: Option<Look>,
    /// Typed but not sent.
    pub draft: String,
    /// To be said as soon as the thread runs.
    first: Option<String>,
    /// A start is on its way, so that a second press does nothing.
    pub starting: bool,
    /// Goes up when anything in it changes.
    pub version: u64,
}

impl Chat {
    pub fn title(&self) -> String {
        let said = self.items.iter().find_map(|i| match i {
            Item::Said(s) => s.lines().map(str::trim).find(|l| !l.is_empty()),
            _ => None,
        });
        let first = || self.first.as_deref().and_then(|f| f.lines().next());
        match said.or_else(first) {
            Some(s) if s.chars().count() > 60 => s.chars().take(60).chain(['…']).collect(),
            Some(s) => s.to_owned(),
            None if self.folder.is_empty() => "New chat".into(),
            None => short_folder(&self.folder).into(),
        }
    }

    fn note(&mut self, text: impl Into<String>) {
        self.items.push(Item::Note(text.into()));
    }

    fn stopped(&mut self) {
        self.thread = None;
        self.cards.clear();
        self.starting = false;
        self.status = Status::Idle;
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
    Other,
}

#[derive(Debug, Default)]
pub struct Model {
    pub chats: Vec<Chat>,
    pub selected: Option<u64>,
    pub trusted: Vec<String>,
    /// "Stop everything" is in force.
    pub stopped: bool,
    /// A problem that the person should see until they close it.
    pub problem: Option<String>,
    /// A problem that the background process reports.
    pub trouble: Option<String>,
    pub connected: bool,
    /// Requests to send now.
    pub out: Vec<(Request, Why)>,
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
            self.last = 0;
        }
    }

    pub fn disconnect(&mut self) {
        self.connected = false;
        self.out.clear();
        for why in std::mem::take(&mut self.waiting).into_values() {
            self.failed(why, "The background process stopped before it answered.".into());
        }
    }

    /// `why` was sent with this number.
    pub fn sent(&mut self, id: u64, why: Why) {
        self.waiting.insert(id, why);
    }

    pub fn chat(&self) -> Option<&Chat> {
        self.chats.iter().find(|c| Some(c.id) == self.selected)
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
            folder,
            session: None,
            items: vec![],
            status: Status::Starting,
            cards: vec![],
            since: now,
            look: None,
            draft: String::new(),
            first: None,
            starting: false,
            version: 0,
        });
        self.next
    }

    // What the person does.

    /// Opens an empty chat, or the one that is already there.
    pub fn new_chat(&mut self, now: Instant) {
        let empty = self.chats.iter().find(|c| c.items.is_empty() && c.thread.is_none() && !c.starting);
        self.selected = Some(match empty.map(|c| c.id) {
            Some(id) => id,
            None => {
                let folder = self.chat().map(|c| c.folder.clone()).unwrap_or_default();
                self.add(folder, None, now)
            }
        });
    }

    pub fn select(&mut self, id: u64, now: Instant) {
        self.selected = Some(id);
        // A card seen for the first time has only just come up, however long it waited.
        if let Some(c) = self.get(id) {
            c.since = now;
        }
    }

    pub fn draft(&mut self, text: &str) {
        if let Some(c) = self.chats.iter_mut().find(|c| Some(c.id) == self.selected) {
            text.clone_into(&mut c.draft);
        }
    }

    pub fn folder(&mut self, folder: &str) {
        if let Some(c) =
            self.selected.and_then(|id| self.get(id)).filter(|c| c.thread.is_none() && !c.starting)
        {
            folder.trim().clone_into(&mut c.folder);
            c.look = None;
        }
    }

    /// Says something in the selected chat, and starts the chat first if it is not running. Returns
    /// false when it was not taken, so that the words stay where they are.
    pub fn say(&mut self, text: &str) -> bool {
        let text = text.trim();
        if !self.connected || text.is_empty() {
            return false;
        }
        let Some(c) = self.selected.and_then(|id| self.get(id)) else { return false };
        let id = c.id;
        if let Some(thread) = c.thread {
            c.draft.clear();
            let request = Request::Say { thread, text: text.to_owned() };
            self.out.push((request, Why::Say(id, text.to_owned())));
            return true;
        }
        if c.starting {
            return false;
        }
        if c.folder.is_empty() {
            self.problem = Some("Choose a folder first.".into());
            return false;
        }
        c.first = Some(text.to_owned());
        c.draft.clear();
        c.starting = true;
        c.look = None;
        let folder = c.folder.clone();
        self.out.push((Request::Look { folder, program: None }, Why::Look(id)));
        true
    }

    /// The person agrees to exactly what `look` showed them.
    pub fn trust(&mut self) {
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
            c.look = None;
            if let Some(first) = c.first.take() {
                c.draft = if c.draft.is_empty() { first } else { format!("{first}\n{}", c.draft) };
            }
        }
    }

    /// The card that is shown, if it may be answered with "Allow" now.
    pub fn may_allow(&self, now: Instant) -> bool {
        self.connected
            && self.chat().is_some_and(|c| !c.cards.is_empty() && now.duration_since(c.since) >= SETTLE)
            && !self
                .waiting
                .values()
                .chain(self.out.iter().map(|(_, w)| w))
                .any(|w| Some(w) == self.selected.map(Why::Answer).as_ref())
    }

    /// The person answered the card with this number, which must be the one that is shown.
    pub fn answer(&mut self, card: u64, allow: bool, now: Instant) {
        if allow && !self.may_allow(now) {
            return;
        }
        let Some(c) = self.chat().filter(|c| c.cards.first().is_some_and(|f| f.card == card)) else { return };
        let (Some(thread), id) = (c.thread, c.id) else { return };
        let request = if allow {
            Request::Allow { thread, card }
        } else {
            Request::Deny { thread, card, why: String::new() }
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

    pub fn resume(&mut self) {
        self.out.push((Request::Resume {}, Why::Other));
    }

    /// Shows or hides what a tool was given and what came back.
    pub fn open_tool(&mut self, item: usize) {
        if let Some(c) = self.selected.and_then(|id| self.get(id)) {
            if let Some(Item::Tool { open, .. }) = c.items.get_mut(item) {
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
                    Err(e) => self.failed(why, e),
                }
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

    fn gap(&mut self) {
        for c in self.chats.iter_mut().filter(|c| c.thread.is_some()) {
            c.version += 1;
            c.note("Some of what happened here is not shown, because this window fell behind.");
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
                    c.look = Some(l);
                }
            }
            (Why::Trust(id), _) => self.start(id),
            (Why::Start(id), Reply::Started { thread }) => self.started(id, thread, now),
            _ => {}
        }
    }

    fn start(&mut self, id: u64) {
        let Some(c) = self.get(id) else { return };
        let (folder, resume) = (c.folder.clone(), c.session.clone());
        self.out.push((Request::Start { folder, resume, model: None }, Why::Start(id)));
    }

    fn started(&mut self, id: u64, thread: u64, now: Instant) {
        // Its first events can arrive before the answer that says whose it is.
        let early = self.chats.iter().position(|c| c.thread == Some(thread) && c.id != id);
        let early = early.map(|i| self.chats.remove(i));
        let Some(c) = self.get(id) else { return };
        c.thread = Some(thread);
        c.starting = false;
        c.status = Status::Starting;
        if let Some(e) = early {
            c.items.extend(e.items);
            (c.cards, c.since, c.status) = (e.cards, now, e.status);
            c.session = e.session.or(c.session.take());
            c.thread = e.thread;
        }
        if let Some(text) = c.first.take() {
            self.out.push((Request::Say { thread, text: text.clone() }, Why::Say(id, text)));
        }
    }

    fn failed(&mut self, why: Why, problem: String) {
        match why {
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
            Why::Answer(_) | Why::Other => {}
        }
        self.problem = Some(problem);
    }

    fn event(&mut self, number: u64, thread: u64, e: Event, now: Instant) {
        let id = match self.chats.iter().find(|c| c.thread == Some(thread)) {
            Some(c) => c.id,
            None => self.add(String::new(), Some(thread), now),
        };
        let Some(c) = self.get(id) else { return };
        match e {
            Event::Started { folder, .. } => c.folder = folder,
            Event::Ready {} => {
                if c.status == Status::Starting {
                    c.status = Status::Idle;
                }
            }
            Event::Loaded { session, .. } => c.session = Some(session),
            Event::Said { text } => {
                c.status = Status::Working;
                c.items.push(Item::Said(text));
            }
            Event::Text { text } => {
                c.working();
                match c.items.last_mut() {
                    Some(Item::Reply { text: t, .. }) => t.push_str(&text),
                    _ => c.items.push(Item::Reply { began: number, text }),
                }
            }
            Event::Tool { call, tool, details } => {
                c.working();
                c.items.push(Item::Tool { call, tool, details, allowed: None, done: None, open: false });
            }
            Event::ToolDone { call, ok, result } => {
                if let Some(Item::Tool { done, .. }) = c.tool(&call) {
                    *done = Some((ok, result));
                }
            }
            Event::Card(card) => {
                if c.cards.is_empty() {
                    c.since = now;
                }
                c.cards.push(card);
                c.status = Status::Waiting;
            }
            Event::CardGone { card } => {
                c.close(card, now);
            }
            Event::Answered { card, allowed: yes } => {
                let Some(card) = c.close(card, now) else { return };
                match c.tool(&card.call) {
                    Some(Item::Tool { allowed, .. }) => *allowed = Some(yes),
                    _ => c.note(format!("You {} {}.", if yes { "allowed" } else { "denied" }, card.tool)),
                }
            }
            Event::TurnEnded { ok, reason } => {
                c.status = if c.cards.is_empty() { Status::Idle } else { Status::Waiting };
                if !ok {
                    c.note(format!("Stopped: {reason}"));
                }
            }
            Event::ContextLost {} => {
                c.note("Claude no longer has the full conversation above. It was cleared or summarised.");
            }
            Event::Unknown { what } => {
                c.note(format!("claude sent something this app does not know, so it was refused: {what}"));
            }
            Event::Complaint { text } => c.note(format!("claude: {text}")),
            Event::Notice { text } => c.note(text),
            Event::Ended { code } => {
                c.stopped();
                match code {
                    Some(0) => c.note("Claude has ended. Say something to continue."),
                    Some(code) => {
                        c.note(format!("Claude ended with code {code}. Say something to continue."))
                    }
                    None => c.note("Claude was ended. Say something to continue."),
                }
            }
        }
    }

    /// The background process always knows better than what the events added up to.
    fn state(&mut self, s: State, now: Instant) {
        self.last = self.last.max(s.number);
        self.stopped = s.stopped;
        self.trusted = s.trusted;
        self.trouble = s.trouble;
        for c in &mut self.chats {
            if c.thread.is_some_and(|t| !s.threads.iter().any(|x| x.thread == t)) {
                c.version += 1;
                c.stopped();
                c.note("Claude is no longer running here. Say something to continue.");
            }
        }
        for t in s.threads {
            let id = match self.chats.iter().find(|c| c.thread == Some(t.thread)) {
                Some(c) => c.id,
                None => {
                    let id = self.add(t.folder.clone(), Some(t.thread), now);
                    if let Some(c) = self.get(id) {
                        c.note("This chat was already running. What came before is not shown.");
                    }
                    id
                }
            };
            let Some(c) = self.get(id) else { continue };
            (c.folder, c.status) = (t.folder, t.status);
            c.session = t.session.or(c.session.take());
            if c.cards.first() != t.cards.first() {
                c.since = now;
            }
            c.cards = t.cards;
            if let Some(r) = t.reply {
                match c.items.last_mut() {
                    Some(Item::Reply { began, text }) if *began == r.began => *text = r.text,
                    _ => c.items.push(Item::Reply { began: r.began, text: r.text }),
                }
            }
        }
        if self.selected.is_none() {
            self.selected = self.chats.last().map(|c| c.id);
        }
    }
}

impl Chat {
    fn working(&mut self) {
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

/// One line that says what a tool is doing: the first text in its request.
pub fn summary(details: &str) -> String {
    let first = details.lines().find_map(|l| {
        let (_, v) = l.trim().trim_end_matches(',').split_once(": \"")?;
        Some(v.strip_suffix('"').unwrap_or(v).replace("\\n", " ").replace("\\\"", "\""))
    });
    let s = first.unwrap_or_default();
    if s.chars().count() > 90 {
        s.chars().take(90).chain(['…']).collect()
    } else {
        s
    }
}
