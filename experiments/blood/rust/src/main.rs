//! The same small piece of Proven as `../slice`, in Rust, to compare the two:
//! start `claude`, show its reply as it comes, and ask before it uses a tool.
//!
//!     slice-rust PROGRAM allow|deny|ask MESSAGE
mod protocol;
mod session;

use session::{Session, Update};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// A line longer than this ends the conversation.
const MAX_LINE: u64 = 268_435_456;

fn starting(program: &str) -> Command {
    let mut c = Command::new(program);
    c.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
    c.args(["--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"]);
    c.arg("--permission-mode=default").stdin(Stdio::piped()).stdout(Stdio::piped());
    c
}

/// What the person says about a card. Anything but a clear yes is a no.
fn person_says_yes(how: &str) -> io::Result<bool> {
    if how != "ask" {
        return Ok(how == "allow");
    }
    print!("Allow this? (y/n) ");
    io::stdout().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    Ok(answer.trim() == "y")
}

/// Returns false if claude ended, or said something endless, before the turn was over.
fn converse(mut to: ChildStdin, from: ChildStdout, how: &str, words: &str) -> io::Result<bool> {
    to.write_all(protocol::hello("hello").as_bytes())?;
    to.write_all(protocol::user(words).as_bytes())?;
    let mut session = Session::default();
    let mut from = BufReader::with_capacity(1 << 16, from);
    let (mut line, mut reply) = (Vec::new(), String::new());
    let mut show = io::BufWriter::with_capacity(1 << 16, io::stdout().lock());
    loop {
        line.clear();
        if from.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)? == 0 || !line.ends_with(b"\n") {
            return Ok(false);
        }
        let mut done = None;
        match session.hear(&line, &mut reply) {
            Update::Text(text) => show.write_all(text.as_bytes())?,
            Update::Card { card, tool, input } => {
                writeln!(show, "\n[{card}] {tool} {input}")?;
                show.flush()?;
                session.answer(card, person_says_yes(how)?, &mut reply);
            }
            Update::CardGone(card) => writeln!(show, "\n[{card}] is no longer needed")?,
            Update::TurnEnded(ok) => done = Some(ok),
            Update::None => {}
        }
        if !reply.is_empty() {
            to.write_all(reply.as_bytes())?;
            reply.clear();
        }
        if let Some(ok) = done {
            writeln!(show)?;
            show.flush()?;
            return Ok(ok);
        }
        // Show what there is before waiting for more.
        if from.buffer().is_empty() {
            show.flush()?;
        }
    }
}

fn run(program: &str, how: &str, words: &str) -> io::Result<bool> {
    let mut claude: Child = starting(program).spawn()?;
    let (Some(to), Some(from)) = (claude.stdin.take(), claude.stdout.take()) else { return Ok(false) };
    let ok = converse(to, from, how, words);
    if ok.is_err() {
        claude.kill()?;
    }
    claude.wait()?;
    ok
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [program, how, words] = &args[..] else {
        eprintln!("slice-rust PROGRAM allow|deny|ask MESSAGE");
        std::process::exit(2)
    };
    let code = match run(program, how, words) {
        Ok(ok) => i32::from(!ok),
        Err(e) => {
            eprintln!("{e}");
            1
        }
    };
    std::process::exit(code)
}
