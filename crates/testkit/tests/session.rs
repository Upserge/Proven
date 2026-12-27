//! The whole harness against a program that behaves like `claude` and misbehaves on demand.
use proven_core::project::{self, Action, Event, StartPermit};
use proven_harness::session::{Options, Session, Update};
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

struct Run {
    s: Session,
    rx: Receiver<Update>,
}

impl Run {
    fn new() -> Self {
        let (tx, rx) = channel();
        let o = Options {
            program: PathBuf::from(env!("CARGO_BIN_EXE_fake-claude")),
            folder: std::env::temp_dir(),
            path: std::env::var_os("PATH").unwrap(),
            resume: None,
            extra: vec![],
        };
        let r = Self { s: Session::start(permit(), &o, tx).unwrap(), rx };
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
    let o = Options { program, folder: project.clone(), path, resume: None, extra: vec![] };
    let _s = Session::start(permit(), &o, tx).unwrap();
    while !matches!(rx.recv_timeout(Duration::from_secs(20)).expect("no end"), Update::Ended { .. }) {}
    assert!(tools.join("started").exists());
    assert!(!project.join("ran").exists());
    std::fs::remove_dir_all(&d).unwrap();
}
