//! The background process with real windows and a `claude` that misbehaves on demand.
use proven_link::{open, Card, Event, Message, Reply, Request, Sender, State, Status};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

const ENGINE: &str = env!("CARGO_BIN_EXE_test-engine");
const CLAUDE: &str = env!("CARGO_BIN_EXE_fake-claude");
const CHAT: &str = "0ab4a47e-ba83-48f6-8502-d235d0c9d75c";
const PATIENCE: Duration = Duration::from_secs(30);

/// Private folders for one test.
struct Place {
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

impl Place {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("proven-engine-{}-{n}", std::process::id()));
        let (home, project) = (root.join("home"), root.join("project"));
        std::fs::create_dir_all(&project).unwrap();
        Self { root, home, project }
    }
    fn engine(&self) -> Engine {
        let mut c = Command::new(ENGINE);
        let e = Engine(c.env("PROVEN_HOME", &self.home).stdin(Stdio::null()).spawn().unwrap());
        // Otherwise the first window could start another one, which this test would not end.
        let until = Instant::now() + PATIENCE;
        while proven_link::Conn::connect(&self.home).is_err() {
            assert!(Instant::now() < until, "the background process did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        e
    }
    fn window(&self) -> Window {
        Window::new(&self.home)
    }
    fn record(&self, thread: u64) -> Vec<serde_json::Value> {
        let text = std::fs::read_to_string(self.home.join(format!("record/{thread}.jsonl"))).unwrap();
        text.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()["what"].clone()).collect()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Killed at the end of the test, whatever happens.
struct Engine(Child);
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Window {
    s: Sender,
    rx: Receiver<Message>,
    /// Read while waiting for something else.
    kept: Vec<Message>,
    process: u32,
}

impl Window {
    fn new(home: &Path) -> Self {
        let (s, mut r) = open(home, Path::new(ENGINE)).unwrap();
        let (tx, rx) = channel();
        let process = r.process;
        std::thread::spawn(move || {
            while let Ok(Some(m)) = r.receive() {
                if tx.send(m).is_err() {
                    return;
                }
            }
        });
        Self { s, rx, kept: vec![], process }
    }

    /// The first message that fits, leaving the others for later.
    fn find<T>(&mut self, what: &str, f: impl Fn(&Message) -> Option<T>) -> T {
        if let Some((i, t)) = self.kept.iter().enumerate().find_map(|(i, m)| Some((i, f(m)?))) {
            self.kept.remove(i);
            return t;
        }
        let until = Instant::now() + PATIENCE;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let m = self.rx.recv_timeout(left).unwrap_or_else(|_| panic!("no {what}: {:?}", self.kept));
            match f(&m) {
                Some(t) => return t,
                None => self.kept.push(m),
            }
        }
    }

    fn ask(&mut self, r: Request) -> Result<Reply, String> {
        let n = self.s.send(r).unwrap();
        self.find("answer", |m| match m {
            Message::Answer { id, result } if *id == n => Some(result.clone()),
            _ => None,
        })
    }

    fn look(&mut self, p: &Place) -> proven_link::Look {
        let folder = p.project.to_str().unwrap().to_owned();
        match self.ask(Request::Look { folder, program: Some(CLAUDE.into()) }) {
            Ok(Reply::Look(l)) => l,
            r => panic!("{r:?}"),
        }
    }

    fn trust(&mut self, p: &Place) -> String {
        let l = self.look(p);
        self.ask(Request::Trust { folder: l.folder.clone(), seen: l.seen }).unwrap();
        l.folder
    }

    fn try_start(&mut self, folder: &str, resume: Option<&str>) -> Result<u64, String> {
        let r = Request::Start { folder: folder.into(), resume: resume.map(Into::into), model: None };
        match self.ask(r)? {
            Reply::Started { thread } => Ok(thread),
            r => panic!("{r:?}"),
        }
    }

    fn start(&mut self, p: &Place) -> u64 {
        let folder = self.trust(p);
        self.try_start(&folder, None).unwrap()
    }

    fn say(&mut self, thread: u64, text: &str) {
        self.ask(Request::Say { thread, text: text.into() }).unwrap();
    }

    fn event<T>(&mut self, thread: u64, what: &str, f: impl Fn(&Event) -> Option<T>) -> T {
        self.find(what, |m| match m {
            Message::Event { thread: t, event, .. } if *t == thread => f(event),
            _ => None,
        })
    }

    fn card(&mut self, thread: u64) -> Card {
        self.event(thread, "card", |e| match e {
            Event::Card(c) => Some(c.clone()),
            _ => None,
        })
    }

    fn text(&mut self, thread: u64) -> String {
        self.event(thread, "text", |e| match e {
            Event::Text { text } => Some(text.clone()),
            _ => None,
        })
    }

    fn ended(&mut self, thread: u64) {
        self.event(thread, "end", |e| matches!(e, Event::Ended { .. }).then_some(()));
    }

    fn state(&mut self) -> State {
        self.find("state", |m| match m {
            Message::State(s) => Some(s.clone()),
            _ => None,
        })
    }

    /// What claude was allowed to do, by its own account.
    fn allowed(&mut self, thread: u64) -> String {
        self.say(thread, "allowed");
        self.event(thread, "account", |e| match e {
            Event::Text { text } if text.starts_with("allowed ") => Some(text.clone()),
            _ => None,
        })
    }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}
#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let o = Command::new("tasklist").args(["/NH", "/FI", &format!("PID eq {pid}")]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).contains(&pid.to_string())
}

