//! The background process with real windows and a `claude` that misbehaves on demand.
use proven_link::{
    open, Author, Card, Effort, Event, Limit, Message, Mode, NoteStatus, Reply, Request, Sender, Span, State,
    Status, Team,
};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};
use testkit::alive;

const ENGINE: &str = env!("CARGO_BIN_EXE_test-engine");
const CLAUDE: &str = env!("CARGO_BIN_EXE_fake-claude");
const SESSION: &str = "0ab4a47e-ba83-48f6-8502-d235d0c9d75c";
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
        self.settle(&mut c);
        let e = Engine(c.stdin(Stdio::null()).spawn().unwrap());
        // Otherwise the first window could start another one, which this test would not end.
        let until = Instant::now() + PATIENCE;
        while proven_link::Conn::connect(&self.home).is_err() {
            assert!(Instant::now() < until, "the background process did not start");
            std::thread::sleep(Duration::from_millis(10));
        }
        e
    }
    /// Nothing may touch the real folders of whoever runs the tests.
    fn settle(&self, c: &mut Command) {
        c.env("PROVEN_HOME", &self.home).env("CLAUDE_CONFIG_DIR", self.root.join("claude"));
        c.env("CLAUDE_CODE_TMPDIR", self.root.join("tmp"));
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
        Self::at(home, Path::new(ENGINE))
    }

    fn at(home: &Path, engine: &Path) -> Self {
        let (s, mut r) = open(home, engine).unwrap();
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

    fn try_start(&mut self, folder: &str, chat: Option<u64>) -> Result<u64, String> {
        match self.ask(Request::Start {
            folder: folder.into(),
            chat,
            model: None,
            effort: None,
            mode: Mode::Ask,
            main: false,
        })? {
            Reply::Started { thread, .. } => Ok(thread),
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

    /// Says something and waits for the whole answer.
    fn turn(&mut self, thread: u64, text: &str) -> String {
        self.say(thread, text);
        let answer = self.text(thread);
        self.event(thread, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
        answer
    }

    fn close(&mut self, thread: u64) {
        self.ask(Request::Close { thread }).unwrap();
        self.ended(thread);
    }

    fn chats(&mut self) -> Vec<proven_link::Chat> {
        match self.ask(Request::Chats { most: 100, skip: 0 }) {
            Ok(Reply::Chats(c)) => c,
            r => panic!("{r:?}"),
        }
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
    w.ask(Request::Allow { thread: threads[2], card: cards[2].card, then: None }).unwrap();
    w.ask(Request::Deny { thread: threads[1], card: cards[1].card, why: String::new() }).unwrap();
    assert!(w.ask(Request::Allow { thread: threads[1], card: cards[1].card, then: None }).is_err());
    assert!(
        w.ask(Request::Allow { thread: threads[2], card: cards[2].card, then: None }).is_err(),
        "used up"
    );
    assert!(w.ask(Request::Allow { thread: threads[3] + 1, card: 1, then: None }).is_err());
    for (i, t) in threads.iter().enumerate() {
        let a = w.allowed(*t);
        assert_eq!(a.contains(&format!("command-{t}")), i == 2, "{a}");
    }
}

#[test]
fn the_person_chooses_the_mode() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let start =
        Request::Start { folder, chat: None, model: None, effort: None, mode: Mode::Edits, main: false };
    let Ok(Reply::Started { thread: t, .. }) = w.ask(start) else { panic!("not started") };
    let mode = |w: &mut Window| {
        w.event(t, "mode", |e| match e {
            Event::Started { mode, .. } | Event::Mode { mode } => Some(*mode),
            _ => None,
        })
    };
    assert_eq!(mode(&mut w), Mode::Edits);
    assert!(w.turn(t, "args").contains("--permission-mode=acceptEdits"));
    w.ask(Request::SetMode { thread: t, mode: Mode::Plan }).unwrap();
    assert_eq!(mode(&mut w), Mode::Plan);
    assert_eq!(p.window().state().threads[0].mode, Mode::Plan, "a new window knows it too");

    // Only a plan says how to go on.
    w.say(t, "ask x");
    let c = w.card(t);
    assert!(!c.plan);
    let odd = Request::Allow { thread: t, card: c.card, then: Some(Mode::Edits) };
    assert!(w.ask(odd).is_err());
    w.ask(Request::Deny { thread: t, card: c.card, why: String::new() }).unwrap();
    w.say(t, "plan 1. do it");
    let c = w.card(t);
    assert!(c.plan && c.details == "1. do it");
    w.ask(Request::Allow { thread: t, card: c.card, then: Some(Mode::Edits) }).unwrap();
    assert_eq!(mode(&mut w), Mode::Edits);

    // Every choice is in the record, before anything that came of it.
    let record = std::fs::read_to_string(p.home.join(format!("record/{t}.jsonl"))).unwrap();
    let at = |what: &str| record.find(what).unwrap_or_else(|| panic!("no {what} in {record}"));
    assert!(at(r#""person_chose":{"mode":"plan"}"#) < at(r#""mode":{"mode":"plan"}}"#));
    assert!(at(r#""allow":true,"then":"edits""#) < at(r#""what":{"mode":{"mode":"edits"}}"#));

    w.say(t, "mode bypassPermissions");
    let why = w.event(t, "notice", |e| match e {
        Event::Notice { text } => Some(text.clone()),
        _ => None,
    });
    assert!(why.contains("bypassPermissions"), "{why}");
    w.ended(t);
    assert!(w.ask(Request::SetMode { thread: t, mode: Mode::Ask }).is_err());
}

#[test]
fn windows_know_how_full_a_chat_is_and_how_much_claude_thinks() {
    let p = Place::new();
    std::fs::write(p.project.join("tells"), "").unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let effort = Some(Effort::High);
    let start = Request::Start { folder, chat: None, model: None, effort, mode: Mode::Ask, main: false };
    let Ok(Reply::Started { thread: t, .. }) = w.ask(start) else { panic!("not started") };
    assert!(w.turn(t, "args").contains("--effort=high"));
    let until = |w: &mut Window, f: &dyn Fn(&State) -> bool| while !f(&w.state()) {};
    until(&mut w, &|s| {
        s.threads.first().is_some_and(|t| t.effort == effort && t.context == Some((1000, 200_000)))
    });
    // It says what claude does, and not only what the person chose.
    w.ask(Request::SetEffort { thread: t, effort: Effort::Low }).unwrap();
    until(&mut w, &|s| s.threads[0].effort == Some(Effort::Low));
    w.ask(Request::SetEffort { thread: t, effort: Effort::Max }).unwrap();
    w.say(t, r#"limits {"unifiedWindows":{"five_hour":{"utilization":0.834,"resetsAt":5},"seven_day":{"utilization":1.2,"resetsAt":6},"new":{"utilization":1,"resetsAt":6},"seven_day_x":{}}}"#);
    let limit = |percent, resets| Limit { percent, resets };
    until(&mut w, &|s| {
        s.limits == [(Span::FiveHours, limit(83, 5)), (Span::Week, limit(120, 6))].into()
            && s.threads[0].context == Some((2000, 200_000))
    });
    // An older claude names one limit. The other one still counts.
    w.say(t, r#"limits {"rateLimitType":"five_hour","utilization":0.9,"resetsAt":7}"#);
    until(&mut w, &|s| s.limits.len() == 2 && s.limits[&Span::FiveHours] == limit(90, 7));
    assert_eq!(p.window().state().threads[0].effort, Some(Effort::Low), "a new window knows it too");
    // What was counted before says nothing about a summary.
    w.say(t, "compact");
    until(&mut w, &|s| s.threads[0].context.is_none());
}

/// What the person decided is kept in the app's own folder, which Claude must not change unseen.
#[test]
fn edits_are_not_accepted_where_this_app_keeps_its_files() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    for folder in [&p.root, &p.home, &p.home.join("record")] {
        let look = Request::Look { folder: folder.to_str().unwrap().into(), program: Some(CLAUDE.into()) };
        let Ok(Reply::Look(l)) = w.ask(look) else { panic!("no look at {folder:?}") };
        w.ask(Request::Trust { folder: l.folder.clone(), seen: l.seen }).unwrap();
        let start = Request::Start {
            folder: l.folder.clone(),
            chat: None,
            model: None,
            effort: None,
            mode: Mode::Edits,
            main: false,
        };
        assert!(w.ask(start).unwrap_err().contains("own files"));
        let t = w.try_start(&l.folder, None).unwrap();
        assert!(w.ask(Request::SetMode { thread: t, mode: Mode::Edits }).unwrap_err().contains("own files"));
        w.say(t, "plan 1. do it");
        let card = w.card(t).card;
        let begin = |then| Request::Allow { thread: t, card, then: Some(then) };
        assert!(w.ask(begin(Mode::Edits)).unwrap_err().contains("own files"));
        w.ask(begin(Mode::Ask)).unwrap();
        w.close(t);
    }
}

#[test]
fn threads_survive_a_killed_window() {
    let p = Place::new();
    let mut c = Command::new(env!("CARGO_BIN_EXE_fake-window"));
    c.args([ENGINE, CLAUDE, p.project.to_str().unwrap()]);
    p.settle(&mut c);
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
    w.ask(Request::Allow { thread: t.thread, card: t.cards[0].card, then: None }).unwrap();
    assert!(w.allowed(t.thread).contains("from the first window"));

    assert!(w.ask(Request::Quit {}).is_err(), "a thread is running");
    w.ask(Request::Close { thread: t.thread }).unwrap();
    w.ended(t.thread);
    w.ask(Request::Quit {}).unwrap();
    goes(engine, "the background process");
}

#[test]
fn it_makes_way_for_another_version_with_its_chats() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let pid = child(&mut w, t);
    // A window of another version, as after an update. The first answer to quitting is no.
    let conn = proven_link::Conn::connect(&p.home).unwrap();
    let mut lines = proven_link::Lines::new(conn.clone(), 1 << 20);
    (&conn).write_all(b"{\"version\":0}\n{\"id\":1,\"request\":{\"quit\":{}}}\n").unwrap();
    assert!(String::from_utf8_lossy(lines.read().unwrap().unwrap()).contains("welcome"));
    assert!(String::from_utf8_lossy(lines.read().unwrap().unwrap()).contains("Err"));
    // A program from another folder does not get it to leave.
    let elsewhere = p.root.join("elsewhere").join("proven-engine");
    assert!(proven_link::make_way(&p.home, &elsewhere).is_err());
    w.say(t, "still here");
    assert_eq!(w.text(t), "echo still here");
    proven_link::make_way(&p.home, Path::new(ENGINE)).unwrap();
    assert!(e.0.wait().unwrap().success());
    goes(pid, "what claude started");
    // Fine when there is none. And it does not count as stopped by the person.
    proven_link::make_way(&p.home, Path::new(ENGINE)).unwrap();
    let _e = p.engine();
    let mut w = p.window();
    assert!(!w.state().stopped);
    w.start(&p);
}

/// On Windows, the program of a running process cannot be deleted, and the installer ends it first.
#[cfg(unix)]
#[test]
fn it_makes_way_for_a_copy_that_was_put_in_its_place() {
    let p = Place::new();
    for thrown_away in [true, false] {
        let app = p.root.join("Proven.app");
        let engine = app.join("proven-engine");
        // Copied by another program, because Linux does not start a file that is open for writing.
        let install = || {
            std::fs::create_dir_all(&app).unwrap();
            assert!(Command::new("cp").arg(ENGINE).arg(&engine).status().unwrap().success());
        };
        let start = || {
            let mut c = Command::new(&engine);
            p.settle(&mut c);
            let e = Engine(c.stdin(Stdio::null()).spawn().unwrap());
            let until = Instant::now() + PATIENCE;
            while proven_link::Conn::connect(&p.home).is_err() {
                assert!(Instant::now() < until, "the background process did not start");
                std::thread::sleep(Duration::from_millis(10));
            }
            e
        };
        install();
        let mut old = start();
        let mut w = Window::at(&p.home, &engine);
        let t = w.start(&p);
        let pid = child(&mut w, t);
        if thrown_away {
            std::fs::create_dir_all(p.root.join(".Trash")).unwrap();
            std::fs::rename(&app, p.root.join(".Trash/Proven.app")).unwrap();
        } else {
            std::fs::remove_dir_all(&app).unwrap();
        }
        install();
        // The chat goes on until the person says otherwise.
        let refused = open(&p.home, &engine).err().unwrap();
        assert!(
            matches!(&refused, proven_link::OpenError::OtherVersion(why) if why == proven_link::RUNNING),
            "{refused:?}"
        );
        w.say(t, "still here");
        assert_eq!(w.text(t), "echo still here");
        proven_link::make_way(&p.home, &engine).unwrap();
        assert!(old.0.wait().unwrap().success());
        goes(pid, "what claude started");
        let new = start();
        assert_eq!(Window::at(&p.home, &engine).process, new.0.id());
    }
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
    p.settle(&mut c);
    c.env("TEST_WINDOWS", beside);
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
    assert!(w.ask(Request::Allow { thread: t, card, then: None }).is_err());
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
    assert!(w.try_start(&folder, Some(99)).is_err(), "there is no such chat");
    let a = w.try_start(&folder, None).unwrap();
    w.turn(a, &format!("load {SESSION}"));
    let chat = w.chats()[0].chat;
    assert!(w.try_start(&folder, Some(chat)).unwrap_err().contains("running"));
    assert!(w.ask(Request::DeleteChat { chat }).unwrap_err().contains("running"));
    // Another thread that turns out to be in the same session is ended.
    let b = w.try_start(&folder, None).unwrap();
    w.say(b, &format!("load {SESSION}"));
    w.ended(b);
    // The first one is not disturbed, and frees the chat when it ends.
    assert_eq!(w.turn(a, "hello"), "echo hello");
    w.close(a);
    w.try_start(&folder, Some(chat)).unwrap();
}

#[test]
fn chats_are_saved_found_continued_and_deleted() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let a = w.try_start(&folder, None).unwrap();
    w.turn(a, &format!("load {SESSION}"));
    w.turn(a, "the purple \u{202e}elephant");
    w.say(a, "ask rm x");
    let card = w.card(a).card;
    w.ask(Request::Deny { thread: a, card, why: String::new() }).unwrap();
    w.event(a, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    // Never used, so it is not kept.
    let empty = w.try_start(&folder, None).unwrap();
    w.close(empty);
    // A kill loses at most the last moment. This much has been quiet for longer.
    std::thread::sleep(Duration::from_secs(1));
    e.0.kill().unwrap();
    e.0.wait().unwrap();

    let _e = p.engine();
    let mut w = p.window();
    let chats = w.chats();
    assert_eq!(chats.len(), 1, "{chats:?}");
    assert_eq!(chats[0].folder, folder);
    let chat = chats[0].chat;
    w.ask(Request::RenameChat { chat, title: "Animals".into() }).unwrap();
    let Ok(Reply::Found(f)) = w.ask(Request::Search { words: "ELEPHANT purple".into(), most: 9 }) else {
        panic!("no answer")
    };
    assert!(f.len() == 1 && f[0].chat.title == "Animals");
    assert!(f[0].entry.as_ref().unwrap().1.contains("<U+202E>"));
    let entries = |w: &mut Window| w.ask(Request::Entries { chat, before: None, most: 100 });
    let Ok(Reply::Entries(all)) = entries(&mut w) else { panic!("no answer") };
    use proven_link::Kind::{self as K, Denied, Said};
    assert_eq!(
        all.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [Said, K::Reply, Said, K::Reply, Said, Denied, K::Reply]
    );

    // claude still has its own transcript, so the session is resumed by its ID.
    let projects = p.root.join("claude/projects/x");
    std::fs::create_dir_all(&projects).unwrap();
    let transcript = projects.join(format!("{SESSION}.jsonl"));
    std::fs::write(&transcript, "{}\n").unwrap();
    let b = w.try_start(&folder, Some(chat)).unwrap();
    assert!(w.turn(b, "args").contains(&format!("--resume={SESSION}")));
    w.close(b);

    // It ended by itself after it was resumed, so there is nothing wrong with its transcript.
    std::fs::write(p.project.join("leave-when-ready"), "").unwrap();
    let left = w.try_start(&folder, Some(chat)).unwrap();
    w.ended(left);
    std::fs::remove_file(p.project.join("leave-when-ready")).unwrap();
    let again = w.try_start(&folder, Some(chat)).unwrap();
    assert!(w.turn(again, "args").contains(&format!("--resume={SESSION}")));
    w.close(again);

    // If claude cannot resume it, the next start uses the saved text.
    std::fs::write(p.project.join("refuse-resume"), "").unwrap();
    let c = w.try_start(&folder, Some(chat)).unwrap();
    w.event(c, "notice", |e| {
        matches!(e, Event::Notice { text } if text.contains("Start it again")).then_some(())
    });
    w.ended(c);
    let d = w.try_start(&folder, Some(chat)).unwrap();
    assert!(w.text(d).contains("purple"), "claude is given the saved text");
    w.close(d);

    let record = |t: u64| p.home.join(format!("record/{t}.jsonl"));
    assert!(record(a).exists() && record(d).exists());
    assert_eq!(w.ask(Request::DeleteChat { chat }), Ok(Reply::Deleted { left: vec![] }));
    assert!(w.chats().is_empty() && entries(&mut w).is_err());
    assert!(!transcript.exists() && ![a, b, c, d].iter().any(|t| record(*t).exists()));
    assert!(record(empty).exists(), "other records stay");
    // A window that opens now is not told what was said in it.
    let mut late = p.window();
    let t = late.try_start(&folder, None).unwrap();
    late.turn(t, "hello");
    assert!(!format!("{:?}", late.kept).contains("purple"));
    late.close(t);
}

/// The text that claude found in front of this message.
fn before(w: &mut Window, thread: u64) -> String {
    w.turn(thread, "before").strip_prefix("before ").unwrap().to_owned()
}

/// The same, for what is worked out only after something `claude` did.
fn soon(w: &mut Window, thread: u64, what: &str) {
    let until = Instant::now() + PATIENCE;
    while !before(w, thread).contains(what) {
        assert!(Instant::now() < until, "claude was never told {what}");
    }
}

fn call(w: &mut Window, thread: u64, tool: &str, input: serde_json::Value) -> String {
    w.say(thread, &format!("call {tool} {input}"));
    let answer = w.event(thread, "answer of the tool", |e| match e {
        Event::Text { text } if text.starts_with("answer ") => Some(text.clone()),
        _ => None,
    });
    w.event(thread, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    answer
}

fn remember(w: &mut Window, thread: u64, fact: &str) -> String {
    call(w, thread, "remember", serde_json::json!({ "fact": fact }))
}

fn notes(w: &mut Window, folder: &str) -> Vec<proven_link::Note> {
    match w.ask(Request::Notes { folder: folder.into() }) {
        Ok(Reply::Notes(n)) => n,
        r => panic!("{r:?}"),
    }
}

#[test]
fn chats_in_a_folder_share_notes() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let (a, b) = (w.try_start(&folder, None).unwrap(), w.try_start(&folder, None).unwrap());
    let args = w.turn(a, "args");
    assert!(args.contains("--mcp-config=") && args.contains("mcp__proven-memory__remember"), "{args}");
    assert_eq!(before(&mut w, b), "");
    assert!(remember(&mut w, a, "Tests need port 5000.").contains("Saved as note 1."));
    // The other chat gets it once, the chat that saved it does not, and a command does not lose it.
    assert_eq!(w.turn(b, "/x"), "echo /x");
    assert!(before(&mut w, b).contains("Tests need port 5000."));
    let given = w.event(b, "notes", |e| match e {
        Event::Notes { notes } => Some(notes.clone()),
        _ => None,
    });
    assert_eq!(given, [1]);
    assert_eq!((before(&mut w, b), before(&mut w, a)), (String::new(), String::new()));
    assert!(call(&mut w, b, "recall", serde_json::json!({})).contains("port 5000"));
    assert!(call(&mut w, b, "recall", serde_json::json!({"project": 1})).contains("not allowed"));

    // A summary may have lost it.
    w.turn(b, "compact");
    soon(&mut w, b, "port 5000");
    // The person corrects it, and both chats hear about that.
    let r =
        Request::SaveNote { folder: folder.clone(), text: "Tests need port 6000.".into(), replaces: Some(1) };
    assert_eq!(w.ask(r), Ok(Reply::NoteSaved { note: 2 }));
    for t in [a, b] {
        assert!(before(&mut w, t).contains("6000"));
    }
    // Deleting it takes it back.
    let remove = |status| Request::RemoveNote { folder: folder.clone(), note: 2, status };
    assert!(w.ask(remove(NoteStatus::Waiting)).is_err(), "not what the person was shown");
    w.ask(remove(NoteStatus::InUse)).unwrap();
    assert!(before(&mut w, a).contains("Note 2 no longer holds."));
    assert!(notes(&mut w, &folder).iter().all(|n| n.status == NoteStatus::Replaced && n.text.is_none()));

    // Notes outlive the background process, and a chat that goes on knows what it had.
    remember(&mut w, a, "Lunch is at noon.");
    let chats = w.chats();
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let c = w.try_start(&folder, None).unwrap();
    assert!(before(&mut w, c).contains("Lunch"));
    let from = notes(&mut w, &folder).last().unwrap().from;
    assert!(matches!(from, Author::Chat(Some(n)) if chats.iter().any(|c| c.chat == n)), "{from:?}");
    assert_eq!(w.ask(Request::Notes { folder: "elsewhere".into() }), Ok(Reply::Notes(vec![])));
}

#[test]
fn a_note_from_a_chat_that_read_the_web_waits_for_the_person() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let (a, b) = (w.try_start(&folder, None).unwrap(), w.try_start(&folder, None).unwrap());
    remember(&mut w, a, "One.");
    assert!(before(&mut w, b).contains("One."));
    assert_eq!(w.turn(a, "fetch"), "fetched");
    assert!(remember(&mut w, a, "Two.").contains("only after the person approves it"));
    assert_eq!(before(&mut w, b), "");
    let waiting = |w: &mut Window, n: Option<u32>| {
        let folder = folder.clone();
        w.find("waiting", move |m| match m {
            Message::State(s) => (s.notes_waiting.get(&folder).copied() == n).then_some(()),
            _ => None,
        });
    };
    waiting(&mut w, Some(1));
    let two = notes(&mut w, &folder).pop().unwrap();
    assert_eq!((two.text.as_deref(), two.status), (Some("Two."), NoteStatus::Waiting));
    let approve = |text: Option<&str>| Request::ApproveNote {
        folder: folder.clone(),
        note: two.note,
        replaces: None,
        text: text.map(Into::into),
    };
    w.kept.clear();
    assert!(w.ask(approve(Some("Two, says the person."))).is_ok());
    waiting(&mut w, None);
    assert!(before(&mut w, b).contains("Two, says the person."));
    assert!(w.ask(approve(None)).is_err(), "it does not wait any more");

    // The mark stays with the chat when it goes on later.
    w.close(a);
    let chat = w.chats().iter().find(|c| c.title.contains("One.")).unwrap().chat;
    let again = w.try_start(&folder, Some(chat)).unwrap();
    w.event(again, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    w.text(again);
    assert!(remember(&mut w, again, "Three.").contains("only after the person approves it"));
}

/// What `claude` reads without using a tool, or while this app is not looking, counts too.
#[test]
fn a_chat_that_may_have_read_something_unseen_does_not_share_at_once() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let mut fact = 0;
    let mut shares = |w: &mut Window, thread: u64| {
        fact += 1;
        let said = remember(w, thread, &format!("Fact {fact}."));
        assert!(said.contains("Saved as note"), "{said}");
        !said.contains("only after the person approves it")
    };
    for (text, unseen) in [
        ("/clear", false),
        ("see @C:\\notes.txt or @a.txt", false),
        ("/home/me/app/main.rs does not compile", false),
        ("clone git@github.com:org/repo.git for me@example.com: or @bob: please", false),
        ("see @\\\\server\\share\\a.txt", true),
        ("see (@tracker:issue/1)", true),
        ("/news today", true),
        ("/apps/web:deploy", true),
        ("see @tracker:issue/1", true),
    ] {
        let t = w.try_start(&folder, None).unwrap();
        w.turn(t, text);
        assert_eq!(shares(&mut w, t), !unseen, "{text}");
        w.close(t);
    }

    // Real transcripts are looked at in `real.rs`.
    let transcript = p.root.join("claude/projects/x").join(format!("{SESSION}.jsonl"));
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    let said = |id: &str, more: &str| format!("{{\"type\":\"user\",\"uuid\":\"{id}\"{more}}}\n");
    let own = [
        said(&proven_harness::protocol::message_id(1, 1), ""),
        said("x", r#","isMeta":true"#),
        said("x", r#","message":{"content":[{"type":"tool_result"}]}"#),
        said("x", r#","message":{"content":"<command-name>/context</command-name>\n <command-message>"}"#),
        said("x", r#","origin":{"kind":"task-notification"}"#),
    ]
    .concat();
    std::fs::write(&transcript, &own).unwrap();
    let t = w.try_start(&folder, None).unwrap();
    w.turn(t, &format!("load {SESSION}"));
    w.close(t);
    let chat = w.chats()[0].chat;
    for i in 0..3 {
        if i == 2 {
            // `claude` cleans up its old files. The copy is used then.
            std::fs::remove_file(&transcript).unwrap();
        }
        let t = w.try_start(&folder, Some(chat)).unwrap();
        assert!(shares(&mut w, t), "{i}");
        w.close(t);
    }

    // Another `claude` goes on with it while it is open here.
    let other = "1ab4a47e-ba83-48f6-8502-d235d0c9d75c";
    let transcript = transcript.with_file_name(format!("{other}.jsonl"));
    std::fs::write(&transcript, &own).unwrap();
    let t = w.try_start(&folder, None).unwrap();
    w.turn(t, &format!("load {other}"));
    std::fs::write(&transcript, own + &said("2ffdc096-c55d-4b1e-a209-9d07ed8d65a3", "")).unwrap();
    w.close(t);
    let touched = w.chats()[0].chat;
    let t = w.try_start(&folder, Some(touched)).unwrap();
    assert!(!shares(&mut w, t));
    w.close(t);

    // This background process ends before it can write down all that happened.
    let t = w.try_start(&folder, Some(chat)).unwrap();
    assert!(shares(&mut w, t));
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.try_start(&folder, Some(chat)).unwrap();
    assert!(!shares(&mut w, t));
}

/// Changes to the notes while chats start: no chat gets one that is gone, or misses one.
#[test]
fn a_chat_that_starts_during_a_change_gets_the_newest_notes() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    for i in 0..12 {
        let save = Request::SaveNote { folder: folder.clone(), text: format!("Old {i}."), replaces: None };
        let Ok(Reply::NoteSaved { note }) = w.ask(save) else { panic!("not saved") };
        let start =
            w.s.send(Request::Start {
                folder: folder.clone(),
                chat: None,
                model: None,
                effort: None,
                mode: Mode::Ask,
                main: false,
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(i));
        w.ask(Request::RemoveNote { folder: folder.clone(), note, status: NoteStatus::InUse }).unwrap();
        let save = Request::SaveNote { folder: folder.clone(), text: format!("New {i}."), replaces: None };
        w.ask(save).unwrap();
        let t = w.find("start", |m| match m {
            Message::Answer { id, result: Ok(Reply::Started { thread, .. }) } if *id == start => {
                Some(*thread)
            }
            _ => None,
        });
        let told = before(&mut w, t);
        assert!(told.contains(&format!("New {i}.")) && !told.contains("Old"), "{told}");
        w.close(t);
    }
}

/// Nobody noticed what such a chat read, so it counts as having read from outside.
#[test]
fn a_chat_that_once_ran_without_the_notes_is_not_trusted_with_them() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    // The first time it does run with them, and ends as it should.
    let t = w.try_start(&folder, None).unwrap();
    w.turn(t, "hello");
    w.close(t);
    let chat = w.chats()[0].chat;
    let t = w.try_start(&folder, Some(chat)).unwrap();
    w.close(t);
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    let (memory, away) = (p.home.join("memory"), p.home.join("away"));
    std::fs::rename(&memory, &away).unwrap();
    std::fs::write(&memory, "in the way").unwrap();

    let mut e = p.engine();
    let mut w = p.window();
    let t = w.try_start(&folder, Some(chat)).unwrap();
    w.event(t, "notice", |e| {
        matches!(e, Event::Notice { text } if text.contains("no part in the project's notes")).then_some(())
    });
    assert!(!w.turn(t, "args").contains("proven-memory"));
    w.find("trouble", |m| match m {
        Message::State(s) => s.trouble.as_ref().filter(|t| t.contains("do not share notes")).map(drop),
        _ => None,
    });
    w.close(t);
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    std::fs::remove_file(&memory).unwrap();
    std::fs::rename(&away, &memory).unwrap();

    let _e = p.engine();
    let mut w = p.window();
    let old = w.try_start(&folder, Some(chat)).unwrap();
    // It is given its saved text first.
    w.event(old, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    w.text(old);
    assert!(remember(&mut w, old, "x").contains("only after the person approves it"));
    let new = w.try_start(&folder, None).unwrap();
    assert!(remember(&mut w, new, "y").contains("Saved as note 2. Other"));
}

#[test]
fn a_record_that_could_not_be_removed_is_not_forgotten() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.turn(t, "hello");
    w.close(t);
    let chat = w.chats()[0].chat;
    // The history no longer knows the chat, as after a first try that could not remove the record.
    w.ask(Request::DeleteChat { chat }).unwrap();
    let record = p.home.join(format!("record/{t}.jsonl"));
    std::fs::write(&record, "{}\n").unwrap();
    std::fs::write(p.home.join(format!("record/{chat}.deleting")), format!("[{t}]")).unwrap();
    assert!(w.ask(Request::DeleteChat { chat }).unwrap_err().contains("no longer exists"));
    assert!(!record.exists());
}

/// Without its history the numbers of chats start again, so an old record can name a new chat.
#[test]
fn deleting_a_chat_leaves_the_record_of_an_older_one_with_the_same_number() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let old = w.try_start(&folder, None).unwrap();
    w.turn(old, "hello");
    let number = w.chats()[0].chat;
    w.close(old);
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    std::fs::remove_dir_all(p.home.join("history")).unwrap();

    let _e = p.engine();
    let mut w = p.window();
    let new = w.try_start(&folder, None).unwrap();
    w.turn(new, "hello");
    w.close(new);
    assert_eq!(w.chats()[0].chat, number);
    w.ask(Request::DeleteChat { chat: number }).unwrap();
    let record = |t: u64| p.home.join(format!("record/{t}.jsonl"));
    assert!(record(old).exists() && !record(new).exists());
}

/// A problem stays in sight until it is gone, and what was missed is made up for.
#[test]
fn a_transcript_that_cannot_be_kept_is_reported_until_it_is() {
    let p = Place::new();
    let projects = p.root.join("claude/projects/x");
    std::fs::create_dir_all(&projects).unwrap();
    std::fs::write(projects.join(format!("{SESSION}.jsonl")), "{}\n").unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let kept = p.home.join("history/transcripts");
    let _ = std::fs::remove_dir_all(&kept);
    std::fs::write(&kept, "in the way").unwrap();
    w.turn(t, &format!("load {SESSION}"));
    let trouble = |m: &Message| match m {
        Message::State(s) => Some(s.trouble.clone()),
        _ => None,
    };
    w.find("trouble", |m| trouble(m).flatten());
    // Long enough for it to be tried again at least once.
    std::thread::sleep(Duration::from_secs(2));
    let mut late = p.window();
    assert!(late.state().trouble.is_some());
    std::fs::remove_file(&kept).unwrap();
    late.find("end of the trouble", |m| trouble(m).filter(Option::is_none));
    let chat = late.chats()[0].chat;
    assert!(kept.join(format!("{chat}/{SESSION}.jsonl")).exists());
    late.close(t);
}

#[test]
fn a_deletion_that_was_interrupted_is_finished_and_no_other_is() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let (kept, gone) = (w.try_start(&folder, None).unwrap(), w.try_start(&folder, None).unwrap());
    w.turn(kept, "keep this");
    w.turn(gone, "delete this");
    w.close(kept);
    w.close(gone);
    let chat = |w: &mut Window, t: &str| w.chats().iter().find(|c| c.title == t).unwrap().chat;
    let (kept_chat, gone_chat) = (chat(&mut w, "keep this"), chat(&mut w, "delete this"));
    let record = p.home.join("record");
    let copy = std::fs::read(record.join(format!("{gone}.jsonl"))).unwrap();
    w.ask(Request::DeleteChat { chat: gone_chat }).unwrap();
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    // As if it was killed after the chat went and before the record did, and for the other chat before
    // either went.
    std::fs::write(record.join(format!("{gone}.jsonl")), copy).unwrap();
    std::fs::write(record.join(format!("{gone_chat}.deleting")), format!("[{gone}]")).unwrap();
    std::fs::write(record.join(format!("{kept_chat}.deleting")), format!("[{kept}]")).unwrap();
    let _e = p.engine();
    let until = Instant::now() + PATIENCE;
    while std::fs::read_dir(&record).unwrap().count() > 1 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(record.join(format!("{kept}.jsonl")).exists());
}

/// The history is a help, not a condition: work goes on without it.
#[test]
fn work_goes_on_when_chats_cannot_be_saved() {
    let p = Place::new();
    std::fs::create_dir_all(&p.home).unwrap();
    std::fs::write(p.home.join("history"), "in the way").unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.event(t, "notice", |e| {
        matches!(e, Event::Notice { text } if text.contains("not being saved")).then_some(())
    });
    assert_eq!(w.turn(t, "hello"), "echo hello");
    assert!(w.ask(Request::Chats { most: 9, skip: 0 }).is_err());
    let trouble = w.find("trouble", |m| match m {
        Message::State(s) => s.trouble.clone(),
        _ => None,
    });
    assert!(trouble.contains("not being saved") || trouble.contains("not available"), "{trouble}");
    w.close(t);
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
    w.ask(Request::Allow { thread: t, card, then: None }).unwrap();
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
    talk(&format!(r#"{{"version":{},"later":"addition"}}"#, proven_link::VERSION));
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
    let mut second = Engine(Command::new(ENGINE).env("PROVEN_HOME", &p.home).spawn().unwrap()) /* leaves at once */;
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

/// Pictures that the person pasted go with the chat that has them. Nothing else does.
#[test]
fn deleting_a_chat_deletes_its_pasted_pictures() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let ours = p.home.join(proven_link::PICTURES);
    std::fs::create_dir_all(ours.join("7")).unwrap();
    let files = ["1.png", "2.png", "7/3.png", "4.txt", "../5.png"].map(|f| ours.join(f));
    files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
    let t = w.try_start(&folder, None).unwrap();
    let named = |i: usize| format!("@\"{}\"", files[i].display());
    w.turn(t, &format!("look\n\n{}\n{}\n{}\n{}", named(0), named(2), named(3), named(4)));
    w.close(t);
    let chat = w.chats()[0].chat;
    w.ask(Request::DeleteChat { chat }).unwrap();
    assert_eq!(files.map(|f| f.exists()), [false, true, true, true, true]);
}

/// Also when nobody was asked, so that it can still be looked at later.
#[test]
fn what_claude_changed_is_saved_with_the_chat() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    w.say(t, "edit /work/a b.rs");
    let change = w.event(t, "change", |e| match e {
        Event::Changed { change, .. } => Some(change.clone()),
        _ => None,
    });
    assert_eq!(change, "+1 -1 /work/a b.rs\n@@ -1,1 +1,1 @@\n-old\n+new");
    w.say(t, "helper /work/b.rs");
    let helped = w.event(t, "change", |e| match e {
        Event::Changed { call, change } => Some((call.clone(), change.clone())),
        _ => None,
    });
    assert!(helped.0 == "h2" && helped.1.ends_with("\n-old\n+h2"), "only the one that worked: {helped:?}");
    w.close(t);
    let chat = w.chats()[0].chat;
    let Ok(Reply::Entries(all)) = w.ask(Request::Entries { chat, before: None, most: 9 }) else {
        panic!("no answer")
    };
    assert_eq!((all[1].kind, &all[1].text), (proven_link::Kind::Changed, &change));
}

/// Another program may have the picture open. A folder in its place cannot be deleted as a file either.
#[test]
fn a_pasted_picture_that_is_in_use_is_deleted_later() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let t = w.start(&p);
    let picture = p.home.join(proven_link::PICTURES).join("1.png");
    std::fs::create_dir_all(&picture).unwrap();
    w.turn(t, &format!("@\"{}\"", picture.display()));
    w.close(t);
    let chat = w.chats()[0].chat;
    let Ok(Reply::Deleted { left }) = w.ask(Request::DeleteChat { chat }) else { panic!("no answer") };
    assert!(left.iter().any(|l| l.contains("1.png")), "{left:?}");
    e.0.kill().unwrap();
    e.0.wait().unwrap();
    std::fs::remove_dir(&picture).unwrap();
    std::fs::write(&picture, "x").unwrap();
    let _e = p.engine();
    let until = Instant::now() + PATIENCE;
    while picture.exists() {
        assert!(Instant::now() < until, "it is still there");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The next message from another chat, once `claude` has replied to it.
fn passed(w: &mut Window, thread: u64) -> (u64, String) {
    let message = w.event(thread, "message from another chat", |e| match e {
        Event::Passed { from, text } => Some((*from, text.clone())),
        _ => None,
    });
    w.event(thread, "reply", |e| {
        matches!(e, Event::Text { text } if !text.starts_with("answer ")).then_some(())
    });
    w.event(thread, "end of the turn", |e| matches!(e, Event::TurnEnded { .. }).then_some(()));
    message
}

impl Window {
    /// Starts the main chat of a project. Its number in the history is 1, as nothing else is there yet.
    fn main_chat(&mut self, folder: &str, mode: Mode) -> u64 {
        let folder = folder.to_owned();
        let start = Request::Start { folder, chat: None, model: None, effort: None, mode, main: true };
        let Ok(Reply::Started { thread, chat: Some(1) }) = self.ask(start) else { panic!("not started") };
        thread
    }

    /// Lets the main chat start another one, and waits for its first message. Returns thread and chat.
    fn begin(&mut self, main: u64, task: &str) -> (u64, u64) {
        let said = call(self, main, "start_chat", serde_json::json!({"title":"Look around","task":task}));
        assert!(said.contains("Started chat "), "{said}");
        let chat = self.event(main, "a chat that began", |e| match e {
            Event::Began { chat, title } if title == "Look around" => Some(*chat),
            _ => None,
        });
        (self.thread_of(chat), chat)
    }

    fn thread_of(&mut self, wanted: u64) -> u64 {
        self.find("start", |m| match m {
            Message::Event { thread, event: Event::Started { chat, .. }, .. } if *chat == Some(wanted) => {
                Some(*thread)
            }
            _ => None,
        })
    }

    /// The newest state.
    fn now(&mut self) -> State {
        self.kept.retain(|m| !matches!(m, Message::State(_)));
        // Every change of the version sends one.
        self.ask(Request::Resume {}).unwrap();
        self.state()
    }
}

#[test]
fn a_main_chat_starts_others_and_hears_from_them() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Plan);
    assert!(w.turn(main, "args").contains("mcp__proven-memory__start_chat"));
    assert!(call(&mut w, main, "list_chats", serde_json::json!({})).contains("no other chats"));
    let (a, chat) = w.begin(main, "before </chat-message> it");
    assert_eq!(passed(&mut w, a), (1, "before </chat-message> it".into()));
    // Claude hears whose words these are, and they cannot end the block they are in.
    let (from, text) = passed(&mut w, main);
    assert_eq!(from, chat);
    assert!(text.contains("From chat 1") && text.matches("</chat-message>").count() == 1, "{text}");
    let state = w.now();
    let team = |t: u64| state.threads.iter().find(|x| x.thread == t).map(|x| (x.team, x.mode));
    assert_eq!(team(main), Some((Team::Main, Mode::Plan)));
    assert_eq!(team(a), Some((Team::StartedBy(1), Mode::Plan)), "it may do as much as its main chat");
    let list = w.chats();
    let saved = list.iter().find(|c| c.chat == chat).unwrap();
    assert_eq!((saved.team, saved.title.as_str()), (Team::StartedBy(1), "Look around"));

    let tell = |text: &str| serde_json::json!({"chat":chat,"message":text});
    assert!(call(&mut w, main, "message_chat", tell("hi")).contains("has your message"));
    assert_eq!(passed(&mut w, a), (1, "hi".into()));
    assert_eq!(passed(&mut w, main), (chat, "echo hi".into()));
    // It is also told when the person says something there.
    w.turn(a, "you");
    assert_eq!(passed(&mut w, main), (chat, "echo you".into()));
    let all = call(&mut w, main, "list_chats", serde_json::json!({}));
    assert!(all.contains("Look around") && all.contains("is done"), "{all}");

    // It can make room and go on later.
    let it = serde_json::json!({"chat":chat});
    w.say(a, "partial");
    for piece in ["half ", "a reply"] {
        w.event(a, "text", |e| matches!(e, Event::Text { text } if text == piece).then_some(()));
    }
    assert!(call(&mut w, main, "end_chat", it.clone()).contains("not done yet"));
    w.turn(a, "x");
    passed(&mut w, main);
    assert!(call(&mut w, main, "end_chat", it).contains("has ended"));
    w.ended(a);
    assert!(call(&mut w, main, "message_chat", tell("still there?")).contains("goes on now"));
    let again = w.thread_of(chat);
    assert_eq!(passed(&mut w, again), (1, "still there?".into()));
    let entries = match w.ask(Request::Entries { chat: 1, before: None, most: 100 }) {
        Ok(Reply::Entries(e)) => e,
        r => panic!("{r:?}"),
    };
    let has = |kind, text: &str| entries.iter().any(|e| e.kind == kind && e.text == text);
    assert!(has(proven_link::Kind::Began, &format!("{chat}\nLook around")));
    assert!(has(proven_link::Kind::Passed, &format!("{chat}\necho hi")));
}

#[test]
fn only_a_main_chat_starts_and_ends_others() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let other = w.try_start(&folder, None).unwrap();
    w.turn(other, "hello");
    let start = serde_json::json!({"title":"x","task":"y"});
    let (started, _) = w.begin(main, "hi");
    passed(&mut w, started);
    passed(&mut w, main);
    for t in [other, started] {
        assert!(!w.turn(t, "args").contains("start_chat"));
        assert!(call(&mut w, t, "start_chat", start.clone()).contains("no such tool"));
    }
    // A chat outside of projects takes no part, and no chat writes to itself.
    assert!(call(&mut w, other, "list_chats", serde_json::json!({})).contains("no such tool"));
    for chat in [1, 2, 99] {
        let tell = serde_json::json!({"chat":chat,"message":"x"});
        assert!(call(&mut w, main, "message_chat", tell).contains("No chat that you can write to"), "{chat}");
        let end = serde_json::json!({"chat":chat});
        assert!(call(&mut w, main, "end_chat", end).contains("No chat with this number"), "{chat}");
    }
    for bad in [r#"{"title":"","task":"x"}"#, r#"{"title":"x"}"#, "7"] {
        let said = call(&mut w, main, "start_chat", serde_json::from_str(bad).unwrap());
        assert!(said.contains("missing"), "{said}");
    }
}

#[test]
fn chats_of_all_projects_write_to_each_other() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let there = Place { project: p.root.join("there"), root: p.root.clone(), home: p.home.clone() };
    std::fs::create_dir_all(&there.project).unwrap();
    let elsewhere = w.trust(&there);
    std::mem::forget(there);
    let main = w.main_chat(&folder, Mode::Plan);
    let (a, a_chat) = w.begin(main, "hi");
    let (b, b_chat) = w.begin(main, "ho");
    for t in [a, b, main, main] {
        passed(&mut w, t);
    }
    let start = Request::Start {
        folder: elsewhere.clone(),
        chat: None,
        model: None,
        effort: None,
        mode: Mode::Edits,
        main: true,
    };
    let Ok(Reply::Started { thread: far, chat: Some(far_chat) }) = w.ask(start) else {
        panic!("not started")
    };
    w.turn(far, "before");

    // Each sees the others, and where they are.
    let seen = call(&mut w, a, "list_chats", serde_json::json!({}));
    for part in
        [", your main chat: is", &format!("Chat {b_chat}, "), ", started by chat 1: is", "in the project"]
    {
        assert!(seen.contains(part), "{part}: {seen}");
    }
    assert!(!seen.contains(&format!("Chat {a_chat},")), "{seen}");
    passed(&mut w, main);
    let tell = |chat: u64, text: &str| serde_json::json!({"chat":chat,"message":text});
    assert!(call(&mut w, a, "message_chat", tell(b_chat, "to b")).contains("has your message"));
    assert_eq!(passed(&mut w, b), (a_chat, "to b".into()));
    call(&mut w, a, "message_chat", tell(far_chat, "before to far"));
    assert_eq!(passed(&mut w, far), (a_chat, "before to far".into()));
    call(&mut w, far, "message_chat", tell(b_chat, "back"));
    assert_eq!(passed(&mut w, b), (far_chat, "back".into()));
    // Only the main chat that started a chat decides how much it may do.
    let modes = |w: &mut Window| w.now().threads.iter().map(|t| (t.thread, t.mode)).collect::<Vec<_>>();
    assert!(modes(&mut w).contains(&(far, Mode::Edits)));
    assert!(modes(&mut w).contains(&(b, Mode::Plan)));

    // A title that was written after reading the web does not go round the mark.
    let list = |w: &mut Window, t: u64| call(w, t, "list_chats", serde_json::json!({}));
    assert!(!list(&mut w, far).contains("may be from the web"));
    // Chats that it started may still report to it, and it answers those as well.
    w.say(main, "fetch");
    w.event(main, "fetched", |e| matches!(e, Event::Text { text } if text == "fetched").then_some(()));
    let seen = list(&mut w, far);
    assert_eq!(seen.matches(", (its title may be from the web), started by chat 1").count(), 2, "{seen}");
    assert!(!list(&mut w, main).contains("may be from the web"), "its own");
    // Nor for a chat that nothing has happened in yet.
    let start = Request::Start {
        folder: elsewhere,
        chat: None,
        model: None,
        effort: None,
        mode: Mode::Ask,
        main: true,
    };
    let Ok(Reply::Started { thread: new, .. }) = w.ask(start) else { panic!("not started") };
    let seen = list(&mut w, new);
    assert_eq!(seen.matches(", (its title may be from the web), started by chat 1").count(), 2, "{seen}");

    // The mark crosses to the other project, and stays there.
    w.turn(a, "fetch");
    call(&mut w, a, "message_chat", tell(far_chat, "news"));
    while passed(&mut w, far).1 != "news" {}
    assert!(remember(&mut w, far, "From the web.").contains("only after the person approves"));
    assert!(remember(&mut w, b, "Still clean.").contains("Other chats"));

    // One that has ended gets nothing, except from its main chat.
    w.close(b);
    assert!(call(&mut w, a, "message_chat", tell(b_chat, "x")).contains("No chat that you can write to"));
    assert!(call(&mut w, far, "end_chat", serde_json::json!({"chat":a_chat})).contains("No chat with this"));
}

#[test]
fn what_a_chat_read_on_the_web_marks_the_chats_it_writes_to() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let (b_thread, b) = w.begin(main, "hello");
    passed(&mut w, b_thread);
    passed(&mut w, main);
    for t in [main, b_thread] {
        assert!(remember(&mut w, t, &format!("Clean {t}.")).contains("Other chats"));
    }
    w.begin(main, "fetch");
    // It has also heard from the clean one, which said something when it saved its note.
    while passed(&mut w, main).1 != "fetched" {}
    assert!(remember(&mut w, main, "From the web.").contains("only after the person approves"));
    // The other chat has not heard from the main chat since.
    assert!(remember(&mut w, b_thread, "Still clean.").contains("Other chats"));
    call(&mut w, main, "message_chat", serde_json::json!({"chat":b,"message":"and you?"}));
    assert_eq!(passed(&mut w, b_thread).1, "and you?");
    assert!(remember(&mut w, b_thread, "Second hand.").contains("only after the person approves"));
}

#[test]
fn chats_that_only_talk_to_each_other_come_to_an_end() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let (a, _) = w.begin(main, "loop 2");
    let enough = |e: &Event| matches!(e, Event::Held {}).then_some(());
    let refused = |e: &Event| matches!(e, Event::Text { text } if text.contains("50 messages")).then_some(());
    w.event(main, "end of the loop", |e| enough(e).or_else(|| refused(e)));
    std::thread::sleep(Duration::from_millis(300));
    w.now();
    let count = |w: &Window| {
        let one = |m: &&Message| matches!(m, Message::Event { event: Event::Passed { .. }, .. });
        w.kept.iter().filter(one).count()
    };
    assert_eq!(count(&w), 50);
    // The person says something, and it goes on, for as long again.
    w.turn(a, "loop 2");
    w.event(main, "end of the loop", |e| enough(e).or_else(|| refused(e)));
    std::thread::sleep(Duration::from_millis(300));
    w.now();
    assert_eq!(count(&w), 100);
}

#[test]
fn a_chat_goes_on_with_no_more_than_the_person_chose_for_it() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Edits);
    let (a, chat) = w.begin(main, "args");
    passed(&mut w, a);
    assert!(passed(&mut w, main).1.contains("--permission-mode=acceptEdits"));
    let again = |w: &mut Window, thread: u64| {
        w.close(thread);
        call(w, main, "message_chat", serde_json::json!({"chat":chat,"message":"args"}));
        let thread = w.thread_of(chat);
        (thread, passed(w, main).1)
    };
    w.ask(Request::SetMode { thread: a, mode: Mode::Plan }).unwrap();
    let (b, args) = again(&mut w, a);
    assert!(args.contains("--permission-mode=plan"), "{args}");
    // Nor more than the main chat may.
    w.ask(Request::SetMode { thread: b, mode: Mode::Edits }).unwrap();
    w.ask(Request::SetMode { thread: main, mode: Mode::Ask }).unwrap();
    let (c, args) = again(&mut w, b);
    assert!(args.contains("--permission-mode=default"), "{args}");

    // The same when it still runs. Only the person can let it do more again.
    let mode = |w: &mut Window, t: u64| w.now().threads.iter().find(|x| x.thread == t).map(|x| x.mode);
    w.ask(Request::SetMode { thread: main, mode: Mode::Plan }).unwrap();
    w.event(main, "mode", |e| matches!(e, Event::Mode { mode: Mode::Plan }).then_some(()));
    assert_eq!(mode(&mut w, c), Some(Mode::Ask));
    let tell = serde_json::json!({"chat":chat,"message":"hi"});
    call(&mut w, main, "message_chat", tell.clone());
    passed(&mut w, main);
    assert_eq!(mode(&mut w, c), Some(Mode::Plan));
    w.ask(Request::SetMode { thread: main, mode: Mode::Edits }).unwrap();
    w.event(main, "mode", |e| matches!(e, Event::Mode { mode: Mode::Edits }).then_some(()));
    call(&mut w, main, "message_chat", tell.clone());
    passed(&mut w, main);
    assert_eq!(mode(&mut w, c), Some(Mode::Plan));
    // Nor out of a plan that Claude began by itself.
    w.ask(Request::SetMode { thread: c, mode: Mode::Ask }).unwrap();
    w.turn(c, "mode plan");
    passed(&mut w, main);
    call(&mut w, main, "message_chat", tell);
    passed(&mut w, main);
    assert_eq!(mode(&mut w, c), Some(Mode::Plan));

    // What the person chooses while it does not run counts too.
    w.close(c);
    w.ask(Request::KeepMode { chat, mode: Mode::Ask }).unwrap();
    call(&mut w, main, "message_chat", serde_json::json!({"chat":chat,"message":"args"}));
    let args = passed(&mut w, main).1;
    assert!(args.contains("--permission-mode=default"), "{args}");
    // If the main chat was quicker, the running chat changes.
    let d = w.thread_of(chat);
    w.ask(Request::KeepMode { chat, mode: Mode::Plan }).unwrap();
    w.event(d, "mode", |e| matches!(e, Event::Mode { mode: Mode::Plan }).then_some(()));
}

#[test]
fn a_main_chat_hears_all_of_a_reply_and_nothing_of_a_turn_the_person_stopped() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let (a, chat) = w.begin(main, "hi");
    passed(&mut w, main);
    passed(&mut w, a);
    let half = |w: &mut Window| {
        w.say(a, "partial");
        w.event(a, "text", |e| matches!(e, Event::Text { text } if text == "a reply").then_some(()));
    };
    // A message arrives while it writes.
    half(&mut w);
    call(&mut w, main, "message_chat", serde_json::json!({"chat":chat,"message":"more"}));
    assert_eq!(passed(&mut w, main).1, "half a replyecho more");
    // Otherwise the end of this turn would be taken for the end of the next one.
    passed(&mut w, a);
    // The person stops it and says something at once. Only the turn after that counts.
    half(&mut w);
    w.ask(Request::Interrupt { thread: a }).unwrap();
    w.turn(a, "ends the stopped turn");
    let all = call(&mut w, main, "list_chats", serde_json::json!({}));
    assert!(all.contains("was stopped by the person"), "{all}");
    w.turn(a, "next");
    assert_eq!(passed(&mut w, main).1, "echo next");
}

