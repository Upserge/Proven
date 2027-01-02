//! The whole harness against a program that behaves like `claude` and misbehaves on demand.
use proven_core::modes::Mode;
use proven_core::project::{self, Action, Event, StartPermit};
use proven_harness::session::{First, Options, Session, Tool, Tools, Update};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

fn permit() -> StartPermit {
    let (p, _) = project::step(project::new(1, 0), Event::TrustFolder);
    match project::step(p, Event::StartThread).1 {
        Action::Start(s) => s,
        _ => panic!("no permit"),
    }
}

fn settings() -> PathBuf {
    std::env::temp_dir().join(format!("proven-settings-{}.json", std::process::id()))
}

struct Run {
    s: Session,
    rx: Receiver<Update>,
}

impl Run {
    fn new() -> Self {
        Self::with(None)
    }
    fn with(tools: Option<std::sync::Arc<Tools>>) -> Self {
        Self::start(tools, std::env::temp_dir(), Mode::Ask)
    }
    /// In this folder, `claude` misbehaves as the names of the files in it say.
    fn start(tools: Option<std::sync::Arc<Tools>>, folder: PathBuf, mode: Mode) -> Self {
        let (tx, rx) = channel();
        let o = Options {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake-claude")),
            folder,
            path: std::env::var_os("PATH").unwrap(),
            resume: None,
            extra: vec![],
            mode: First::chosen(mode).unwrap(),
            settings: settings(),
            tools,
        };
        let r = Self { s: Session::start(permit(), o, tx).unwrap(), rx };
        assert_eq!(r.next(), Update::Ready);
        r
    }
    fn next(&self) -> Update {
        self.rx.recv_timeout(Duration::from_secs(20)).expect("no update in time")
    }
    fn card(&self) -> (u64, String) {
        match self.next() {
            Update::Card { card, details, .. } => (card, details),
            u => panic!("expected a card, got {u:?}"),
        }
    }
    fn text(&self) -> String {
        let Update::Text(t) = self.next() else { panic!("expected text") };
        assert!(matches!(self.next(), Update::TurnEnded { ok: true, .. }));
        t
    }
    /// What claude was allowed to do, by its own account.
    fn allowed(&self) -> String {
        self.s.say("allowed");
        self.text()
    }
}

