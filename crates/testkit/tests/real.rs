//! The harness against the real `claude` program, with a stand-in for the model service.
//! Runs when `CLAUDE_BIN` names the program: `CLAUDE_BIN=/path/claude cargo test --test real -- --ignored`.
use proven_core::modes;
use proven_core::project::{self, Action, Event, StartPermit};
use proven_harness::session::{First, Options, Session, Update};
use proven_link::{Message, Mode, Reply, Request};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// Read once, because `full_conversation` takes it out of the environment.
static PROGRAM: LazyLock<String> = LazyLock::new(|| std::env::var("CLAUDE_BIN").expect("set CLAUDE_BIN"));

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
                assert!(tool == "Write" || tool == "Edit" || tool == "Bash");
                assert!(details.contains(if tool == "Bash" { "made.txt" } else { "hello.txt" }));
                cards += 1;
                assert!(if allow { s.allow(card) } else { s.deny(card, "The person said no.") });
            }
            Update::Text(t) => text.push_str(&t),
            Update::Changed { change, .. } => text.push_str(&change),
            Update::TurnEnded { session, ok, .. } => return (cards, text, session, ok),
            Update::Ended { code } => panic!("claude ended early: {code:?}"),
            _ => {}
        }
    }
}

fn start(
    program: &Path,
    folder: &Path,
    resume: Option<String>,
    mode: modes::Mode,
) -> (Session, Receiver<Update>) {
    let (tx, rx) = channel();
    let o = Options {
        program: program.into(),
        folder: folder.into(),
        path: std::env::var_os("PATH").unwrap(),
        resume,
        extra: vec![],
        mode: First::chosen(mode).unwrap(),
        settings: std::env::temp_dir().join(format!("proven-settings-{}.json", std::process::id())),
        tools: None,
    };
    let s = Session::start(permit(), o, tx).unwrap();
    assert_eq!(next(&rx), Update::Ready);
    (s, rx)
}

/// Eight by eight red dots.
const PICTURE: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x08\x00\x00\x00\x08\x08\x02\x00\x00\x00\x4b\x6d\x29\xdc\x00\x00\x00\x11\x49\x44\x41\x54\x78\x9c\x63\x38\x61\x60\x80\x15\x31\x0c\x2d\x09\x00\x10\x7b\x4a\x01\xfa\xd9\xb5\x19\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