#[test]
fn a_main_chat_hears_later_what_it_missed_but_not_what_the_person_stopped() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let (a, chat) = w.begin(main, "hi");
    passed(&mut w, main);
    passed(&mut w, a);
    // It ended by itself.
    w.say(a, "fail");
    assert!(passed(&mut w, main).1.contains("ended before it was done"));
    call(&mut w, main, "message_chat", serde_json::json!({"chat":chat,"message":"partial"}));
    let b = w.thread_of(chat);
    w.event(b, "text", |e| matches!(e, Event::Text { text } if text == "a reply").then_some(()));
    w.ask(Request::End { thread: b }).unwrap();
    w.ended(b);
    call(&mut w, main, "message_chat", serde_json::json!({"chat":chat,"message":"back"}));
    let c = w.thread_of(chat);
    passed(&mut w, c);
    assert_eq!(passed(&mut w, main), (chat, "echo back".into()), "nothing about what the person ended");
    w.close(main);
    w.turn(c, "older");
    w.turn(c, "newer");
    let again = w.try_start(&folder, Some(1)).unwrap();
    let (from, all) = passed(&mut w, again);
    assert_eq!(from, chat);
    assert!(all.starts_with("echo older\n") && all.ends_with("\necho newer"), "{all}");
}

#[test]
fn a_reply_that_waits_keeps_the_background_process_until_its_main_chat_is_deleted() {
    let p = Place::new();
    let _e = p.engine();
    let mut w = p.window();
    let folder = w.trust(&p);
    let main = w.main_chat(&folder, Mode::Ask);
    let (a, _) = w.begin(main, "hi");
    passed(&mut w, main);
    passed(&mut w, a);
    w.close(main);
    w.turn(a, "later");
    assert_eq!(w.ask(Request::Quit {}), Err(proven_link::UNHEARD.into()), "said before that it runs");
    w.close(a);
    assert_eq!(w.ask(Request::Quit {}), Err(proven_link::UNHEARD.into()));
    w.ask(Request::DeleteChat { chat: 1 }).unwrap();
    w.ask(Request::Quit {}).unwrap();
}