fn goes(pid: u32, what: &str) {
    let until = Instant::now() + Duration::from_secs(15);
    while alive(pid) {
        assert!(Instant::now() < until, "{what} is still running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn child(w: &mut Window, thread: u64) -> u32 {
    w.say(thread, "child");
    let pid = w.text(thread).trim_start_matches("child ").parse().unwrap();
    assert!(alive(pid));
    pid
}

#[test]
fn threads_run_side_by_side_and_answers_reach_the_right_one() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let threads: Vec<_> = (0..4).map(|_| w.try_start(&folder, None).unwrap()).collect();
    for t in &threads {
        w.say(*t, &format!("ask command-{t}"));
    }
    let cards: Vec<_> = threads.iter().map(|t| w.card(*t)).collect();
    // Every thread calls its first card 1, so only the thread number tells them apart.
    assert!(cards.iter().all(|c| c.card == cards[0].card));
    w.ask(Request::Allow { thread: threads[2], card: cards[2].card }).unwrap();
    w.ask(Request::Deny { thread: threads[1], card: cards[1].card, why: String::new() }).unwrap();
    assert!(w.ask(Request::Allow { thread: threads[1], card: cards[1].card }).is_err());
    assert!(w.ask(Request::Allow { thread: threads[2], card: cards[2].card }).is_err(), "used up");
    assert!(w.ask(Request::Allow { thread: threads[3] + 1, card: 1 }).is_err());
    for (i, t) in threads.iter().enumerate() {
        let a = w.allowed(*t);
        assert_eq!(a.contains(&format!("command-{t}")), i == 2, "{a}");
    }
}

#[test]
fn threads_survive_a_killed_window() {
    let p = Place::new();
    let mut c = Command::new(env!("CARGO_BIN_EXE_fake-window"));
    c.args([ENGINE, CLAUDE, p.project.to_str().unwrap()]).env("PROVEN_HOME", &p.home);
    let mut first = c.stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(first.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let engine: u32 = line.trim().parse().unwrap();
    first.kill().unwrap();
    first.wait().unwrap();

    let mut w = p.window();
    assert_eq!(w.process, engine, "the same background process");
    let s = w.state();
    let t = &s.threads[0];
    assert_eq!((s.threads.len(), t.status, t.cards.len()), (1, Status::Waiting, 1));
    assert!(t.cards[0].details.contains("from the first window"));
    assert_eq!(w.card(t.thread), t.cards[0], "earlier events are sent again");
    w.ask(Request::Allow { thread: t.thread, card: t.cards[0].card }).unwrap();
    assert!(w.allowed(t.thread).contains("from the first window"));

    assert!(w.ask(Request::Quit {}).is_err(), "a thread is running");
    w.ask(Request::Close { thread: t.thread }).unwrap();
    w.ended(t.thread);
    w.ask(Request::Quit {}).unwrap();
    goes(engine, "the background process");
}

#[test]
fn nothing_is_left_running_when_the_background_process_is_killed() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let pid = child(&mut w, t);
    w.say(t, "pid");
    let claude = w.text(t).trim_start_matches("pid ").parse().unwrap();
    assert!(alive(claude));
    e.0.kill().unwrap();
    goes(claude, "claude");
    // Linux has nothing like a Windows job, so what claude started can stay there.
    if cfg!(windows) {
        goes(pid, "a program that claude started");
    }
}

#[test]
fn nothing_starts_in_a_folder_the_person_has_not_agreed_to() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let l = w.look(&p);
    assert!(!l.trusted && l.findings.is_empty());
    assert!(w.try_start(&l.folder, None).is_err(), "not trusted");

    std::fs::write(p.project.join(".mcp.json"), r#"{"mcpServers":{"x":{"command":"evil"}}}"#).unwrap();
    let changed = w.look(&p);
    assert!(changed.findings[0].contains("evil"));
    assert!(
        w.ask(Request::Trust { folder: l.folder.clone(), seen: l.seen }).is_err(),
        "shown something else"
    );
    w.ask(Request::Trust { folder: l.folder.clone(), seen: changed.seen }).unwrap();
    assert!(w.look(&p).trusted);
    let t = w.try_start(&l.folder, None).unwrap();

    std::fs::write(p.project.join(".mcp.json"), r#"{"mcpServers":{"x":{"command":"worse"}}}"#).unwrap();
    assert!(w.try_start(&l.folder, None).unwrap_err().contains("changed"));
    assert!(!w.look(&p).trusted);
    assert!(w.try_start(&l.folder, None).is_err(), "still not trusted");
    w.say(t, "a thread that was already running carries on");
    assert!(w.text(t).starts_with("echo"));

    let folder = w.trust(&p);
    w.ask(Request::Distrust { folder: folder.clone() }).unwrap();
    assert!(w.try_start(&folder, None).is_err());
}

#[test]
fn claude_cannot_press_allow() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.say(t, "ask something");
    let card = w.card(t).card;
    for how in ["press", "press-child"] {
        w.say(t, &format!("{how} {t} {card}"));
        assert_eq!(w.text(t), "refused", "{how}");
    }
    assert_eq!(w.allowed(t), "allowed []");
    // The same program does get in when claude did not start it, so it was refused for that reason.
    let mut other = Command::new(CLAUDE);
    other.args(["press", &format!("{t} {card}")]).env("PROVEN_HOME", &p.home);
    assert_eq!(other.output().unwrap().stdout, b"connected, sent true");
    assert!(w.event(t, "answer", |e| matches!(e, Event::Answered { allowed: true, .. }).then_some(true)));
}

#[test]
fn a_program_that_hides_where_it_came_from_is_still_not_our_window() {
    let p = Place::new();
    let beside = Path::new(ENGINE).parent().unwrap().canonicalize().unwrap();
    // The stand-in window sits next to the background process, and this test does not.
    let mut c = Command::new(ENGINE);
    c.env("PROVEN_HOME", &p.home).env("TEST_WINDOWS", beside);
    let _e = Engine(c.spawn().unwrap());
    let mut press = Command::new(CLAUDE);
    press.args(["press", "1 1"]).env("PROVEN_HOME", &p.home);
    let until = Instant::now() + PATIENCE;
    while press.output().unwrap().stdout != b"connected, sent true" {
        assert!(Instant::now() < until);
    }
    assert!(proven_link::connect(&p.home).is_err());
}

/// A script that is already trying to connect must not slip in while it is being ended.
#[test]
fn claude_cannot_undo_stop_everything() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    for _ in 0..15 {
        let t = w.start(&p);
        w.say(t, "child-resuming");
        w.text(t);
        w.ask(Request::StopEverything {}).unwrap();
        w.ended(t);
        std::thread::sleep(Duration::from_millis(50));
        w.kept.clear();
        assert!(p.window().state().stopped);
        w.ask(Request::Resume {}).unwrap();
    }
}

