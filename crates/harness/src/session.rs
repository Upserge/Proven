//! One running `claude` program.
use crate::locate;
use crate::process::Family;
use crate::protocol::{self, Incoming};
use crate::text::{exact, line, reveal, short};
use proven_core::approval::{self, Action, Approval, Event, Gate};
use proven_core::project::StartPermit;
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// A longer line than this ends the session instead of filling memory.
const MAX_LINE: u64 = 256 * 1024 * 1024;
/// Longer error lines are shown in parts.
const MAX_COMPLAINT: u64 = 4096;
/// Characters shown of what a tool returned.
const MAX_RESULT: usize = 2000;
const HELLO: &str = "proven-hello";
const STOP: &str = "proven-stop";

pub struct Options {
    /// Checked by `locate::check`.
    pub program: PathBuf,
    pub folder: PathBuf,
    /// Where `claude` looks for programs. Relative entries are left out.
    pub path: std::ffi::OsString,
    /// A session ID to continue.
    pub resume: Option<String>,
    pub extra: Vec<String>,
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
    },
    ToolDone {
        call: String,
        ok: bool,
        /// The start of what came back, safe to show.
        result: String,
    },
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

struct Card {
    id: u64,
    request: String,
    input: Map<String, Value>,
}

struct State {
    /// `None` only while a decision is being made. If that were ever interrupted, every later
    /// decision comes out as "nothing allowed".
    gate: Option<Gate>,
    /// Our own number for each request ID that claude uses.
    ids: HashMap<String, u64>,
    next_card: u64,
    cards: HashMap<u64, Card>,
    /// Lines for `claude`. `None` once closed.
    out: Option<Sender<String>>,
}

struct Shared {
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

impl State {
    fn decide(&mut self, e: Event) -> Action {
        let Some(gate) = self.gate.take() else { return Action::Nothing };
        let (gate, action) = approval::step(gate, e);
        self.gate = Some(gate);
        action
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

    fn grant(&mut self, permit: Approval) -> bool {
        match self.cards.remove(&permit.card()) {
            Some(c) if c.id == permit.id() => {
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
                let details = pretty(&Value::Object(input.clone()));
                let mut s = lock(&self.state);
                let id = s.number(&request);
                let gone = s.drop_cards(Some(id));
                s.next_card += 1;
                let card = s.next_card;
                s.cards.insert(card, Card { id, request, input });
                s.decide(Event::Request { id, card });
                drop(s);
                gone.into_iter().for_each(|card| self.tell(Update::CardGone { card }));
                self.tell(Update::Card { card, tool: line(&tool), details, call: line(&call) });
            }
            Incoming::RequestCancelled { request } => {
                let mut s = lock(&self.state);
                let id = s.number(&request);
                s.decide(Event::Cancel { id });
                let gone = s.drop_cards(Some(id));
                drop(s);
                gone.into_iter().for_each(|card| self.tell(Update::CardGone { card }));
            }
            Incoming::OtherRequest { request, kind } => {
                let mut s = lock(&self.state);
                s.decide(Event::Unknown);
                s.send(&protocol::unsupported(&request, &kind));
                drop(s);
                self.tell(Update::Unknown(line(&kind)));
            }
            Incoming::Response { request, ok } if request == HELLO => {
                self.tell(if ok { Update::Ready } else { Update::HandshakeFailed });
            }
            Incoming::Init { session, version, mode } => self.tell(Update::Loaded { session, version, mode }),
            Incoming::Text(t) => self.tell(Update::Text(reveal(&t))),
            Incoming::Tools(calls) => {
                for c in calls {
                    let details = pretty(&c.input);
                    self.tell(Update::Tool { call: line(&c.call), tool: line(&c.tool), details });
                }
            }
            Incoming::ToolsDone(done) => {
                for d in done {
                    let result = reveal(&short(&d.result, MAX_RESULT));
                    self.tell(Update::ToolDone { call: line(&d.call), ok: d.ok, result });
                }
            }
            Incoming::Compacted => self.tell(Update::Compacted),
            Incoming::TurnEnded { session, ok, reason } => {
                self.tell(Update::TurnEnded { session, ok, reason })
            }
            Incoming::Garbage => {
                lock(&self.state).decide(Event::Unknown);
                self.tell(Update::Unknown("unreadable line".into()));
            }
            Incoming::Response { .. } | Incoming::Other(_) => {}
        }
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
    pub fn start(_permit: StartPermit, o: &Options, updates: Sender<Update>) -> io::Result<Self> {
        let mut cmd = Command::new(&o.program);
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
        cmd.args(["--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"]);
        if let Some(id) = &o.resume {
            // One argument, so an ID that starts with a dash cannot become an option.
            cmd.arg(format!("--resume={id}"));
        }
        cmd.args(&o.extra).current_dir(&o.folder);
        let path = locate::safe_path(&o.path);
        cmd.env("PATH", path.ok_or_else(|| io::Error::other("no safe folder on the search path (PATH)"))?);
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
            state: Mutex::new(State {
                gate: Some(approval::new()),
                ids: HashMap::new(),
                next_card: 0,
                cards: HashMap::new(),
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
        lock(&self.shared.state).send(&protocol::user(text))
    }

    /// The person pressed Allow on this card. Returns false if the card was no longer valid.
    pub fn allow(&self, card: u64) -> bool {
        let mut s = lock(&self.shared.state);
        let Some(id) = s.cards.get(&card).map(|c| c.id) else { return false };
        match s.decide(Event::UserAllow { id, card }) {
            Action::Allow(permit) => s.grant(permit),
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
        let mut s = lock(&self.shared.state);
        let Some(c) = s.cards.remove(&card) else { return false };
        s.decide(Event::UserDeny { id: c.id });
        s.send(&protocol::deny(&c.request, why));
        true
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

    /// Let `claude` finish writing its transcript and end by itself.
    pub fn close(&self) {
        lock(&self.shared.state).out = None;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.end();
    }
}