#[test]
fn allow_sends_back_exactly_what_the_card_showed() {
    let r = Run::new();
    r.s.say("ask rm -rf build");
    let (card, details) = r.card();
    assert!(details.contains("rm -rf build"));
    assert!(r.s.allow(card));
    assert!(r.text().contains("\"behavior\":\"allow\""));
    assert!(
        r.allowed().contains(r#"{\"a\":2,\"b\":1,\"command\":\"rm -rf build\"}"#)
            || r.allowed().contains("rm -rf build")
    );
}

#[test]
fn only_our_own_tools_are_carried() {
    let config = std::env::temp_dir().join(format!("proven-tools-{}.json", std::process::id()));
    let list = vec![Tool { name: "note", description: "d", input: serde_json::json!({"type":"object"}) }];
    let tools = Tools::new("proven-memory", list, config.clone());
    assert!(tools.has("mcp__proven-memory__note"));
    for other in ["note", "mcp__proven-memory__other", "mcp__proven-memory-2__note", "mcp__x__note"] {
        assert!(!tools.has(other), "{other}");
    }
    let r = Run::with(Some(std::sync::Arc::new(tools)));
    let serve = |message: &str| r.s.say(&format!("serve {message}"));
    serve(r#"{"method":"initialize","params":{"protocolVersion":"2025-11-25"},"jsonrpc":"2.0","id":0}"#);
    let answer = r.text();
    assert!(answer.contains(r#""protocolVersion":"2025-11-25""#) && answer.contains(r#""id":0"#), "{answer}");
    serve(r#"{"method":"tools/list","jsonrpc":"2.0","id":1}"#);
    assert!(r.text().contains(r#""name":"note""#));
    serve(r#"{"method":"notifications/initialized","jsonrpc":"2.0"}"#);
    r.text();
    serve(r#"{"method":"tools/call","params":{"name":"other"},"jsonrpc":"2.0","id":2}"#);
    assert!(r.text().contains("no such tool"));
    serve(r#"{"method":"brand/new","jsonrpc":"2.0","id":3}"#);
    assert_eq!(r.next(), Update::Unknown("brand/new".into()));
    assert!(r.text().contains("Method not found"));

    serve(r#"{"method":"tools/call","params":{"name":"note","arguments":{"a":1}},"jsonrpc":"2.0","id":4}"#);
    let Update::Asked { ask, tool: "note", input } = r.next() else { panic!("expected a call") };
    assert_eq!(input, serde_json::json!({"a":1}));
    assert!(!r.s.reply(ask + 1, "x", false));
    assert!(r.s.reply(ask, "done", false) && !r.s.reply(ask, "again", false));
    let answer = r.text();
    assert!(answer.contains(r#""text":"done""#) && answer.contains(r#""id":4"#), "{answer}");
    // None of this counts as being allowed to do anything.
    assert_eq!(r.allowed(), "allowed []");
    let _ = std::fs::remove_file(config);

    // Without tools of our own, nothing is carried.
    let r = Run::new();
    r.s.say(r#"serve {"method":"tools/list","jsonrpc":"2.0","id":1}"#);
    assert_eq!(r.next(), Update::Unknown("mcp_message".into()));
    assert!(r.text().contains("does not support"));
}

/// A folder with one file of this name.
fn folder(name: &str) -> PathBuf {
    let at = std::env::temp_dir().join(format!("proven-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&at).unwrap();
    std::fs::write(at.join(name), "").unwrap();
    at
}

#[test]
fn claude_runs_in_the_mode_the_person_chose() {
    for (mode, name) in [(Mode::Plan, "plan"), (Mode::Ask, "default"), (Mode::Edits, "acceptEdits")] {
        let r = Run::start(None, folder("old-mode"), mode);
        r.s.say("args");
        let args = r.text();
        assert!(
            args.contains(&format!("--permission-mode={name}")) && args.contains("--settings="),
            "{args}"
        );
        assert_eq!(std::fs::read_to_string(settings()).unwrap(), r#"{"useAutoModeDuringPlan":false}"#);
        // What it said before it heard of the change does not count, even if that mode was a looser one.
        for next in [Mode::Edits, Mode::Plan, Mode::Ask] {
            assert!(r.s.set_mode(next));
            while r.next() != Update::Mode(next) {}
            assert_eq!(r.next(), Update::Mode(next));
        }
    }
}

#[test]
fn a_looser_mode_than_chosen_ends_claude() {
    let ends = |r: Run, what: &str| {
        let wrong = loop {
            match r.next() {
                Update::WrongMode(m) => break m,
                Update::Ended { .. } => panic!("ended without saying why"),
                _ => {}
            }
        };
        assert_eq!(wrong, what);
        while !matches!(r.next(), Update::Ended { .. }) {}
    };
    for (chosen, own) in [
        (Mode::Ask, "acceptEdits"),
        (Mode::Plan, "default"),
        (Mode::Plan, "acceptEdits"),
        (Mode::Edits, "auto"),
        (Mode::Edits, "bypassPermissions"),
        (Mode::Edits, "dontAsk"),
        (Mode::Edits, "new\u{202e}"),
    ] {
        let r = Run::start(None, std::env::temp_dir(), chosen);
        r.s.say(&format!("mode {own}"));
        ends(r, &own.replace('\u{202e}', "<U+202E>"));
    }
    // A stricter one is fine, and so is coming back from it.
    let r = Run::start(None, std::env::temp_dir(), Mode::Edits);
    for (own, mode) in [("plan", Mode::Plan), ("default", Mode::Ask), ("acceptEdits", Mode::Edits)] {
        r.s.say(&format!("mode {own}"));
        assert_eq!(r.next(), Update::Mode(mode));
        r.text();
    }
    // One that will not change may still be in the looser mode.
    let r = Run::start(None, folder("keep-mode"), Mode::Edits);
    assert!(r.s.set_mode(Mode::Ask));
    ends(r, "unknown");
}

#[test]
fn a_plan_begins_in_the_mode_the_person_picks() {
    for (then, name) in [(None, "default"), (Some(Mode::Edits), "acceptEdits"), (Some(Mode::Plan), "plan")] {
        let r = Run::start(None, std::env::temp_dir(), Mode::Plan);
        r.s.say("plan 1. a\u{202e}b\n2. c");
        let Update::Card { card, details, plan: true, .. } = r.next() else { panic!("expected a plan") };
        // What it asked for besides, and will not get, is not shown either.
        assert_eq!(details, "1. a<U+202E>b\n2. c");
        assert!(match then {
            None => r.s.allow(card),
            Some(m) => r.s.allow_plan(card, m),
        });
        // The mode first, so that nothing happens in the one from before the plan.
        assert!(matches!(r.next(), Update::Mode(_)));
        assert!(matches!(r.next(), Update::Mode(_)));
        let answer = r.text();
        assert!(answer.contains(r#""behavior":"allow""#) && !answer.contains("run anything"), "{answer}");
        r.s.say("load s1");
        let loaded = std::iter::repeat_with(|| r.next()).find(|u| matches!(u, Update::Loaded { .. }));
        assert!(matches!(loaded, Some(Update::Loaded { mode, .. }) if mode == name));
    }
    // A plan that was refused changes nothing.
    let r = Run::start(None, std::env::temp_dir(), Mode::Plan);
    r.s.say("plan x");
    let (card, _) = r.card();
    assert!(r.s.deny(card, "no") && !r.s.allow_plan(card, Mode::Edits));
    r.text();
    r.s.say("load s1");
    assert_eq!(r.next(), Update::Mode(Mode::Plan));
}

#[test]
fn deny_is_not_allow() {
    let r = Run::new();
    r.s.say("ask x");
    let (card, _) = r.card();
    assert!(r.s.deny(card, "no"));
    assert!(r.text().contains("\"behavior\":\"deny\""));
    assert!(!r.s.allow(card), "a denied card cannot be allowed later");
    assert_eq!(r.allowed(), "allowed []");
}

#[test]
fn one_click_works_once() {
    let r = Run::new();
    r.s.say("ask x");
    let (card, _) = r.card();
    assert!(r.s.allow(card));
    assert!(!r.s.allow(card));
}

#[test]
fn cards_are_answered_separately() {
    let r = Run::new();
    r.s.say("two");
    let ((first, _), (second, _)) = (r.card(), r.card());
    assert!(r.s.deny(first, "no"));
    assert!(r.s.allow(second));
    assert!(r.text().contains("answer r1") && r.text().contains("answer r2"));
    let a = r.allowed();
    assert!(a.contains("second") && !a.contains("first"));
}

#[test]
fn cancelled_request_cannot_be_allowed() {
    let r = Run::new();
    r.s.say("cancel");
    let (card, _) = r.card();
    assert_eq!(r.next(), Update::CardGone { card });
    assert!(!r.s.allow(card));
    assert_eq!(r.allowed(), "allowed []");
}

#[test]
fn a_click_on_the_old_text_does_not_allow_the_new_text() {
    let r = Run::new();
    r.s.say("swap");
    let (old, details) = r.card();
    assert!(details.contains("safe"));
    assert_eq!(r.next(), Update::CardGone { card: old });
    let (new, details) = r.card();
    assert!(details.contains("dangerous") && new != old);
    assert!(!r.s.allow(old));
    assert_eq!(r.allowed(), "allowed []");
}

#[test]
fn unknown_requests_get_an_error_and_never_a_card() {
    let r = Run::new();
    r.s.say("odd");
    assert_eq!(r.next(), Update::Unknown("brand_new".into()));
    assert_eq!(r.next(), Update::Unknown("can_use_tool".into()));
    assert!(r.text().contains("\"subtype\":\"error\""));
    assert!(r.text().contains("\"subtype\":\"error\""));
    assert_eq!(r.allowed(), "allowed []");
}

#[test]
fn junk_does_not_end_the_session() {
    let r = Run::new();
    r.s.say("junk");
    let mut unknown = 0;
    loop {
        match r.next() {
            Update::Unknown(_) => unknown += 1,
            Update::Text(t) => break assert_eq!(t, "survived"),
            u => panic!("{u:?}"),
        }
    }
    assert_eq!(unknown, 5);
}

#[test]
fn a_crash_closes_every_card() {
    let r = Run::new();
    r.s.say("crash");
    let (card, _) = r.card();
    assert_eq!(r.next(), Update::CardGone { card });
    assert_eq!(r.next(), Update::Ended { code: Some(3) });
    assert!(!r.s.allow(card));
}

#[test]
fn closing_ends_the_program_cleanly() {
    let r = Run::new();
    r.s.close();
    assert_eq!(r.next(), Update::Ended { code: Some(0) });
}

#[test]
fn a_closed_chat_answers_what_was_said_before() {
    let r = Run::new();
    // The second is not read yet when the first has its answer.
    r.s.say("hello");
    r.s.say("ask rm -rf build");
    r.s.close();
    let _ = r.text();
    assert!(r.text().contains(r#""behavior":"deny""#));
    assert_eq!(r.next(), Update::Ended { code: Some(0) });
}

#[test]
fn a_closed_chat_ends_when_a_hook_held_back_what_was_said() {
    let r = Run::new();
    r.s.say("held");
    r.s.close();
    while !matches!(r.next(), Update::Ended { code: Some(0) }) {}
}

#[test]
fn a_closed_chat_finishes_its_work_in_the_background() {
    let r = Run::new();
    r.s.say(r#"helped TodoWrite {}"#);
    assert_eq!(r.text(), "begun");
    r.s.close();
    assert!(r.text().contains("answer before-u1"));
    assert_eq!(r.next(), Update::Ended { code: Some(0) });
}

#[test]
fn a_closed_chat_finishes_its_answer_but_nobody_is_asked() {
    let r = Run::new();
    r.s.say("ask rm -rf build");
    let (card, _) = r.card();
    r.s.close();
    assert!(!r.s.allow(card) && !r.s.say("more"));
    let _ = r.text();
    assert_eq!(r.next(), Update::Ended { code: Some(0) });
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| !s.contains(") Z "))
}
#[cfg(windows)]
fn alive(pid: &str) -> bool {
    let o = std::process::Command::new("tasklist")
        .args(["/NH", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).contains(pid)
}

fn child_goes_away(kind: &str, end: impl FnOnce(Run)) {
    let r = Run::new();
    r.s.say(kind);
    let pid = r.text().trim_start_matches("child ").to_string();
    assert!(alive(&pid));
    end(r);
    let until = Instant::now() + Duration::from_secs(10);
    while alive(&pid) {
        assert!(Instant::now() < until, "a program started by claude was left running");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn nothing_is_left_running_after_a_forced_end() {
    child_goes_away("child", drop);
    child_goes_away("child-holding", drop);
}

#[test]
fn nothing_is_left_running_after_a_clean_end() {
    for kind in ["child", "child-holding"] {
        child_goes_away(kind, |r| {
            r.s.close();
            assert_eq!(r.next(), Update::Ended { code: Some(0) });
        });
    }
}

#[test]
fn errors_from_claude_arrive_safe_to_show_and_before_the_end() {
    let r = Run::new();
    r.s.say("fail");
    assert_eq!(r.next(), Update::Complaint("bad<U+001B>[2J".into()));
    assert_eq!(r.next(), Update::Complaint("last".into()));
    assert_eq!(r.next(), Update::Ended { code: Some(0) });
}

/// An npm `claude.cmd` runs `node` by name. The project must not be able to supply that program.
#[test]
fn a_project_cannot_supply_what_claude_runs() {
    let d = std::env::temp_dir().join(format!("proven-helper-{}", std::process::id()));
    let (tools, project) = (d.join("tools"), d.join("project"));
    std::fs::create_dir_all(&tools).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let (name, claude, helper, bad) = if cfg!(windows) {
        ("claude.cmd", "@echo x> \"%~dp0started\"\r\n@helper\r\n", "helper.cmd", "@echo x> \"%~dp0ran\"\r\n")
    } else {
        ("claude", "#!/bin/sh\necho x > \"${0%/*}/started\"\nhelper\n", "helper", "#!/bin/sh\necho x > ran\n")
    };
    let program = tools.join(name);
    for (file, text) in [(&program, claude), (&project.join(helper), bad)] {
        #[cfg(windows)]
        std::fs::write(file, text).unwrap();
        // Written by another program. Linux refuses to start a file that is still open for writing,
        // and a program that another test starts at this moment would hold a file opened here.
        #[cfg(unix)]
        {
            let write = "printf %s \"$1\" > \"$0\" && chmod 755 \"$0\"";
            assert!(std::process::Command::new("sh")
                .arg("-c")
                .arg(write)
                .arg(file)
                .arg(text)
                .status()
                .unwrap()
                .success());
        }
    }
    // Shows that the trap works: on Windows it does catch a program started the ordinary way.
    if cfg!(windows) {
        let mut plain = std::process::Command::new(&program);
        let _ = plain.current_dir(&project).env_remove("NoDefaultCurrentDirectoryInExePath").status();
        std::fs::remove_file(project.join("ran")).expect("the trap did not work");
        std::fs::remove_file(tools.join("started")).unwrap();
    }
    let (tx, rx) = channel();
    let old = std::env::var_os("PATH").unwrap();
    let path =
        std::env::join_paths(std::iter::once(PathBuf::from(".")).chain(std::env::split_paths(&old))).unwrap();
    let o = || Options {
        program: program.clone(),
        folder: project.clone(),
        path: path.clone(),
        resume: None,
        extra: vec![],
        tools: None,
        mode: First::chosen(Mode::Ask).unwrap(),
        settings: settings(),
    };
    // On Linux, a program that another test is just starting holds the new file open for a moment.
    let until = Instant::now() + Duration::from_secs(10);
    let _s = loop {
        match Session::start(permit(), o(), tx.clone()) {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            s => break s.unwrap(),
        }
    };
    while !matches!(rx.recv_timeout(Duration::from_secs(20)).expect("no end"), Update::Ended { .. }) {}
    assert!(tools.join("started").exists());
    assert!(!project.join("ran").exists());
    std::fs::remove_dir_all(&d).unwrap();
}

/// What `claude` hears when it is about to use this tool.
fn hears(r: &Run, tool: &str, input: &serde_json::Value) -> &'static str {
    r.s.say(&format!("use {tool} {input}"));
    let answer = r.text();
    for (decision, word) in [("ask", "ask"), ("deny", "deny")] {
        if answer.contains(&format!(r#""permissionDecision":"{decision}""#)) {
            return word;
        }
    }
    assert!(answer.contains(r#""response":{}"#) && answer.contains(r#""subtype":"success""#), "{answer}");
    "go on"
}

#[test]
fn every_tool_is_decided_before_it_runs() {
    let at = folder("guarded").canonicalize().unwrap();
    let at = proven_harness::locate::folder(&at).unwrap();
    for (mode, edit) in [(Mode::Plan, "ask"), (Mode::Ask, "ask"), (Mode::Edits, "go on")] {
        let r = Run::start(None, at.clone(), mode);
        for (tool, input, want) in [
            ("Read", serde_json::json!({"file_path":at.join("guarded")}), "go on"),
            ("Write", serde_json::json!({"file_path":at.join("new.txt"),"content":"x"}), edit),
            ("Write", serde_json::json!({"file_path":at.join("../new.txt"),"content":"x"}), "ask"),
            ("Bash", serde_json::json!({"command":"cargo test"}), "ask"),
            ("SomethingNew", serde_json::json!({}), "ask"),
        ] {
            assert_eq!(hears(&r, tool, &input), want, "{mode:?} {tool} {input}");
        }
        r.s.say("odd-use");
        assert!(matches!(r.next(), Update::Unknown(_)));
        assert!(r.text().contains(r#""permissionDecision":"deny""#));
    }
    // The newest choice counts.
    let r = Run::start(None, at.clone(), Mode::Edits);
    assert!(r.s.set_mode(Mode::Ask));
    while r.next() != Update::Mode(Mode::Ask) {}
    while r.next() != Update::Mode(Mode::Ask) {}
    assert_eq!(hears(&r, "Write", &serde_json::json!({"file_path":at.join("new.txt")})), "ask");
}

#[test]
fn a_tool_that_nobody_let_through_ends_claude() {
    let ends = |r: Run, tool: &str| {
        assert_eq!(r.next(), Update::Unasked(tool.into()));
        while !matches!(r.next(), Update::Ended { .. }) {}
    };
    // It said nothing at all, or it was told to ask and did not.
    let r = Run::new();
    r.s.say("finish u1");
    ends(r, "");
    let r = Run::new();
    assert_eq!(hears(&r, "Bash", &serde_json::json!({"command":"cargo test"})), "ask");
    r.s.say("finish u1");
    ends(r, "Bash");

    // With the person's answer it may run, once.
    let r = Run::new();
    assert_eq!(hears(&r, "Bash", &serde_json::json!({"command":"cargo test"})), "ask");
    r.s.say("ask-use cargo test");
    let (card, _) = r.card();
    assert!(r.s.allow(card));
    r.text();
    r.s.say("finish u1");
    while !matches!(r.next(), Update::TurnEnded { .. }) {}
    r.s.say("finish u1");
    ends(r, "Bash");
}