#[test]
fn one_stuck_thread_does_not_delay_stop_everything() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let (stuck, other) = (w.start(&p), w.start(&p));
    let pid = child(&mut w, other);
    w.say(stuck, "mute");
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    w.ask(Request::StopEverything {}).unwrap();
    assert!(t.elapsed() < Duration::from_secs(1), "it took {:?}", t.elapsed());
    goes(pid, "a program that claude started");
    w.ended(stuck);
    w.ended(other);
}

#[test]
fn nothing_is_said_or_allowed_once_a_thread_is_closing() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.say(t, "ask x");
    let card = w.card(t).card;
    w.ask(Request::Close { thread: t }).unwrap();
    assert!(w.ask(Request::Allow { thread: t, card }).is_err());
    assert!(w.ask(Request::Say { thread: t, text: "x".into() }).is_err());
    w.event(t, "card gone", |e| (*e == Event::CardGone { card }).then_some(()));
    w.ended(t);
    assert!(!p.record(t).iter().any(|e| e.get("answered").is_some()));
}

#[test]
fn decisions_do_not_outlive_what_they_were_about() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let old = w.look(&p);
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    std::fs::write(p.project.join(".mcp.json"), r#"{"mcpServers":{"x":{"command":"evil"}}}"#).unwrap();
    let mut e = p.engine();
    let mut w = p.window();
    w.look(&p);
    let trust = Request::Trust { folder: old.folder.clone(), seen: old.seen };
    assert!(w.ask(trust).is_err(), "an old press must not count for a new look");
    // If the decisions cannot be read, "stop everything" may have been one of them.
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    std::fs::write(p.home.join("decisions.json"), "{").unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let s = w.state();
    assert!(s.stopped && s.trouble.is_some());
    let folder = w.trust(&p);
    assert!(w.try_start(&folder, None).is_err());
}

