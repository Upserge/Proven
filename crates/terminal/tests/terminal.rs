//! A real shell in a real terminal, on Windows and on Linux.
#![allow(clippy::unwrap_used, clippy::panic)]
use proven_terminal::{Paint, Terminal};
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn folder(name: &str) -> PathBuf {
    let f = std::env::temp_dir().join(format!("proven-terminal-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&f).unwrap();
    f
}

fn until(what: &str, t: &Terminal, f: impl Fn(&str) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !f(&t.with(|s| s.contents())) {
        assert!(Instant::now() < end, "{what}: {}", t.with(|s| s.contents()));
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn enter(t: &Terminal, unix: &str, windows: &str) {
    t.write(format!("{}\r", if cfg!(windows) { windows } else { unix }).into_bytes());
}

#[test]
fn a_shell_runs_in_the_folder_and_knows_its_size() {
    let f = folder("run");
    std::fs::write(f.join("marker.txt"), "found it").unwrap();
    let t = Terminal::open(&f, (20, 90), || {}).unwrap();
    enter(&t, "cat marker.txt", "Get-Content marker.txt");
    until("the folder", &t, |s| s.contains("found it"));
    enter(&t, "echo cols $(tput cols)", "echo \"cols $([Console]::WindowWidth)\"");
    until("the size", &t, |s| s.contains("cols 90"));
    t.resize((25, 70));
    // The shell hears about it a little later.
    std::thread::sleep(Duration::from_millis(500));
    enter(&t, "echo cols $(tput cols)", "echo \"cols $([Console]::WindowWidth)\"");
    until("the new size", &t, |s| s.contains("cols 70"));
    enter(&t, "printf '\\033[31mre''d\\033[0m\\n'", "Write-Host ('re'+'d') -ForegroundColor Red");
    let is_red = |r: &proven_terminal::Run| r.text == "red" && matches!(r.ink, Paint::Number(1 | 9));
    let end = Instant::now() + Duration::from_secs(30);
    while !t.rows().iter().flatten().any(is_red) {
        assert!(Instant::now() < end, "{:?}", t.rows());
        std::thread::sleep(Duration::from_millis(50));
    }
    enter(&t, "exit", "exit");
    let end = Instant::now() + Duration::from_secs(30);
    while !t.ended() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(t.with(|s| s.contents()).contains("red"), "what it showed stays");
    assert_eq!(t.cursor(), None);
}

#[test]
fn what_runs_in_it_ends_with_it() {
    let f = folder("end");
    let t = Terminal::open(&f, (20, 90), || {}).unwrap();
    // It writes to a file again and again, which stops when it ends.
    enter(
        &t,
        "while true; do echo x >> beat; sleep 0.1; done",
        // In single quotes, or the shell around it fills in what $true is.
        "powershell -NoProfile -Command 'while ($true) { Add-Content beat x; Start-Sleep -Milliseconds 100 }'",
    );
    let long = || std::fs::metadata(f.join("beat")).map_or(0, |m| m.len());
    let end = Instant::now() + Duration::from_secs(60);
    while long() < 6 {
        assert!(Instant::now() < end, "{}", t.with(|s| s.contents()));
        std::thread::sleep(Duration::from_millis(50));
    }
    drop(t);
    // Windows gives programs a few seconds.
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let before = long();
        std::thread::sleep(Duration::from_secs(2));
        if long() == before {
            break;
        }
        assert!(Instant::now() < end, "it still runs");
    }
}

#[test]
fn a_shell_that_cannot_start_says_so() {
    assert!(Terminal::open(&folder("none").join("missing"), (20, 80), || {}).is_err());
}

#[test]
fn pasted_lines_are_not_run_without_asking_and_carry_no_keys() {
    let t = Terminal::open(&folder("paste"), (20, 90), || {}).unwrap();
    enter(&t, "echo re''ady; cat -v", "$null = Read-Host ('re'+'ady')");
    until("it reads", &t, |s| s.contains("ready"));
    std::thread::sleep(Duration::from_millis(500));
    if !t.with(|s| s.bracketed_paste()) {
        assert_eq!(t.paste("one\ntwo\n", false), Some(2));
    }
    assert_eq!(t.paste("safe\x03\x1b[A\u{9b}\n", false), None);
    until("only the text", &t, |s| s.contains("safe[A"));
    assert!(!t.with(|s| s.contents()).contains("one"));
}

#[test]
fn it_can_be_closed_while_output_is_waiting() {
    let t = Terminal::open(&folder("flood"), (20, 90), || {}).unwrap();
    enter(&t, "yes flood", "while ($true) { 'flood' }");
    until("the flood", &t, |s| s.contains("flood\nflood\nflood"));
    let begun = Instant::now();
    for n in 0..50 {
        t.resize((20 + n % 3, 90 - n));
        t.rows();
    }
    drop(t);
    assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", begun.elapsed());
}
