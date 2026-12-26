//! A plain terminal front end, to try the engine before there is a window.
use proven_core::project::{self, Action, Event};
use proven_harness::session::{Options, Session, Update};
use proven_harness::{locate, text, trust};
use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::channel;

const HELP: &str = "proven [--claude PROGRAM] [--resume SESSION] [FOLDER]

While running:
  y N, n N   allow or deny card N
  /stop      stop the current reply
  /quit      close the session";

enum Input {
    Typed(String),
    TypingEnded,
    Claude(Update),
}

fn run() -> Result<(), String> {
    let (mut program, mut resume, mut folder) = (None, None, None);
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--claude") => program = Some(PathBuf::from(args.next().ok_or("--claude needs a program")?)),
            Some("--resume") => {
                resume = Some(
                    args.next().and_then(|s| s.into_string().ok()).ok_or("--resume needs a session ID")?,
                );
            }
            _ if folder.is_none() => folder = Some(PathBuf::from(a)),
            _ => return Err(HELP.into()),
        }
    }
    let folder =
        locate::folder(&folder.unwrap_or_else(|| PathBuf::from("."))).map_err(|e| format!("Folder: {e}"))?;
    let program = program
        .or_else(|| locate::on_path(&std::env::var_os("PATH").unwrap_or_default()))
        .ok_or("claude was not found. Give its full path with --claude.")?;
    let program = locate::check(&program, &folder).map_err(|p| match p {
        locate::Problem::NotFound => "That claude program does not exist.".to_string(),
        locate::Problem::InsideProject(p) => {
            format!("Refusing to run {}: it is inside the project folder.", text::path(&p))
        }
    })?;

    println!("Folder:  {}\nProgram: {}", text::path(&folder), text::path(&program));
    let found = trust::scan(&folder);
    if found.is_empty() {
        println!("This folder's own settings do not start anything.");
    } else {
        println!("If you trust this folder, its settings will do the following:");
        found.iter().for_each(|f| println!("  - {f}"));
    }
    print!("Type trust to continue: ");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;

    let mut desk = project::new(1, 0);
    if answer.trim() == "trust" {
        desk = project::step(desk, Event::TrustFolder).0;
    }
    let (_, Action::Start(permit)) = project::step(desk, Event::StartThread) else {
        return Err("Nothing was started.".into());
    };

    let (tx, rx) = channel();
    let (updates, from_claude) = channel();
    let session = Session::start(permit, &Options { program, folder, resume, extra: vec![] }, updates)
        .map_err(|e| format!("claude did not start: {e}"))?;
    let forward = tx.clone();
    std::thread::spawn(move || from_claude.into_iter().all(|u| forward.send(Input::Claude(u)).is_ok()));
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if tx.send(Input::Typed(line)).is_err() {
                return;
            }
        }
        let _ = tx.send(Input::TypingEnded);
    });

    let mut open = BTreeSet::new();
    let mut fresh = true;
    for input in rx {
        match input {
            Input::Typed(line) => {
                let line = line.trim();
                let card = |p: &str| {
                    line.strip_prefix(p)
                        .and_then(|n| n.trim().parse::<u64>().ok())
                        .filter(|n| open.contains(n))
                };
                if let Some(c) = card("y ") {
                    println!(
                        "{}",
                        if session.allow(c) { "Allowed." } else { "That card is no longer open." }
                    );
                    open.remove(&c);
                } else if let Some(c) = card("n ") {
                    session.deny(c, "The person said no.");
                    println!("Denied.");
                    open.remove(&c);
                } else if line == "/stop" {
                    session.stop();
                } else if line == "/quit" {
                    session.close();
                } else if !open.is_empty() {
                    println!("Answer the open card first: y N or n N.");
                } else if !line.is_empty() {
                    session.say(line);
                }
            }
            Input::TypingEnded => session.close(),
            Input::Claude(u) => {
                if !fresh && !matches!(u, Update::Text(_)) {
                    println!();
                    fresh = true;
                }
                match u {
                    Update::Ready => println!("Ready."),
                    Update::HandshakeFailed => return Err("claude refused the connection.".into()),
                    Update::Loaded { session, version, mode } => {
                        println!(
                            "[session {}, claude {}, mode {}]",
                            text::line(&session),
                            text::line(&version),
                            text::line(&mode)
                        );
                    }
                    Update::Text(t) => print!("{}", text::quote(&t, &mut fresh)),
                    Update::Card { card, tool, details } => {
                        open.insert(card);
                        println!("--- Card {card}: Claude wants to use {tool} ---\n{details}\n--- y {card} to allow, n {card} to deny ---");
                    }
                    Update::CardGone { card } => {
                        if open.remove(&card) {
                            println!("Card {card} was cancelled.");
                        }
                    }
                    Update::TurnEnded { ok, reason, .. } => {
                        println!("[{}: {}]", if ok { "done" } else { "stopped" }, text::line(&reason))
                    }
                    Update::Unknown(k) => println!("[ignored an unknown message: {k}]"),
                    Update::Ended { code } => {
                        println!(
                            "claude has ended{}.",
                            code.map(|c| format!(" with code {c}")).unwrap_or_default()
                        );
                        return Ok(());
                    }
                }
            }
        }
        let _ = std::io::stdout().flush();
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