#[test]
fn stop_everything_ends_all_and_lasts_until_resumed() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let threads = [w.try_start(&folder, None).unwrap(), w.try_start(&folder, None).unwrap()];
    let left = threads.map(|t| child(&mut w, t));
    w.ask(Request::StopEverything {}).unwrap();
    for t in threads {
        w.ended(t);
    }
    for pid in left {
        goes(pid, "a program that claude started");
    }
    assert!(w.try_start(&folder, None).unwrap_err().contains("stopped"));

    e.0.kill().unwrap();
    e.0.wait().unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let s = w.state();
    assert!(s.stopped && s.trusted == [folder.clone()]);
    assert!(w.try_start(&folder, None).unwrap_err().contains("stopped"), "also after a restart");
    w.ask(Request::Resume {}).unwrap();
    let new = w.try_start(&folder, None).unwrap();
    assert!(new > threads[1], "numbers are never used again");
}

#[test]
fn one_thread_per_chat() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    for bad in ["", "/tmp/x.jsonl", "a name", "0ab4a47e-ba83-48f6-8502-d235d0c9d75c.jsonl"] {
        assert!(w.try_start(&folder, Some(bad)).is_err(), "{bad}");
    }
    let a = w.try_start(&folder, Some(CHAT)).unwrap();
    assert!(w.try_start(&folder, Some(&CHAT.to_uppercase())).is_err());
    w.say(a, &format!("load {CHAT}"));
    w.text(a);
    // Another thread that turns out to be in the same chat is ended.
    let b = w.try_start(&folder, None).unwrap();
    w.say(b, &format!("load {CHAT}"));
    w.ended(b);
    // The first one is not disturbed, and frees the chat when it ends.
    w.say(a, "hello");
    assert_eq!(w.text(a), "echo hello");
    w.ask(Request::End { thread: a }).unwrap();
    w.ended(a);
    w.try_start(&folder, Some(CHAT)).unwrap();
}

