//! Reopening and deleting with the real `claude`, and a stand-in for the model service.
//! `CLAUDE_BIN=/path/claude cargo test -p proven-history --test real -- --ignored`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use proven_core::project::{self, Action, Event as Ask, StartPermit};
use proven_harness::session::{First, Options, Session, Update};
use proven_history::{ChatId, Claude, Event, History, Reopen};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::Duration;

fn permit() -> StartPermit {
    let (p, _) = project::step(project::new(1, 0), Ask::TrustFolder);
    match project::step(p, Ask::StartThread).1 {
        Action::Start(s) => s,
        _ => panic!("no permit"),
    }
}

fn files(p: &Path) -> Vec<PathBuf> {
    let Ok(d) = std::fs::read_dir(p) else { return vec![p.to_path_buf()] };
    d.flat_map(|e| files(&e.unwrap().path())).collect()
}

fn holding(p: &Path, needle: &str) -> Vec<PathBuf> {
    let has = |f: &PathBuf| std::fs::read(f).unwrap().windows(needle.len()).any(|w| w == needle.as_bytes());
    files(p).into_iter().filter(has).collect()
}

/// One message in a new `claude`, saved the way the app does it. Returns the session, if it worked.
fn talk(
    h: &mut History,
    thread: u64,
    chat: Option<ChatId>,
    resume: Option<String>,
    say: &str,
) -> (ChatId, Option<String>) {
    let (tx, rx) = channel();
    let folder = PathBuf::from(std::env::var_os("TEST_WORK").unwrap());
    let o = Options {
        program: std::env::var_os("CLAUDE_BIN").unwrap().into(),
        folder: folder.clone(),
        path: std::env::var_os("PATH").unwrap(),
        resume,
        extra: vec![],
        mode: First::chosen(proven_core::modes::Mode::Ask).unwrap(),
        settings: std::env::temp_dir().join(format!("proven-settings-{}.json", std::process::id())),
        tools: None,
    };
    let chat = h.begin(thread, chat, &folder).unwrap();
    let s = Session::start(permit(), o, tx).unwrap();
    s.say(say);
    h.record(thread, Event::Said(say)).unwrap();
    let mut session = None;
    loop {
        let u = rx.recv_timeout(Duration::from_secs(60)).expect("no update in time");
        println!("{u:?}");
        match u {
            Update::Loaded { session: id, version, .. } => {
                h.record(thread, Event::Loaded { session: &id, version: &version }).unwrap();
                session = Some(id);
            }
            Update::Text(t) => h.record(thread, Event::Reply(&t)).unwrap(),
            Update::TurnEnded { .. } => {
                h.record(thread, Event::TurnEnded).unwrap();
                s.close();
            }
            Update::Ended { .. } => {
                h.record(thread, Event::Ended).unwrap();
                return (chat, session);
            }
            _ => {}
        }
    }
}

#[test]
#[ignore = "needs CLAUDE_BIN"]
fn reopen_after_cleanup_and_delete() {
    let root = std::env::temp_dir().join(format!("proven-history-real-{}", std::process::id()));
    let (home, work) = (root.join("home"), root.join("work with space"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(root.join("tmp")).unwrap();
    let api = testkit::Api::start();
    // This file holds one test, so changing the environment here affects nothing else. A real
    // account can never be used: the key, the address and the home folder are all replaced.
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_uppercase();
        if (n.starts_with("ANTHROPIC") || n.starts_with("CLAUDE") || n.contains("PROXY")) && n != "CLAUDE_BIN"
        {
            std::env::remove_var(&k);
        }
    }
    std::env::set_var("HOME", &home);
    std::env::set_var("USERPROFILE", &home);
    std::env::set_var("CLAUDE_CODE_TMPDIR", root.join("tmp"));
    std::env::set_var("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{}", api.port));
    std::env::set_var("ANTHROPIC_API_KEY", "dummy-not-real");
    std::env::set_var("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    std::env::set_var("TEST_WORK", &work);

    let claude = Claude::usual(|k| std::env::var_os(k)).unwrap();
    let projects = claude.home.join("projects");
    let mut h = History::open(&root.join("history"), claude).unwrap();

    let (chat, first) = talk(&mut h, 1, None, None, "remember xylophone");
    let id = first.unwrap();
    assert_eq!(h.reopen(chat, &work).unwrap(), Reopen::Resume(id.clone()));

    // What claude does after 30 days.
    std::fs::remove_dir_all(&projects).unwrap();
    let (_, gone) = talk(&mut h, 2, Some(chat), Some(id.clone()), "by its ID");
    assert_ne!(gone.as_ref(), Some(&id), "claude can no longer resume by ID");

    for (thread, say) in [(3, "marimba"), (4, "vibraphone")] {
        // The second time it can be either: older versions go back to writing in their own folder.
        let Reopen::Resume(file) = h.reopen(chat, &work).unwrap() else { panic!("no copy") };
        assert!(thread == 4 || file.ends_with(".jsonl"));
        let (_, again) = talk(&mut h, thread, Some(chat), Some(file), say);
        assert_eq!(again.as_ref(), Some(&id), "the same session continues");
    }
    let copy = root.join(format!("history/transcripts/{}/{id}.jsonl", chat.0));
    for word in ["xylophone", "marimba", "vibraphone"] {
        assert!(holding(&copy, word).len() == 1, "{word} is missing from the copy");
    }
    assert_eq!(h.search("vibraphone", 9).unwrap()[0].chat.id, chat);

    let d = h.delete(chat).unwrap();
    assert_eq!((d.threads, d.left), (vec![1, 2, 3, 4], vec![]));
    for word in ["xylophone", "marimba", "vibraphone"] {
        assert_eq!(holding(&root, word), Vec::<PathBuf>::new(), "{word} is still somewhere");
    }
    drop(h);
    let _ = std::fs::remove_dir_all(&root);
}