#[test]
fn what_claude_finishes_adds_to_the_picture_of_the_day() {
    let p = Place::new();
    let mut e = p.engine();
    let mut w = p.window();
    let first = w.state().picture.unwrap();
    assert_eq!(first.day.layers, 0);
    let t = w.start(&p);
    let painted = |m: &Message| match m {
        Message::Event { event: Event::Painted { picture }, .. } => Some(*picture),
        _ => None,
    };
    // Only words, a step that failed, and a message to another chat.
    w.turn(t, "hello");
    w.turn(t, "tool");
    w.turn(t, "called");
    w.turn(t, "edit a.rs");
    let one = w.find("picture", painted);
    assert_eq!((one.day.layers, one.seed), (1, first.seed), "the turns before did not count");
    // The second one is said while Claude works on the first, and gets a turn of its own.
    w.say(t, "edit a.rs");
    w.say(t, "edit b.rs");
    for layers in [2, 3] {
        assert_eq!(w.find("picture", painted).day.layers, layers);
    }
    for _ in 0..proven_link::LAYERS {
        w.turn(t, "edit a.rs");
    }
    let n = (0..proven_link::LAYERS).map(|_| w.find("picture", painted).day.layers).max();
    assert_eq!(n, Some(proven_link::LAYERS), "it is full");
    let days = match w.ask(Request::Pictures {}) {
        Ok(Reply::Pictures(d)) => d,
        r => panic!("{r:?}"),
    };
    assert_eq!(days.iter().map(|d| u32::from(d.layers)).max(), Some(u32::from(proven_link::LAYERS)));
    // The record is about what was done, and the picture is not part of that.
    assert!(!format!("{:?}", p.record(t)).contains("painted"));

    e.0.kill().unwrap();
    e.0.wait().unwrap();
    let _e = p.engine();
    let mut w = p.window();
    assert_eq!(w.state().picture.unwrap().seed, first.seed);
    assert_eq!(w.ask(Request::Pictures {}), Ok(Reply::Pictures(days)));
}