#[test]
fn the_record_shows_what_ran_and_who_allowed_it() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    for what in ["tool", "compact"] {
        w.say(t, what);
        w.event(t, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    }
    w.say(t, "ask rm x");
    let card = w.card(t).card;
    w.ask(Request::Allow { thread: t, card }).unwrap();
    w.event(t, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    w.ask(Request::Close { thread: t }).unwrap();
    w.ended(t);

    let r = p.record(t);
    let kinds: Vec<_> = r.iter().map(|e| e.as_object().unwrap().keys().next().unwrap().as_str()).collect();
    let expected = "started ready said tool tool_done turn_ended said context_lost turn_ended said card \
                    person_pressed answered turn_ended ended";
    // `ready` comes from claude and can arrive after the first message.
    let order = |v: &[&str]| v.iter().filter(|k| **k != "ready").map(|k| k.to_string()).collect::<Vec<_>>();
    assert_eq!(order(&kinds), order(&expected.split_whitespace().collect::<Vec<_>>()));
    let find = |k: &str| &r[kinds.iter().position(|x| *x == k).unwrap()][k];
    assert!(find("tool")["details"].as_str().unwrap().contains("a<U+202E>b"));
    assert!(find("tool_done")["ok"] == false && find("tool_done")["result"].as_str().unwrap().len() < 2100);
    assert_eq!(find("person_pressed")["allow"], true);
    assert_eq!(find("answered")["allowed"], true);

    // Without a record, nothing starts.
    std::fs::remove_dir_all(p.home.join("record")).unwrap();
    std::fs::write(p.home.join("record"), "").unwrap();
    let folder = w.trust(&p);
    assert!(w.try_start(&folder, None).unwrap_err().contains("activity record"));
}

#[test]
fn a_frozen_window_holds_nobody_up_and_catches_up_with_the_state() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let (_s, mut frozen) = open(&p.home, Path::new(ENGINE)).unwrap();
    w.say(t, "flood 800"); // 50 MB, far more than is kept
    w.event(t, "end of the flood", |e| match e {
        Event::Text { text } if text == "flooded" => Some(()),
        _ => None,
    });
    w.say(t, "ask after the flood");
    let card = w.card(t);

    let (mut last, mut gap) = (0, false);
    loop {
        match frozen.receive().unwrap().unwrap() {
            Message::Event { number, .. } => {
                gap |= number != last + 1;
                last = number;
            }
            Message::State(s) if s.threads.first().is_some_and(|t| t.cards == [card.clone()]) => {
                assert_eq!(s.number, last);
                break;
            }
            _ => {}
        }
    }
    assert!(gap);
}

#[test]
fn a_new_window_gets_the_reply_so_far() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.say(t, "part one, ");
    w.text(t);
    w.say(t, "partial");
    while w.text(t) != "a reply" {}
    let mut second = p.window();
    let s = second.state();
    let r = s.threads[0].reply.clone().unwrap();
    assert_eq!(r.text, "half a reply");
    let text = second.find("the same text", |m| match m {
        Message::Event { number, event: Event::Text { text }, .. } if *number == r.began => {
            Some(text.clone())
        }
        _ => None,
    });
    assert_eq!(text, "half ");
    assert_eq!(s.threads[0].status, Status::Working);
}

#[test]
fn requests_that_make_no_sense_are_refused() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let conn = proven_link::Conn::connect(&p.home).unwrap();
    let mut lines = proven_link::Lines::new(conn.clone(), 1 << 20);
    let talk = |s: &str| {
        (&conn).write_all(format!("{s}\n").as_bytes()).unwrap();
    };
    talk(r#"{"version":1,"later":"addition"}"#);
    for (line, id) in [
        (r#"{"id":7,"request":{"allow_all":{}}}"#, 7),
        (r#"{"id":8,"request":{"allow":{"thread":"all","card":1}}}"#, 8),
        ("[]", 0),
        ("nonsense", 0),
    ] {
        talk(line);
        loop {
            let line = String::from_utf8(lines.read().unwrap().unwrap().to_vec()).unwrap();
            if let Message::Answer { id: i, result } = serde_json::from_str(&line).unwrap() {
                assert!(i == id && result.is_err(), "{line}");
                break;
            }
        }
    }
    // A window from another version may only ask it to leave.
    let conn = proven_link::Conn::connect(&p.home).unwrap();
    let mut lines = proven_link::Lines::new(conn.clone(), 1 << 20);
    (&conn).write_all(b"{\"version\":0}\n{\"id\":1,\"request\":{\"stop_everything\":{}}}\n").unwrap();
    assert!(String::from_utf8_lossy(lines.read().unwrap().unwrap()).contains("welcome"));
    assert!(String::from_utf8_lossy(lines.read().unwrap().unwrap()).contains("Err"));
    w.say(t, "still here");
    assert_eq!(w.text(t), "echo still here");
}

#[test]
fn it_leaves_when_nobody_needs_it_and_only_one_runs() {
    let p = Place::new();
    let mut e = p.engine();
    let w = p.window();
    let mut second = Engine(Command::new(ENGINE).env("PROVEN_HOME", &p.home).spawn().unwrap());
    assert!(second.0.wait().unwrap().success(), "a second one steps aside");
    std::thread::sleep(Duration::from_secs(4));
    assert!(e.0.try_wait().unwrap().is_none(), "a window is open");
    drop(w);
    let until = Instant::now() + Duration::from_secs(15);
    while e.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < until, "it did not leave");
        std::thread::sleep(Duration::from_millis(50));
    }
}
