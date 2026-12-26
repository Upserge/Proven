//! The harness against the real `claude` program, with a stand-in for the model service.
//! Runs when `CLAUDE_BIN` names the program: `CLAUDE_BIN=/path/claude cargo test --test real -- --ignored`.
use proven_core::project::{self, Action, Event, StartPermit};
use proven_harness::session::{Options, Session, Update};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

fn permit() -> StartPermit {
    let (p, _) = project::step(project::new(1, 0), Event::TrustFolder);
    match project::step(p, Event::StartThread).1 {
        Action::Start(s) => s,
        _ => panic!("no permit"),
    }
}

fn next(rx: &Receiver<Update>) -> Update {
    let u = rx.recv_timeout(Duration::from_secs(60)).expect("no update in time");
    println!("{u:?}");
    if matches!(u, Update::Complaint(_)) {
        next(rx)
    } else {
        u
    }
}

/// Read until the reply ends. Cards are answered with `allow`.
fn turn(s: &Session, rx: &Receiver<Update>, allow: bool) -> (u32, String, String, bool) {
    let (mut cards, mut text) = (0, String::new());
    loop {
        match next(rx) {
            Update::Card { card, tool, details, .. } => {
                assert_eq!(tool, "Write");
                assert!(details.contains("hello.txt"));
                cards += 1;
                assert!(if allow { s.allow(card) } else { s.deny(card, "The person said no.") });
            }
            Update::Text(t) => text.push_str(&t),
            Update::TurnEnded { session, ok, .. } => return (cards, text, session, ok),
            Update::Ended { code } => panic!("claude ended early: {code:?}"),
            _ => {}
        }
    }
}

fn start(program: &Path, folder: &Path, resume: Option<String>) -> (Session, Receiver<Update>) {
    let (tx, rx) = channel();
    let o = Options {
        program: program.into(),
        folder: folder.into(),
        path: std::env::var_os("PATH").unwrap(),
        resume,
        extra: vec![],
    };
    let s = Session::start(permit(), &o, tx).unwrap();
    assert_eq!(next(&rx), Update::Ready);
    (s, rx)
}

#[test]
#[ignore = "needs CLAUDE_BIN"]
fn full_conversation() {
    let program = PathBuf::from(std::env::var_os("CLAUDE_BIN").expect("set CLAUDE_BIN"));
    let root = std::env::temp_dir().join(format!("proven-real-{}", std::process::id()));
    let (home, work) = (root.join("home"), root.join("work with space"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let api = testkit::Api::start();
    // This file holds one test, so changing the environment here affects nothing else. A real
    // account can never be used: the key, the address and the home folder are all replaced.
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_uppercase();
        if n.starts_with("ANTHROPIC") || n.starts_with("CLAUDE") || n.contains("PROXY") {
            std::env::remove_var(&k);
        }
    }
    std::env::set_var("HOME", &home);
    std::env::set_var("USERPROFILE", &home);
    std::env::set_var("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{}", api.port));
    std::env::set_var("ANTHROPIC_API_KEY", "dummy-not-real");
    std::env::set_var("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");

    let file = work.join("hello.txt");
    let write = format!("DO {}", serde_json::json!({ "write": file }));
    let (s, rx) = start(&program, &work, None);

    s.say(&write);
    let (cards, _, _, _) = turn(&s, &rx, false);
    assert!(cards == 1 && !file.exists(), "a denied write must not happen");

    s.say(&write);
    let (cards, _, id, ok) = turn(&s, &rx, true);
    assert!(cards == 1 && ok && file.exists(), "an allowed write must happen");

    s.say(r#"DO {"slow": true}"#);
    while !matches!(next(&rx), Update::Text(t) if t.contains("tick")) {}
    let t = Instant::now();
    s.stop();
    turn(&s, &rx, false);
    assert!(t.elapsed() < Duration::from_secs(5), "stop took {:?}", t.elapsed());

    s.close();
    while !matches!(next(&rx), Update::Ended { .. }) {}

    let (s, rx) = start(&program, &work, Some(id.clone()));
    s.say("DO {}");
    let (_, text, resumed, ok) = turn(&s, &rx, false);
    assert!(ok && text == "ok");
    assert_eq!(resumed, id, "the same session continues");
    s.close();
    while !matches!(next(&rx), Update::Ended { .. }) {}
    let _ = std::fs::remove_dir_all(&root);
}