#[test]
fn pictures_that_cannot_be_read_are_left_alone() {
    let p = Place::new();
    std::fs::create_dir_all(&p.home).unwrap();
    std::fs::write(p.home.join("pictures.json"), "{").unwrap();
    let _e = p.engine();
    let mut w = p.window();
    let s = w.state();
    assert!(s.picture.is_none() && s.trouble.unwrap().contains("pictures"));
    let t = w.start(&p);
    w.turn(t, "edit a.rs");
    assert_eq!(std::fs::read_to_string(p.home.join("pictures.json")).unwrap(), "{");
}

/// An app that is opened on a Mac does not know where the person's programs are, but their shell does.
#[cfg(unix)]
#[test]
fn the_shell_says_what_it_sets_up() {
    use proven_link::shell::environment;
    let p = Place::new();
    let say = |text: &str| {
        let shell = p.root.join("it's a shell");
        // Written by another program, because Linux does not start a file that is open for writing.
        let write = "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\" && chmod 755 \"$0\"";
        assert!(Command::new("sh").arg("-c").arg(write).arg(&shell).arg(text).status().unwrap().success());
        environment(&shell, Path::new(ENGINE), Duration::from_secs(5))
    };
    let get = |all: &[(std::ffi::OsString, std::ffi::OsString)], k: &str| {
        all.iter().find(|(name, _)| name == k).map(|(_, v)| v.to_str().unwrap().to_owned())
    };
    // It prints something first, and leaves something running that keeps its output open.
    let found =
        say("echo Hello; sleep 30 & export TOLD='two\nlines=1' PATH=\"/mine:$PATH\"; shift 2; eval \"$1\"");
    assert_eq!(get(&found, "TOLD").unwrap(), "two\nlines=1");
    assert!(get(&found, "PATH").unwrap().starts_with("/mine:"));
    for own in ["PROVEN_TELLS", "PROVEN_MARK", "PWD"] {
        assert_eq!(get(&found, own), None);
    }
    // The real ones that are here. A Mac has all of them but fish.
    for shell in ["sh", "bash", "zsh", "tcsh", "csh", "fish"].map(|s| Path::new("/bin").join(s)) {
        if shell.exists() {
            let found = environment(&shell, Path::new(ENGINE), Duration::from_secs(10));
            assert!(get(&found, "PATH").is_some(), "{}", shell.display());
        }
    }
    // One that fails, and one that waits for the person, which is not left behind.
    assert_eq!(say("exit 1"), []);
    let begun = Instant::now();
    assert_eq!(say(&format!("echo $$ > '{}'; sleep 60", p.root.join("pid").display())), []);
    assert!(begun.elapsed() < Duration::from_secs(20));
    let pid = std::fs::read_to_string(p.root.join("pid")).unwrap().trim().parse().unwrap();
    goes(pid, "the shell");
}
