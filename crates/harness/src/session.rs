//! One running `claude` program.
use crate::change::asked;
use crate::kind::{kind, Places, Programs};
use crate::locate;
use crate::process::Family;
use crate::protocol::{self, Incoming, Limit};
use crate::text::{exact, line, reveal, short};
use proven_core::approval::{self, Action, Approval, Event, Gate};
use proven_core::facts::PassPermit;
use proven_core::modes::{self, Mode, ModePermit, Modes, SharePermit};
use proven_core::project::{MessagePermit, StartPermit};
use proven_core::tools;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// A longer line than this ends the session instead of filling memory.
const MAX_LINE: u64 = 256 * 1024 * 1024;
/// Longer error lines are shown in parts.
const MAX_COMPLAINT: u64 = 4096;
/// Characters shown of what a tool returned.
const MAX_RESULT: usize = 2000;
const HELLO: &str = "proven-hello";
const STOP: &str = "proven-stop";
/// The number of the choice follows.
const MODE: &str = "proven-mode-";
/// For questions about how things are now.
const ABOUT: &str = "proven-about";

pub struct Options {
    /// Checked by `locate::check`.
    pub program: PathBuf,
    pub folder: PathBuf,
    /// Where `claude` looks for programs. Relative entries are left out.
    pub path: std::ffi::OsString,
    /// A session ID to continue.
    pub resume: Option<String>,
    pub extra: Vec<String>,
    /// How much `claude` may do without asking.
    pub mode: First,
    /// A small file that is written when it is needed, for the same reason as the one in `Tools`. It must be
    /// in a private folder.
    pub settings: PathBuf,
    /// Tools of this app's own. `claude` may use them without asking.
    pub tools: Option<Arc<Tools>>,
}

/// The mode that a session starts in. `None` from the two functions that make it means that the core made
/// no decision, so nothing may start.
pub struct First {
    modes: Modes,
    permit: ModePermit,
}

impl First {
    /// The person chose it.
    pub fn chosen(mode: Mode) -> Option<Self> {
        Self::new(modes::Event::UserChose { mode, change: 0 })
    }

    /// Another chat starts this one, which gets the same as that chat, or what the person chose last for
    /// this one if that is less.
    pub fn shared(permit: SharePermit, last: Option<Mode>) -> Option<Self> {
        Self::new(modes::Event::StartedBy { permit, last, change: 0 })
    }

    fn new(event: modes::Event) -> Option<Self> {
        let (modes, action) = modes::step(modes::new(), event);
        // It never runs in another one, so everything it says counts.
        let (modes, _) = modes::step(modes, modes::Event::Answered { change: 0 });
        match action {
            modes::Action::Use(permit) => Some(Self { modes, permit }),
            _ => None,
        }
    }

    pub fn mode(&self) -> Mode {
        self.permit.mode()
    }
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema
    pub input: Value,
}

/// Tools that `claude` calls through its own connection to this app, so that no other program is needed.
pub struct Tools {
    server: &'static str,
    list: Vec<Tool>,
    /// A file, because quotes in an argument may not survive the script that starts an npm `claude`.
    config: PathBuf,
}

impl Tools {
    /// `config` is a small file that is written when it is needed. It must be in a private folder. Neither
    /// the server's name nor a tool's may have a comma or a space.
    pub fn new(server: &'static str, list: Vec<Tool>, config: PathBuf) -> Self {
        Self { server, list, config }
    }

    /// `Session::start` does this too. Only written when it is not there or not right, because another
    /// `claude` may be reading it.
    pub fn write(&self) -> io::Result<()> {
        write(&self.config, &protocol::server_config(self.server))
    }

    /// Is this, as `claude` names it, one of these tools?
    pub fn has(&self, tool: &str) -> bool {
        let name = tool.strip_prefix("mcp__").and_then(|t| t.strip_prefix(self.server)?.strip_prefix("__"));
        name.is_some_and(|n| self.list.iter().any(|t| t.name == n))
    }

    fn args(&self) -> [std::ffi::OsString; 2] {
        // One argument each, because both options take everything up to the next one.
        let mut config = std::ffi::OsString::from("--mcp-config=");
        config.push(&self.config);
        let names: Vec<_> = self.list.iter().map(|t| format!("mcp__{}__{}", self.server, t.name)).collect();
        [config, format!("--allowedTools={}", names.join(",")).into()]
    }

