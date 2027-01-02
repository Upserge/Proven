//! A plain terminal front end, to try the engine before there is a window.
use proven_core::modes::Mode;
use proven_core::project::{self, Action, Event};
use proven_harness::look::{look, Look};
use proven_harness::session::{First, Options, Session, Update};
use proven_harness::text;
use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::channel;
use std::time::{SystemTime, UNIX_EPOCH};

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

/// A folder of this program's own, for as long as it runs.
struct Own(PathBuf);
impl Drop for Own {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ask(question: &str) -> Result<String, String> {
    print!("{question}");
    let _ = std::io::stdout().flush();
    let mut answer = String::new();
    match std::io::stdin().read_line(&mut answer) {
        Ok(0) => Err("Nothing was started.".into()),
        Ok(_) => Ok(answer),
        Err(e) => Err(e.to_string()),
    }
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
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folder = folder.unwrap_or_else(|| PathBuf::from("."));
    let Look { folder, program, findings: found } = look(&folder, program.as_deref(), &path)?;

    println!("Folder:  {}\nProgram: {}", text::path(&folder), text::path(&program));
    if found.is_empty() {
        println!("This folder's own settings do not start anything.");
    } else {
        println!("If you trust this folder, its settings will do the following:");
        // One screen at a time, so that nothing can be pushed out of sight.
        let list: String = found
            .iter()
            .enumerate()
            .map(|(i, f)| format!("  {}.\n{}", i + 1, text::block("      ", f)))
            .collect();
        for (i, line) in list.lines().enumerate() {
            if i > 0 && i % 20 == 0 {
                ask("Press Enter to see more: ")?;
            }
            println!("{line}");
        }
    }
    let answer = ask("Type trust to continue: ")?;

    let mut desk = project::new(1, 0);
    if answer.trim() == "trust" {
        desk = project::step(desk, Event::TrustFolder).0;
    }
    let (_, Action::Start(permit)) = project::step(desk, Event::StartThread) else {
        return Err("Nothing was started.".into());
    };

    // A new folder that nobody else can have made, because `claude` takes orders from what is in it.
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let own = Own(std::env::temp_dir().join(format!("proven-{}-{time}", std::process::id())));
    std::fs::create_dir(&own.0).map_err(|e| format!("{}: {e}", text::path(&own.0)))?;
    let settings = own.0.join("settings.json");
    let (tx, rx) = channel();
    let (updates, from_claude) = channel();
    let session = Session::start(
        permit,
        Options {
            program,
            folder,
            path,
            resume,
            extra: vec![],
            tools: None,
            mode: First::chosen(Mode::Ask).ok_or("no mode was chosen")?,
            settings,
        },
        updates,
    )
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
    let mut reply = text::Quote::new("| ");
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
                // Whatever the person has typed so far is on this line. Ours starts over it.
                if std::io::stdout().is_terminal() {
                    print!("\r");
                }
                if !matches!(u, Update::Text(_)) {
                    print!("{}", reply.end());
                }
                match u {
                    Update::Ready => println!("Ready."),
                    Update::HandshakeFailed => return Err("claude refused the connection.".into()),
                    Update::Loaded { session, version, mode } => {
                        println!(
                            "[session {}, claude {}, mode {}]",
                            text::short(&text::line(&session), 60),
                            text::short(&text::line(&version), 60),
                            text::short(&text::line(&mode), 60)
                        );
                    }
                    Update::Text(t) => print!("{}", reply.add(&t)),
                    Update::Mode(_) | Update::Context { .. } | Update::Effort(_) | Update::Limits(_) => {}
                    Update::WrongMode(m) => println!(
                        "claude went into a mode that you did not choose ({}), so it was ended.",
                        text::short(&m, 60)
                    ),
                    Update::Unasked(tool) => println!(
                        "claude used a tool without asking ({}), so it was ended.",
                        text::short(&tool, 60)
                    ),
                    Update::Card { card, tool, details, .. } => {
                        open.insert(card);
                        println!("--- Card {card}: Claude wants to use ---\n{}{}--- y {card} to allow, n {card} to deny ---", text::block("  ", &tool), text::block("  ", &details));
                    }
                    Update::CardGone { card } => {
                        if open.remove(&card) {
                            println!("Card {card} was cancelled.");
                        }
                    }
                    Update::Tool { tool, .. } => println!("[Claude is using {}]", text::short(&tool, 60)),
                    Update::ToolDone { .. } | Update::Changed { .. } => {}
                    // Only sent when there are tools of our own, and this program has none.
                    Update::Asked { ask, .. } => {
                        let _ = session.reply(ask, "This tool is not available.", true);
                    }
                    Update::Compacted => println!("[claude shortened the conversation]"),
                    Update::TurnEnded { ok, reason, .. } => {
                        println!(
                            "[{}: {}]",
                            if ok { "done" } else { "stopped" },
                            text::short(&text::line(&reason), 60)
                        )
                    }
                    Update::Unknown(k) => println!("[ignored an unknown message: {}]", text::short(&k, 40)),
                    Update::Complaint(c) => print!("{}", text::block("claude error | ", &c)),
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