#[test]
#[ignore = "needs CLAUDE_BIN"]
fn full_conversation() {
    let program = PathBuf::from(&*PROGRAM);
    let root = std::env::temp_dir().join(format!("proven-real-{}", std::process::id()));
    let (home, work) = (root.join("home"), root.join("work with space"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    // `claude` asks about every file in a folder with a shortened name, such as `RUNNER~1`.
    let work = work.canonicalize().unwrap().into_os_string().into_string().unwrap();
    let work = PathBuf::from(work.strip_prefix(r"\\?\").unwrap_or(&work));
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

    // The person once let `claude` do all this without asking. In this app it still has to ask.
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(
        home.join(".claude/settings.json"),
        r#"{"permissions":{"allow":["Bash","Edit","Write","WebFetch","Skill"]},"disableAllHooks":true}"#,
    )
    .unwrap();

    let file = work.join("hello.txt");
    let write = format!("DO {}", serde_json::json!({ "write": file }));
    let (s, rx) = start(&program, &work, None, modes::Mode::Ask);

    s.say(&write);
    let (cards, _, _, _) = turn(&s, &rx, false);
    assert!(cards == 1 && !file.exists(), "a denied write must not happen");

    s.say(&write);
    let (cards, text, id, ok) = turn(&s, &rx, true);
    assert!(cards == 1 && ok && file.exists(), "an allowed write must happen");
    let change = format!("+1 -0 {}\n@@ -0,0 +1,1 @@\n+hi", file.display());
    assert!(text.starts_with(&change), "{text}");
    s.say(&format!(
        "DO {}",
        serde_json::json!({ "call": ["Edit", {"file_path":file,"old_string":"hi","new_string":"ho"}] })
    ));
    let (_, text, _, _) = turn(&s, &rx, true);
    assert!(text.contains("hello.txt\n@@ -1,1 +1,1 @@\n-hi\n+ho"), "{text}");

    // Looking around is not asked about, and whatever else a command does is. So it is in a helper agent.
    let bash = |command: &str| serde_json::json!({ "call": ["Bash", {"command":command,"description":"x"}] });
    let agent = |order: Value| {
        serde_json::json!({ "call": ["Agent", {"description":"d","prompt":format!("DO {order}"),
            "subagent_type":"general-purpose","run_in_background":false}] })
    };
    for (order, asks) in [
        (serde_json::json!({ "call": ["Read", {"file_path":file}] }), 0),
        (bash("ls"), 0),
        (bash("cat hello.txt | head -5"), 0),
        (bash("touch made.txt"), 1),
        (agent(bash("ls")), 0),
        (agent(bash("touch made.txt")), 1),
    ] {
        s.say(&format!("DO {order}"));
        let (cards, _, _, ok) = turn(&s, &rx, false);
        assert!(cards == asks && ok && !work.join("made.txt").exists(), "{order}: {cards} questions");
    }

    // Files outside the folder that the person names go with the message, pictures as pictures.
    let (words, picture) = (root.join("some words.txt"), root.join("a picture.png"));
    std::fs::write(&words, "marmalade").unwrap();
    std::fs::write(&picture, PICTURE).unwrap();
    let ask = r#"DO {"pictures": true}"#;
    s.say(&format!("{ask}\n\n@\"{}\"\n@\"{}\"", words.display(), picture.display()));
    let (cards, text, _, _) = turn(&s, &rx, false);
    assert_eq!((cards, text.as_str()), (0, "1"));
    s.say(r#"DO {"find": "marmalade"}"#);
    assert_eq!(turn(&s, &rx, false).1, "found");

    // After every turn the app knows how full the conversation is, and the effort can change in between.
    // The stand-in counts 10 tokens and then 5. Newer versions guess for themselves.
    let context = |u| matches!(u, Update::Context { used, most } if used >= 15 && most >= 200_000);
    while !context(next(&rx)) {}
    assert!(s.set_effort("low"));
    while !matches!(next(&rx), Update::Effort(e) if e == "low") {}

    s.say(r#"DO {"slow": true}"#);
    while !matches!(next(&rx), Update::Text(t) if t.contains("tick")) {}
    let t = Instant::now();
    s.stop();
    turn(&s, &rx, false);
    assert!(t.elapsed() < Duration::from_secs(5), "stop took {:?}", t.elapsed());

    s.close();
    while !matches!(next(&rx), Update::Ended { .. }) {}

    let (s, rx) = start(&program, &work, Some(id.clone()), modes::Mode::Ask);
    s.say("DO {}");
    let (_, text, resumed, ok) = turn(&s, &rx, false);
    assert!(ok && text == "ok");
    assert_eq!(resumed, id, "the same session continues");
    s.close();
    while !matches!(next(&rx), Update::Ended { .. }) {}
    modes_work(&program, &work);
    let _ = std::fs::remove_dir_all(&root);
}

/// Reads until a card or the end of the turn, and until `claude` is in this mode.
fn until(rx: &Receiver<Update>, mode: modes::Mode) -> Option<(u64, String, bool)> {
    let mut now = false;
    loop {
        match next(rx) {
            Update::Mode(m) => now = m == mode,
            Update::Card { card, tool, plan, .. } if now => return Some((card, tool, plan)),
            Update::TurnEnded { .. } if now => return None,
            Update::Ended { .. } | Update::Card { .. } | Update::TurnEnded { .. } => {
                panic!("not in {mode:?}")
            }
            _ => {}
        }
    }
}

fn modes_work(program: &Path, work: &Path) {
    use modes::Mode;
    // The folder wants to choose the mode itself.
    std::fs::create_dir_all(work.join(".claude")).unwrap();
    std::fs::write(work.join(".claude/settings.json"), r#"{"permissions":{"defaultMode":"acceptEdits"}}"#)
        .unwrap();
    let write = |name: &str| format!("DO {}", serde_json::json!({ "write": work.join(name) }));
    let call = |tool: &str, input: Value| format!("DO {}", serde_json::json!({ "call": [tool, input] }));
    let command = call("Bash", serde_json::json!({"command":"node -e 1","description":"x"}));
    let (s, rx) = start(program, work, None, Mode::Ask);
    s.say(&write("asked.txt"));
    let (card, ..) = until(&rx, Mode::Ask).expect("it must ask, whatever the folder says");
    s.deny(card, "no");
    turn(&s, &rx, false);

    s.set_mode(Mode::Edits);
    s.say(&write("edited.txt"));
    assert_eq!(until(&rx, Mode::Edits), None, "edits in the folder are not asked about");
    assert!(work.join("edited.txt").exists());
    for risky in [write("../outside.txt"), write(".claude/settings.local.json"), command.clone()] {
        s.say(&risky);
        let (card, ..) = until(&rx, Mode::Edits).expect("this must ask");
        s.deny(card, "no");
        turn(&s, &rx, false);
    }

    s.set_mode(Mode::Plan);
    // A command is asked about, and not left to a check at the model service.
    for risky in [write("planned.txt"), command] {
        s.say(&risky);
        let (card, ..) = until(&rx, Mode::Plan).expect("this must ask");
        s.deny(card, "no");
        turn(&s, &rx, false);
    }
    // The mode before the plan was a looser one, and must not come back.
    s.say(&call("ExitPlanMode", serde_json::json!({})));
    let (card, _, plan) = until(&rx, Mode::Plan).expect("a plan must be approved");
    assert!(plan && s.allow_plan(card, Mode::Ask));
    turn(&s, &rx, false);
    s.say(&write("later.txt"));
    let (card, ..) = until(&rx, Mode::Ask).expect("it must ask after the plan");
    s.deny(card, "no");
    turn(&s, &rx, false);
    // A closed chat still finishes what it was doing, with the tools that need nobody.
    s.set_mode(Mode::Edits);
    let late = serde_json::json!({ "write": work.join("helped.txt"), "late": true });
    let helper = serde_json::json!({"description":"x","prompt":format!("DO {late}"),
        "subagent_type":"general-purpose","run_in_background":true});
    s.say(&call("Agent", helper));
    turn(&s, &rx, false);
    s.say(&write("last.txt"));
    s.close();
    while !matches!(next(&rx), Update::Ended { .. }) {}
    assert!(work.join("last.txt").exists() && work.join("helped.txt").exists());
}

fn ask(s: &proven_link::Sender, r: &mut proven_link::Receiver, what: Request) -> Reply {
    let id = s.send(what).unwrap();
    loop {
        if let Some(Message::Answer { id: i, result }) = r.receive().unwrap() {
            if i == id {
                return result.unwrap();
            }
        }
    }
}

/// Says something to a thread of the background process and returns what `claude` answers.
fn talk(s: &proven_link::Sender, r: &mut proven_link::Receiver, thread: u64, text: &str) -> String {
    s.send(Request::Say { thread, text: text.into() }).unwrap();
    let mut reply = String::new();
    loop {
        match r.receive().unwrap().unwrap() {
            Message::Event { thread: t, event, .. } if t == thread => {
                println!("{event:?}");
                match event {
                    proven_link::Event::Text { text } => reply.push_str(&text),
                    proven_link::Event::ToolDone { result, .. } => reply.push_str(&result),
                    proven_link::Event::Card(c) => panic!("nothing here should need asking: {c:?}"),
                    proven_link::Event::TurnEnded { .. } => return reply,
                    proven_link::Event::Ended { code } => panic!("claude ended early: {code:?}"),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// Ended even if the test fails, so that nothing is left running.
struct Engine(std::process::Child);
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Two chats share a note through the real `claude`, and one of them goes on after it was closed.
#[test]
#[ignore = "needs CLAUDE_BIN"]
fn chats_share_notes_and_go_on_later() {
    let program = PROGRAM.clone();
    let root = std::env::temp_dir().join(format!("proven-real-engine-{}", std::process::id()));
    let (home, work, app) = (root.join("home"), root.join("work with space"), root.join("app data"));
    for f in [&home, &work, &app] {
        std::fs::create_dir_all(f).unwrap();
    }
    let api = testkit::Api::start();
    // Only what is needed, so a real account can never be used.
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_test-engine"));
    let mut terminal = std::process::Command::new(&program);
    for c in [&mut c, &mut terminal] {
        c.env_clear();
        for k in
            ["PATH", "SystemRoot", "SystemDrive", "ComSpec", "PATHEXT", "TEMP", "TMP", "TMPDIR", "windir"]
        {
            if let Some(v) = std::env::var_os(k) {
                c.env(k, v);
            }
        }
        c.env("HOME", &home).env("USERPROFILE", &home).env("PROVEN_HOME", &app);
        c.env("APPDATA", home.join("roaming")).env("LOCALAPPDATA", home.join("local"));
        c.env("ANTHROPIC_BASE_URL", format!("http://127.0.0.1:{}", api.port));
        c.env("ANTHROPIC_API_KEY", "dummy-not-real").env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    }
    let _engine = Engine(c.stdin(std::process::Stdio::null()).spawn().unwrap());
    let until = Instant::now() + Duration::from_secs(30);
    let (s, mut r) = loop {
        match proven_link::connect(&app) {
            Ok((s, r, _)) => break (s, r),
            Err(e) => assert!(Instant::now() < until, "{e}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let look = Request::Look { folder: work.to_str().unwrap().into(), program: Some(program) };
    let Reply::Look(l) = ask(&s, &mut r, look) else { panic!("no look") };
    let folder = l.folder.clone();
    ask(&s, &mut r, Request::Trust { folder: l.folder, seen: l.seen });
    let start = |r: &mut _, chat| {
        let what = Request::Start {
            folder: folder.clone(),
            chat,
            model: None,
            effort: None,
            mode: Mode::Ask,
            main: false,
        };
        let Reply::Started { thread, chat } = ask(&s, r, what) else { panic!("not started") };
        (thread, chat)
    };
    let (a, chat) = start(&mut r, None);
    let (b, _) = start(&mut r, None);
    talk(&s, &mut r, b, "DO {}");

    let remember = r#"DO {"call": ["mcp__proven-memory__remember", {"fact": "Port 5000 is taken."}]}"#;
    let said = talk(&s, &mut r, a, remember);
    assert!(said.contains("Saved as note 1.") && said.contains("Other chats"), "{said}");
    assert_eq!(talk(&s, &mut r, b, r#"DO {"find": "Port 5000 is taken."}"#), "found");

    let close = |r: &mut proven_link::Receiver, thread| {
        ask(&s, r, Request::Close { thread });
        while !matches!(r.receive().unwrap().unwrap(),
            Message::Event { thread: t, event: proven_link::Event::Ended { .. }, .. } if t == thread)
        {
        }
    };
    // The chat goes on after it was closed, and still knows what was said.
    talk(&s, &mut r, a, "DO {} the purple elephant");
    talk(&s, &mut r, a, "/context");
    close(&mut r, a);
    let (again, _) = start(&mut r, chat);
    assert_eq!(talk(&s, &mut r, again, r#"DO {"find": "purple elephant"}"#), "found");
    // Everything in it came through this app, so what it saves is shared at once.
    let said = talk(&s, &mut r, again, &remember.replace("5000", "6000"));
    assert!(said.contains("Other chats"), "{said}");

    // It is also used in a terminal while it is open here. Nobody knows what it read there.
    let projects = std::fs::read_dir(home.join(".claude/projects")).unwrap();
    let mut transcripts = projects.flat_map(|p| std::fs::read_dir(p.unwrap().path()).unwrap());
    let session = transcripts
        .find_map(|f| {
            let f = f.unwrap().path();
            let ours = std::fs::read_to_string(&f).is_ok_and(|t| t.contains("purple elephant"));
            ours.then(|| f.file_stem().unwrap().to_str().unwrap().to_owned())
        })
        .unwrap();
    terminal.args(["-p", "--resume", &session, "DO {}"]).current_dir(&folder);
    let done = terminal.stdin(std::process::Stdio::null()).output().unwrap();
    assert!(done.status.success(), "{done:?}");
    close(&mut r, again);
    let (again, _) = start(&mut r, chat);
    let said = talk(&s, &mut r, again, &remember.replace("5000", "7000"));
    assert!(said.contains("only after the person approves it"), "{said}");
    a_main_chat_works(&s, &mut r, &folder);
    drop(_engine);
    let _ = std::fs::remove_dir_all(&root);
}

/// A main chat starts another one, which gets its task and nothing that the task only names.
fn a_main_chat_works(s: &proven_link::Sender, r: &mut proven_link::Receiver, folder: &str) {
    use proven_link::Event;
    std::fs::write(Path::new(folder).join("named.txt"), "marmalade").unwrap();
    let (model, effort) = (None, None);
    let what =
        Request::Start { folder: folder.into(), chat: None, model, effort, mode: Mode::Ask, main: true };
    let Reply::Started { thread: main, .. } = ask(s, r, what) else { panic!("not started") };
    let task = "Look at @named.txt and @\"named.txt\" for the green walrus.";
    let call = serde_json::json!({"call":["mcp__proven-memory__start_chat", {"title":"Look","task":task}]});
    s.send(Request::Say { thread: main, text: format!("DO {call}") }).unwrap();
    // Until the main chat has replied to the reply of the other one.
    let (mut other, mut heard) = (None, false);
    loop {
        let Message::Event { thread, event, .. } = r.receive().unwrap().unwrap() else { continue };
        println!("{thread} {event:?}");
        match event {
            Event::Passed { text, .. } if thread == main => heard = text == "ok",
            Event::Passed { text, .. } => {
                assert_eq!(text, task);
                other = Some(thread);
            }
            Event::TurnEnded { ok, .. } if thread == main && heard => break assert!(ok),
            Event::Card(c) => panic!("nothing here should need asking: {c:?}"),
            Event::Ended { code } => panic!("claude ended early: {code:?}"),
            _ => {}
        }
    }
    assert_eq!(talk(s, r, main, r#"DO {"find": "from a chat that you started"}"#), "found");
    let other = other.expect("the other chat got its task");
    assert_eq!(talk(s, r, other, r#"DO {"find": "green walrus"}"#), "found");
    assert_eq!(
        talk(s, r, other, r#"DO {"find": "marmalade"}"#),
        "missing",
        "a chat cannot open files this way"
    );
    // It can write to others too, without a question.
    let call = |tool: &str, input: serde_json::Value| {
        format!("DO {}", serde_json::json!({"call":[format!("mcp__proven-memory__{tool}"), input]}))
    };
    let said = talk(s, r, other, &call("list_chats", serde_json::json!({})));
    let chat = said.split_once("Chat ").and_then(|(_, rest)| rest.split_once(','));
    let (chat, rest) = chat.unwrap_or_else(|| panic!("{said}"));
    assert!(rest.contains("your main chat"), "{said}");
    let tell = serde_json::json!({"chat":chat.parse::<u64>().unwrap(),"message":"a yellow submarine"});
    s.send(Request::Say { thread: other, text: call("message_chat", tell) }).unwrap();
    let mut heard = false;
    loop {
        let Message::Event { thread, event, .. } = r.receive().unwrap().unwrap() else { continue };
        match event {
            Event::Passed { text, .. } if thread == main && text == "a yellow submarine" => heard = true,
            Event::TurnEnded { .. } if thread == main && heard => break,
            _ => {}
        }
    }
    assert_eq!(talk(s, r, main, r#"DO {"find": "from another chat with Claude"}"#), "found");
}