    fn describe(&self) -> Value {
        let one = |t: &Tool| {
            // Without the last part, newer versions hide the tool until `claude` searches for it.
            json!({"name":t.name,"description":t.description,"inputSchema":t.input,
                "_meta":{"anthropic/alwaysLoad":true}})
        };
        json!({"tools": self.list.iter().map(one).collect::<Vec<_>>()})
    }
}

/// Writes a file that is not there or not right.
fn write(at: &Path, what: &Value) -> io::Result<()> {
    let want = what.to_string();
    match std::fs::read(at) {
        Ok(have) if have == want.as_bytes() => Ok(()),
        _ => std::fs::write(at, want),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    /// The connection works and messages can be sent.
    Ready,
    HandshakeFailed,
    Loaded {
        session: String,
        version: String,
        mode: String,
    },
    Text(String),
    /// Ask the person. `details` is the full request, with hidden characters made visible.
    Card {
        card: u64,
        tool: String,
        details: String,
        /// The matching `Tool`. Empty if claude did not say.
        call: String,
        /// `claude` has finished a plan and asks to begin. `Session::allow_plan` answers it.
        plan: bool,
    },
    /// This card can no longer be answered.
    CardGone {
        card: u64,
    },
    /// claude is using a tool, whether or not it asks first. Only for showing and recording.
    Tool {
        call: String,
        tool: String,
        details: String,
        /// Exactly as `claude` sent it. Not safe to show.
        input: Value,
    },
    /// `claude` calls one of our own tools and waits for `Session::reply`.
    Asked {
        ask: u64,
        /// The name in `Options::tools`.
        tool: &'static str,
        input: Value,
    },
    ToolDone {
        call: String,
        ok: bool,
        /// The start of what came back, safe to show.
        result: String,
    },
    /// `claude` is in this mode now. It can go into plan mode by itself, and come back.
    Mode(Mode),
    /// `claude` was in a mode that the person did not choose, so it was ended.
    WrongMode(String),
    /// `claude` used a tool that neither this app nor the person let through, so it was ended.
    Unasked(String),
    /// A tool changed a file. Says what, as in `change`. Safe to show.
    Changed {
        call: String,
        change: String,
    },
    /// How full the conversation is: what is used, and all there is.
    Context {
        used: u64,
        most: u64,
    },
    /// How much `claude` thinks before it answers. Not safe to show.
    Effort(String),
    /// How much of the person's plan is used.
    Limits(Vec<Limit>),
    /// claude replaced the conversation so far with a summary.
    Compacted,
    TurnEnded {
        session: String,
        ok: bool,
        reason: String,
    },
    /// A message this app does not understand. Nothing was allowed because of it.
    Unknown(String),
    /// A line of claude's error output, with hidden characters made visible.
    Complaint(String),
    Ended {
        code: Option<i32>,
    },
}

/// The program has ended or is closing.
#[derive(Debug)]
pub struct Late;

struct Card {
    id: u64,
    request: String,
    input: Map<String, Value>,
    call: String,
    plan: bool,
}

/// A call of one of our own tools that waits for its answer.
struct Asked {
    ask: u64,
    request: String,
    id: Value,
}

struct State {
    /// `None` only while a decision is being made. If that were ever interrupted, every later
    /// decision comes out as "nothing allowed".
    gate: Option<Gate>,
    /// The same.
    modes: Option<Modes>,
    /// The same.
    tools: Option<tools::Tools>,
    /// Our own number for each use of a tool, and the name of the tool.
    uses: HashMap<String, (u64, String)>,
    /// How often the person chose a mode.
    changes: u64,
    /// Our own number for each request ID that claude uses.
    ids: HashMap<String, u64>,
    next_card: u64,
    cards: HashMap<u64, Card>,
    next_ask: u64,
    asked: Vec<Asked>,
    /// For each tool in use that edits files: what it will have changed.
    edits: HashMap<String, String>,
    /// `claude` can say how full the conversation is.
    knows: bool,
    /// The newest answer of the model service, and how long it is.
    read: Option<(protocol::Read, u64)>,
    /// What the person said and `claude` has not read yet, as far as known. The oldest is first.
    said: VecDeque<String>,
    /// `claude` or one of its helpers is at work.
    busy: bool,
    /// It says when it is idle. Otherwise only the end of an answer is known.
    tells: bool,
    /// The oldest of those when this answer began, until `claude` repeats it.
    began: Option<String>,
    /// The person has left, and nobody can be asked any more.
    closing: bool,
    /// Lines for `claude`. `None` once closed.
    out: Option<Sender<String>>,
}

const LEFT: &str = "The person has closed this chat.";

struct Shared {
    tools: Option<Arc<Tools>>,
    folder: PathBuf,
    programs: Programs,
    state: Mutex<State>,
    family: Mutex<Family>,
    updates: Sender<Update>,
}

pub struct Session {
    shared: Arc<Shared>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A tool's input, safe to show.
fn pretty(input: &Value) -> String {
    exact(&serde_json::to_string_pretty(input).unwrap_or_else(|_| input.to_string()))
}

/// A plan, safe to show, and whatever else came with it.
fn plan_details(input: &Map<String, Value>) -> String {
    let mut rest = input.clone();
    let plan = match rest.remove("plan") {
        Some(Value::String(plan)) => reveal(&plan),
        Some(other) => pretty(&other),
        None => String::new(),
    };
    // Where `claude` keeps the plan, and what `grant` leaves out.
    rest.retain(|k, _| k != "planFilePath" && k != "allowedPrompts");
    let rest = if rest.is_empty() { String::new() } else { pretty(&Value::Object(rest)) };
    [plan, rest].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n")
}

impl State {
    fn decide(&mut self, e: Event) -> Action {
        let Some(gate) = self.gate.take() else { return Action::Nothing };
        let (gate, action) = approval::step(gate, e);
        self.gate = Some(gate);
        action
    }

    fn decide_mode(&mut self, e: modes::Event) -> modes::Action {
        let Some(modes) = self.modes.take() else { return modes::Action::End };
        let (modes, action) = modes::step(modes, e);
        self.modes = Some(modes);
        action
    }

    fn decide_tool(&mut self, e: tools::Event) -> tools::Action {
        let Some(tools) = self.tools.take() else { return tools::Action::End };
        let (tools, action) = tools::step(tools, e);
        self.tools = Some(tools);
        action
    }

    fn use_number(&mut self, call: &str, tool: &str) -> u64 {
        let next = self.uses.len() as u64 + 1;
        self.uses.entry(call.to_owned()).or_insert_with(|| (next, tool.to_owned())).0
    }

    /// The person chose this mode.
    fn choose(&mut self, mode: Mode) -> bool {
        self.changes += 1;
        let change = self.changes;
        match self.decide_mode(modes::Event::UserChose { mode, change }) {
            modes::Action::Use(permit) => self.send(&protocol::set_mode(permit, &format!("{MODE}{change}"))),
            _ => false,
        }
    }

    /// A chat that may do this much writes to this one, which may then do no more than that.
    fn follow(&mut self, permit: SharePermit) -> Result<Option<Mode>, Late> {
        let modes::Action::Share(own) = self.decide_mode(modes::Event::StartsChat) else { return Err(Late) };
        let now = own.mode();
        // It can be in a stricter mode than the chosen one by its own doing, such as to write a plan. So
        // nothing is sent unless less is allowed from now on.
        if First::shared(own, Some(permit.mode())).is_some_and(|f| f.mode() == now) {
            return Ok(None);
        }
        self.changes += 1;
        let change = self.changes;
        match self.decide_mode(modes::Event::StartedBy { permit, last: Some(now), change }) {
            modes::Action::Use(permit) => {
                let mode = permit.mode();
                let sent = self.send(&protocol::set_mode(permit, &format!("{MODE}{change}")));
                sent.then_some(Some(mode)).ok_or(Late)
            }
            _ => Err(Late),
        }
    }

    /// Returns false if the program has ended or is closing. The reader reports that too.
    fn send(&self, v: &Value) -> bool {
        self.out.as_ref().is_some_and(|out| out.send(v.to_string()).is_ok())
    }

    fn number(&mut self, request: &str) -> u64 {
        let next = self.ids.len() as u64 + 1;
        *self.ids.entry(request.to_owned()).or_insert(next)
    }

    fn drop_cards(&mut self, id: Option<u64>) -> Vec<u64> {
        let mut gone: Vec<u64> =
            self.cards.iter().filter(|(_, c)| id.is_none_or(|i| c.id == i)).map(|(k, _)| *k).collect();
        gone.sort_unstable();
        for k in &gone {
            self.cards.remove(k);
        }
        gone
    }

    /// `claude` does not repeat what a hook held back, and an older one does not repeat a command such as "/clear".
    fn passed_over(&mut self) {
        let began = self.began.take();
        if began.is_some() && self.said.front() == began.as_ref() {
            self.said.pop_front();
        }
    }

    /// Lets `claude` end, if the person has left and there is nothing more to answer.
    fn finish(&mut self) {
        if self.closing && !self.busy && self.said.is_empty() {
            self.out = None;
        }
    }

    fn deny(&mut self, card: u64, why: &str) -> bool {
        let Some(c) = self.cards.remove(&card) else { return false };
        self.decide(Event::UserDeny { id: c.id });
        self.send(&protocol::deny(&c.request, why));
        true
    }

    fn grant(&mut self, permit: Approval) -> bool {
        match self.cards.remove(&permit.card()) {
            Some(mut c) if c.id == permit.id() => {
                if c.plan {
                    // A plan can also ask for commands to be allowed from now on. That is never given.
                    c.input.remove("allowedPrompts");
                }
                let id = self.use_number(&c.call, "");
                self.decide_tool(tools::Event::UserAllowed { id });
                self.send(&protocol::allow(permit, &c.request, c.input));
                true
            }
            _ => false,
        }
    }
}

impl Shared {
    fn tell(&self, u: Update) {
        // Nobody listening is not an error: the session may be closing.
        let _ = self.updates.send(u);
    }

    fn handle(&self, message: &str) {
        match protocol::parse(message) {
            Incoming::ToolRequest { request, tool, input, call } => {
                let plan = tool == protocol::PLAN;
                let details = if plan { plan_details(&input) } else { pretty(&Value::Object(input.clone())) };
                let mut s = lock(&self.state);
                let id = s.number(&request);
                let gone = s.drop_cards(Some(id));
                s.next_card += 1;
                let card = s.next_card;
                s.cards.insert(card, Card { id, request, input, call: call.clone(), plan });
                s.decide(Event::Request { id, card });
                if s.closing {
                    s.deny(card, LEFT);
                    return;
                }
                drop(s);
                gone.into_iter().for_each(|card| self.tell(Update::CardGone { card }));
                self.tell(Update::Card { card, tool: line(&tool), details, call: line(&call), plan });
            }
            Incoming::ToolUse { request, tool, input, call, now, transcript } => {
                let ours = self.tools.as_ref().is_some_and(|t| t.has(&tool));
                let at = Places::new(&self.folder, &now, &transcript, &self.programs);
                let kind = kind(&tool, &input, ours, at.as_ref());
                let mut s = lock(&self.state);
                let id = s.use_number(&call, &tool);
                let modes::Action::Share(permit) = s.decide_mode(modes::Event::StartsChat) else {
                    s.send(&protocol::refuse_use(&request));
                    return;
                };
                let closing = s.closing;
                let answer = match s.decide_tool(tools::Event::Uses { id, kind, permit }) {
                    tools::Action::Go(permit) => protocol::go_on(permit, &request),
                    tools::Action::Ask if !closing => protocol::ask_first(&request),
                    _ => protocol::refuse_use(&request),
                };
                s.send(&answer);
            }
            Incoming::OddUse { request } => {
                lock(&self.state).send(&protocol::refuse_use(&request));
                self.tell(Update::Unknown("a tool that it does not describe".into()));
            }
            Incoming::RequestCancelled { request } => {
                let mut s = lock(&self.state);
                let id = s.number(&request);
                s.decide(Event::Cancel { id });
                let gone = s.drop_cards(Some(id));
                s.asked.retain(|a| a.request != request);
                drop(s);
                gone.into_iter().for_each(|card| self.tell(Update::CardGone { card }));
            }
            Incoming::ServerMessage { request, server, message } => match &self.tools {
                Some(t) if t.server == server => self.serve(t, request, message),
                _ => self.refuse(&request, "mcp_message"),
            },
            Incoming::OtherRequest { request, kind } => self.refuse(&request, &kind),
            Incoming::Response { request, ok, .. } if request == HELLO => {
                self.tell(if ok { Update::Ready } else { Update::HandshakeFailed });
                lock(&self.state).send(&protocol::applied(ABOUT));
            }
            Incoming::Response { request, ok, mode, .. } if request.starts_with(MODE) => {
                let Ok(change) = request[MODE.len()..].parse() else { return };
                lock(&self.state).decide_mode(modes::Event::Answered { change });
                match mode {
                    // It is still in the mode before, which may be a looser one.
                    _ if !ok => self.in_mode("unknown"),
                    Some(mode) => self.in_mode(&mode),
                    None => {}
                }
            }
            Incoming::Response { request, context, effort, .. } if request == ABOUT => {
                if let Some((used, most)) = context {
                    self.tell(Update::Context { used, most });
                }
                if let Some(effort) = effort {
                    self.tell(Update::Effort(effort));
                }
            }
            Incoming::Limits(limits) => self.tell(Update::Limits(limits)),
            Incoming::Init { session, version, mode } => {
                self.in_mode(&mode);
                {
                    let mut s = lock(&self.state);
                    // It says this whenever it begins to answer.
                    s.busy = true;
                    s.began = s.said.front().cloned();
                    s.knows = protocol::knows_summary(&version);
                }
                self.tell(Update::Loaded { session, version, mode });
            }
            Incoming::Mode(mode) => self.in_mode(&mode),
            Incoming::Text(t) => self.tell(Update::Text(reveal(&t))),
            Incoming::Tools(calls) => {
                for c in calls {
                    lock(&self.state).use_number(&c.call, &c.tool);
                    let details = match &c.input {
                        Value::Object(input) if c.tool == protocol::PLAN => plan_details(input),
                        input => pretty(input),
                    };
                    let (call, tool) = (line(&c.call), line(&c.tool));
                    if let Some(edit) = asked(&c.tool, &c.input) {
                        lock(&self.state).edits.insert(c.call, edit);
                    }
                    self.tell(Update::Tool { call, tool, details, input: c.input });
                }
            }
            Incoming::ToolsDone(done) => {
                for d in done {
                    let mut s = lock(&self.state);
                    let id = s.use_number(&d.call, "");
                    if matches!(s.decide_tool(tools::Event::Finished { id, ran: d.ok }), tools::Action::End) {
                        let tool = s.uses.get(&d.call).map(|(_, tool)| line(tool)).unwrap_or_default();
                        drop(s);
                        lock(&self.family).kill();
                        self.tell(Update::Unasked(tool));
                    } else {
                        drop(s);
                    }
                    let edit = lock(&self.state).edits.remove(&d.call).filter(|_| d.ok);
                    let result = reveal(&short(&d.result, MAX_RESULT));
                    let call = line(&d.call);
                    self.tell(Update::ToolDone { call: call.clone(), ok: d.ok, result });
                    if let Some(change) = d.change.or(edit) {
                        self.tell(Update::Changed { call, change });
                    }
                }
            }
            Incoming::Compacted => {
                lock(&self.state).read = None;
                self.tell(Update::Compacted);
            }
            Incoming::Counted(read) => lock(&self.state).read = Some((read, 0)),
            Incoming::Written(n) => {
                if let Some((_, written)) = &mut lock(&self.state).read {
                    *written = n;
                }
            }
            Incoming::Idle(idle) => {
                let mut s = lock(&self.state);
                (s.busy, s.tells) = (!idle, true);
                if idle {
                    s.passed_over();
                }
                s.finish();
            }
            Incoming::Heard(id) => {
                let mut s = lock(&self.state);
                if let Some(at) = s.said.iter().position(|said| *said == id) {
                    s.said.drain(..=at);
                    (s.busy, s.began) = (true, None);
                }
            }
            Incoming::TurnEnded { session, ok, reason, room } => {
                {
                    let mut s = lock(&self.state);
                    if !s.tells {
                        s.busy = false;
                        s.passed_over();
                    }
                }
                self.tell(Update::TurnEnded { session, ok, reason });
                let mut s = lock(&self.state);
                // A command can have changed the effort too.
                s.send(&protocol::applied(ABOUT));
                s.finish();
                let read = s.read.take();
                if s.knows {
                    // It can use less than the model could take, so only it knows how much fits.
                    s.send(&protocol::context(ABOUT));
                    return;
                }
                let context = read.and_then(|(read, written)| {
                    Some((read.tokens.saturating_add(written), read.room(&room)?))
                });
                drop(s);
                if let Some((used, most)) = context.filter(|(used, _)| *used > 0) {
                    self.tell(Update::Context { used, most });
                }
            }
            Incoming::Garbage => {
                lock(&self.state).decide(Event::Unknown);
                self.tell(Update::Unknown("unreadable line".into()));
            }
            Incoming::Response { .. } | Incoming::Other(_) => {}
        }
    }

    /// `claude` says which mode it is in.
    fn in_mode(&self, name: &str) {
        let mode = protocol::mode(name);
        let mut s = lock(&self.state);
        let wrong = matches!(s.decide_mode(modes::Event::Reported { mode }), modes::Action::End);
        drop(s);
        if wrong {
            lock(&self.family).kill();
            self.tell(Update::WrongMode(line(name)));
        } else if let Some(mode) = mode {
            self.tell(Update::Mode(mode));
        }
    }

    fn refuse(&self, request: &str, kind: &str) {
        let mut s = lock(&self.state);
        s.decide(Event::Unknown);
        s.send(&protocol::unsupported(request, kind));
        drop(s);
        self.tell(Update::Unknown(line(kind)));
    }

    /// A message to our own tool server.
    fn serve(&self, tools: &Tools, request: String, message: Value) {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = message.get("params").unwrap_or(&Value::Null);
        let method = message.get("method").and_then(Value::as_str).unwrap_or_default();
        let answer = match method {
            "initialize" => {
                json!({"protocolVersion":params.get("protocolVersion"),"capabilities":{"tools":{}},
                    "serverInfo":{"name":tools.server,"version":env!("CARGO_PKG_VERSION")}})
            }
            "tools/list" => tools.describe(),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
                match tools.list.iter().find(|t| t.name == name) {
                    Some(t) => {
                        let input = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                        let mut s = lock(&self.state);
                        s.next_ask += 1;
                        let ask = s.next_ask;
                        s.asked.push(Asked { ask, request, id });
                        drop(s);
                        return self.tell(Update::Asked { ask, tool: t.name, input });
                    }
                    None => protocol::tool_result("There is no such tool.", true),
                }
            }
            "ping" => json!({}),
            m if m.starts_with("notifications/") => json!({}),
            _ => {
                lock(&self.state).send(&protocol::server_error(&request, &id));
                return self.tell(Update::Unknown(line(method)));
            }
        };
        lock(&self.state).send(&protocol::server_result(&request, &id, answer));
    }

    /// Waits up to two seconds. The family is free in between, so that `end` and `owns` never wait.
    fn wait_until(&self, done: impl Fn(&mut Family) -> bool) {
        let until = Instant::now() + Duration::from_secs(2);
        while !done(&mut lock(&self.family)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn ended(&self, complaints: &Receiver<()>) {
        let mut s = lock(&self.state);
        s.decide(Event::Crash);
        s.out = None;
        let gone = s.drop_cards(None);
        drop(s);
        gone.into_iter().for_each(|card| self.tell(Update::CardGone { card }));
        // A moment to end by itself, then the order to end, then a moment for Windows to carry that out.
        self.wait_until(Family::ended);
        lock(&self.family).kill();
        self.wait_until(|f| f.empty());
        let code = lock(&self.family).finish();
        // The reason for a failed start is often the last thing written, so let it arrive first.
        let _ = complaints.recv_timeout(Duration::from_millis(500));
        self.tell(Update::Ended { code });
    }
}

impl Session {
    /// Start `claude`. The permit comes from the proven core, so this cannot be called for a folder
    /// the person has not trusted, or past the thread limit.
    pub fn start(_permit: StartPermit, o: Options, updates: Sender<Update>) -> io::Result<Self> {
        let mut cmd = Command::new(&o.program);
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
        cmd.args([
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--permission-prompt-tool",
            "stdio",
        ]);
        if let Some(id) = &o.resume {
            // One argument, so an ID that starts with a dash cannot become an option.
            cmd.arg(format!("--resume={id}"));
        }
        if let Some(tools) = &o.tools {
            tools.write()?;
            cmd.args(tools.args());
        }
        write(&o.settings, &protocol::settings())?;
        let mut settings = std::ffi::OsString::from("--settings=");
        settings.push(&o.settings);
        cmd.arg(settings);
        let First { modes, permit } = o.mode;
        // The folder's own settings can name a mode too. This wins over them.
        cmd.arg(protocol::mode_argument(permit));
        cmd.args(&o.extra).current_dir(&o.folder);
        let path = locate::safe_path(&o.path);
        cmd.env("PATH", path.ok_or_else(|| io::Error::other("no safe folder on the search path (PATH)"))?);
        cmd.env(protocol::SAYS_IDLE, "1");
        // Without this, cmd.exe looks for programs in the project folder first, so a project could
        // supply the `node` that an npm `claude.cmd` runs.
        // Everything `claude` starts gets this setting too, so it is only used where it is needed.
        if o.program
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
        {
            cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut family = Family::spawn(&mut cmd)?;
        let child = family.child();
        let (Some(mut stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(io::Error::other("claude has no input or output"));
        };

        // Writing happens on its own thread, so a busy `claude` can never block a decision.
        let (out, lines) = channel::<String>();
        std::thread::Builder::new().name("to-claude".into()).spawn(move || {
            for line in lines {
                if stdin
                    .write_all(line.as_bytes())
                    .and_then(|()| stdin.write_all(b"\n"))
                    .and_then(|()| stdin.flush())
                    .is_err()
                {
                    break;
                }
            }
        })?;

        let shared = Arc::new(Shared {
            tools: o.tools.clone(),
            folder: o.folder.clone(),
            programs: Programs::new(&o.path, &o.folder),
            state: Mutex::new(State {
                gate: Some(approval::new()),
                modes: Some(modes),
                tools: Some(tools::new()),
                uses: HashMap::new(),
                changes: 0,
                ids: HashMap::new(),
                next_card: 0,
                cards: HashMap::new(),
                next_ask: 0,
                asked: Vec::new(),
                edits: HashMap::new(),
                knows: false,
                read: None,
                said: VecDeque::new(),
                busy: false,
                tells: false,
                began: None,
                closing: false,
                out: Some(out),
            }),
            family: Mutex::new(family),
            updates,
        });
        let me = Self { shared: Arc::clone(&shared) };

        // When `claude` ends, end whatever it left behind. Something left behind can hold the output
        // open, and then the reader below would wait for it forever.
        let wait = lock(&shared.family).waiter()?;
        let watched = Arc::clone(&shared);
        std::thread::Builder::new().name("watch-claude".into()).spawn(move || {
            wait();
            lock(&watched.family).kill();
        })?;
        let (done, said_all) = channel::<()>();
        let complaining = Arc::clone(&shared);
        std::thread::Builder::new().name("claude-errors".into()).spawn(move || {
            let _done = done; // Dropped at the end, which is the signal.
            let mut r = BufReader::new(stderr);
            let mut text = Vec::new();
            while matches!(r.by_ref().take(MAX_COMPLAINT).read_until(b'\n', &mut text), Ok(n) if n > 0) {
                let shown = line(String::from_utf8_lossy(&text).trim_end());
                if !shown.is_empty() {
                    complaining.tell(Update::Complaint(shown));
                }
                text.clear();
            }
        })?;
        std::thread::Builder::new().name("from-claude".into()).spawn(move || {
            let mut r = BufReader::with_capacity(1 << 16, stdout);
            let mut line = Vec::new();
            loop {
                line.clear();
                match r.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                    Ok(n) if n > 0 && line.ends_with(b"\n") => {
                        shared.handle(String::from_utf8_lossy(&line).trim_end());
                    }
                    // End of output, a read error, an unfinished last line or an endless one.
                    _ => break,
                }
            }
            shared.ended(&said_all);
        })?;
        lock(&me.shared.state).send(&protocol::hello(HELLO));
        Ok(me)
    }

    /// Returns false if it is too late to say anything.
    pub fn say(&self, text: &str) -> bool {
        self.say_after(None, text)
    }

    /// The same, with something from this app in front of the person's words.
    pub fn say_after(&self, before: Option<&str>, text: &str) -> bool {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
        let id = protocol::message_id(time, COUNT.fetch_add(1, Ordering::Relaxed));
        let mut s = lock(&self.shared.state);
        let sent = !s.closing && s.send(&protocol::user(&id, before, text));
        if sent {
            s.said.push_back(id);
        }
        sent
    }

    /// Gives `claude` something that another chat wrote. The first permit is one of the few that a project has
    /// until the person says something, and the second says that these two chats may do this. `about` comes
    /// after the text and is always one of this app's own sentences, because `claude` carries out commands and
    /// opens files that the last part of a message names.
    pub fn pass_on(&self, _one: MessagePermit, _pass: PassPermit, text: &str, about: &'static str) -> bool {
        self.say_after(Some(text), about)
    }

    /// Lets this chat start another one or write to it, which may do as much without asking as this one.
    pub fn share_mode(&self) -> Option<SharePermit> {
        match lock(&self.shared.state).decide_mode(modes::Event::StartsChat) {
            modes::Action::Share(permit) => Some(permit),
            _ => None,
        }
    }

    /// Before a message from another chat, which gave `permit`: from here on this one does no more without
    /// asking than that one. Returns the new mode if it had to change.
    pub fn follow(&self, permit: SharePermit) -> Result<Option<Mode>, Late> {
        lock(&self.shared.state).follow(permit)
    }

    /// Answers `Update::Asked`. Returns false if `claude` no longer waits for it.
    pub fn reply(&self, ask: u64, text: &str, failed: bool) -> bool {
        let mut s = lock(&self.shared.state);
        let Some(at) = s.asked.iter().position(|a| a.ask == ask) else { return false };
        let a = s.asked.remove(at);
        s.send(&protocol::server_result(&a.request, &a.id, protocol::tool_result(text, failed)))
    }

    /// The person pressed Allow on this card. Returns false if the card was no longer valid. After a plan,
    /// `claude` goes on in the mode where it asks.
    pub fn allow(&self, card: u64) -> bool {
        self.allow_plan(card, Mode::Ask)
    }

    /// The same, for a plan and how to carry it out.
    pub fn allow_plan(&self, card: u64, then: Mode) -> bool {
        let mut s = lock(&self.shared.state);
        let Some((id, plan)) = s.cards.get(&card).map(|c| (c.id, c.plan)) else { return false };
        match s.decide(Event::UserAllow { id, card }) {
            Action::Allow(permit) => {
                // First, because `claude` would go back to the mode from before the plan otherwise.
                if plan && !s.choose(then) {
                    return false;
                }
                s.grant(permit)
            }
            Action::Nothing | Action::Deny { .. } => {
                // The core disagrees with our list of cards. Refuse, and tell claude so.
                if let Some(c) = s.cards.remove(&card) {
                    s.send(&protocol::deny(&c.request, "This request is no longer open."));
                }
                false
            }
        }
    }

    /// The person pressed Deny on this card.
    pub fn deny(&self, card: u64, why: &str) -> bool {
        lock(&self.shared.state).deny(card, why)
    }

    /// The person chose how much `claude` may do without asking. `Update::Mode` follows. Returns false if it
    /// is too late.
    pub fn set_mode(&self, mode: Mode) -> bool {
        lock(&self.shared.state).choose(mode)
    }

    /// The person chose how much `claude` thinks before it answers, from the next message on.
    /// `Update::Effort` says what it really does, because not every model can do all of them. Returns
    /// false if it is too late.
    pub fn set_effort(&self, level: &str) -> bool {
        let s = lock(&self.shared.state);
        s.send(&protocol::set_effort(ABOUT, level)) && s.send(&protocol::applied(ABOUT))
    }

    /// Stop the current reply. Open cards are cancelled by `claude`.
    pub fn stop(&self) {
        lock(&self.shared.state).send(&protocol::interrupt(STOP));
    }

    /// End `claude` and everything it started. `Update::Ended` follows.
    pub fn end(&self) {
        lock(&self.shared.family).kill();
    }

    /// Is this process `claude`, or something it started? "Yes" when that cannot be found out.
    pub fn owns(&self, pid: u32) -> bool {
        lock(&self.shared.family).owns(pid)
    }

    /// Lets `claude` finish its answer and its transcript, and end by itself. It waits for this app before each
    /// tool, so it is heard until then. Whatever needs the person is refused.
    pub fn close(&self) {
        let mut s = lock(&self.shared.state);
        s.closing = true;
        let cards: Vec<u64> = s.cards.keys().copied().collect();
        for card in cards {
            s.deny(card, LEFT);
        }
        s.finish();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}
