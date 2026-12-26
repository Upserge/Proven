#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use proven_history::{ChatId, Claude, Event as E, History, Kind, Reopen};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const S1: &str = "20ab8444-711c-4d93-97c5-c3b75056c268";
const S2: &str = "11111111-1111-4111-8111-111111111111";

/// A folder that is removed again, with a pretend `claude` home in it.
struct Place(PathBuf);
impl Place {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!("proven-history-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("home/projects/-work")).unwrap();
        fs::create_dir_all(p.join("temp/-work")).unwrap();
        Self(p)
    }
    fn claude(&self) -> Claude {
        Claude { home: self.0.join("home"), temp: Some(self.0.join("temp")) }
    }
    fn open(&self) -> History {
        History::open(&self.0.join("history"), self.claude()).unwrap()
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let p = self.0.join(name);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }
    fn transcript(&self, session: &str, text: &str) -> PathBuf {
        self.write(&format!("home/projects/-work/{session}.jsonl"), text)
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn work() -> &'static Path {
    Path::new("/work")
}

/// A whole conversation in a new chat.
fn talk(h: &mut History, thread: u64, session: &str, said: &str, reply: &str) -> ChatId {
    let c = h.begin(thread, None, work()).unwrap();
    h.record(thread, E::Loaded { session, version: "2.1.358" }).unwrap();
    h.record(thread, E::Said(said)).unwrap();
    for piece in reply.split_inclusive(' ') {
        h.record(thread, E::Reply(piece)).unwrap();
    }
    h.record(thread, E::TurnEnded).unwrap();
    h.record(thread, E::Ended).unwrap();
    c
}

fn files(p: &Path) -> Vec<PathBuf> {
    let Ok(d) = fs::read_dir(p) else { return vec![p.to_path_buf()] };
    d.flat_map(|e| files(&e.unwrap().path())).collect()
}

fn holds(p: &Path, needle: &str) -> bool {
    files(p).iter().any(|f| fs::read(f).unwrap().windows(needle.len()).any(|w| w == needle.as_bytes()))
}

#[test]
fn saves_and_lists() {
    let p = Place::new("saves");
    let mut h = p.open();
    let a = h.begin(1, None, work()).unwrap();
    h.record(1, E::Said("\n  Fix the parser\nplease")).unwrap();
    h.record(1, E::Reply("On ")).unwrap();
    h.record(1, E::Reply("it.")).unwrap();
    h.record(1, E::Tool { name: "Write", details: "{}" }).unwrap();
    h.record(1, E::Answer { allowed: false }).unwrap();
    h.record(1, E::Reply("Fine.")).unwrap();
    h.record(1, E::Ended).unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let b = talk(&mut h, 2, S1, &"é".repeat(100), "ok");

    let seen: Vec<_> = h.entries(a, None, 10).unwrap().into_iter().map(|e| (e.kind, e.text)).collect();
    let want = [
        (Kind::Said, "\n  Fix the parser\nplease"),
        (Kind::Reply, "On it."),
        (Kind::Tool, "Write\n{}"),
        (Kind::Answer, "denied"),
        (Kind::Reply, "Fine."),
    ];
    assert_eq!(seen, want.map(|(k, t)| (k, t.to_string())));
    let last = h.entries(a, None, 2).unwrap();
    assert_eq!(last[1].text, "Fine.");
    assert_eq!(h.entries(a, Some(last[0].id), 1).unwrap()[0].kind, Kind::Tool);

    let list = h.list(10, 0).unwrap();
    assert_eq!(list.iter().map(|c| c.id).collect::<Vec<_>>(), [b, a]);
    assert_eq!(list[0].title, "é".repeat(80) + "…");
    assert_eq!(list[1].title, "Fix the parser");
    assert_eq!(h.list(10, 1).unwrap().len(), 1);
    h.rename(a, "Parser").unwrap();
    assert_eq!(h.chat(a).unwrap().title, "Parser");
    assert_eq!((h.chat_of(1).unwrap(), h.chat_of(9).unwrap()), (Some(a), None));
    // Continuing an old chat brings it to the top.
    std::thread::sleep(Duration::from_millis(5));
    assert_eq!(h.begin(3, Some(a), work()).unwrap(), a);
    h.record(3, E::Said("again")).unwrap();
    assert_eq!(h.list(1, 0).unwrap()[0].id, a);
}

#[test]
fn searches() {
    let p = Place::new("search");
    let mut h = p.open();
    let a = talk(&mut h, 1, S1, "Größe of the PARSER table", "It is \"40\" wide, 100% sure_thing");
    let b = talk(&mut h, 2, S2, "日本語のテキスト", "Hello there");
    let ids = |h: &History, q: &str| h.search(q, 10).unwrap().iter().map(|f| f.chat.id).collect::<Vec<_>>();
    for q in
        ["parser", "arse", "grosse OR", "table größe", "\"40\"", "40", "100%", "sure_", "of ta", "PARSER of"]
    {
        let want: &[ChatId] = if q == "grosse OR" { &[] } else { &[a] };
        assert_eq!(ids(&h, q), want, "{q}");
    }
    for q in ["日本", "日本語", "テキスト", "hello", "HELLO THE"] {
        assert_eq!(ids(&h, q), [b], "{q}");
    }
    assert_eq!(ids(&h, "grö"), [a]);
    assert_eq!(ids(&h, "gro"), [a], "accents do not matter");
    for q in ["", "  ", "nothing", "sure-thing", "*", "\"\"", "\0", "NEAR(", "parser hello"] {
        assert!(ids(&h, q).is_empty(), "{q:?}");
    }
    let f = &h.search("parser", 10).unwrap()[0];
    assert!(f.entry.as_ref().unwrap().1.contains("PARSER"));
    h.rename(a, "Column widths").unwrap();
    let f = &h.search("widths column", 10).unwrap()[0];
    assert!(f.chat.id == a && f.entry.is_none());
    let long = format!("{} needle {}", "x ".repeat(5000), "y ".repeat(5000));
    talk(&mut h, 3, "31111111-1111-4111-8111-111111111111", &long, "ok");
    let around = h.search("needle", 10).unwrap()[0].entry.clone().unwrap().1;
    assert!(
        around.contains("needle") && around.starts_with('…') && around.ends_with('…') && around.len() < 200
    );
}

#[test]
fn a_long_reply_is_saved_while_it_streams() {
    let p = Place::new("stream");
    let mut h = p.open();
    let c = h.begin(1, None, work()).unwrap();
    h.record(1, E::Reply("first ")).unwrap();
    std::thread::sleep(Duration::from_millis(1100));
    h.record(1, E::Reply("second ")).unwrap();
    assert_eq!(h.entries(c, None, 9).unwrap()[0].text, "first second ");
    h.record(1, E::Reply("third")).unwrap();
    h.flush().unwrap();
    assert_eq!(h.entries(c, None, 9).unwrap().len(), 1);
    assert_eq!(h.search("second third", 9).unwrap().len(), 1, "a saved part can be found");

    // The same files after the power is cut: nothing was closed.
    let copy = p.0.join("copy");
    fs::create_dir_all(&copy).unwrap();
    for f in files(&p.0.join("history")) {
        fs::copy(&f, copy.join(f.file_name().unwrap())).unwrap();
    }
    let mut after = History::open(&copy, p.claude()).unwrap();
    assert_eq!(after.entries(c, None, 9).unwrap()[0].text, "first second third");
    assert!(after.record(1, E::Said("x")).is_err(), "no thread is running after a restart");
    assert_eq!(after.begin(2, Some(c), work()).unwrap(), c);
}

#[test]
fn keeps_transcripts_after_claude_deletes_them() {
    let p = Place::new("keeps");
    let mut h = p.open();
    let own = p.transcript(S1, "one\n");
    p.write(&format!("home/projects/-work/{S1}/subagents/agent-1.jsonl"), "helper");
    let c = talk(&mut h, 1, S1, "hi", "ok");
    assert_eq!(h.reopen(c).unwrap(), Reopen::Resume(S1.into()), "claude still has it");

    // Continued in a terminal while the app was closed.
    drop(h);
    fs::write(&own, "one\ntwo\n").unwrap();
    let mut h = p.open();
    assert!(h.catch_up().unwrap().is_empty());
    fs::remove_dir_all(p.0.join("home/projects")).unwrap();

    let Reopen::Resume(file) = h.reopen(c).unwrap() else { panic!("the copy was not used") };
    let file = PathBuf::from(file);
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\n");
    assert_eq!(
        fs::read_to_string(file.with_extension("").join("subagents/agent-1.jsonl")).unwrap(),
        "helper"
    );

    // `claude` writes to that file. Then the app is killed before the thread ends.
    h.begin(2, Some(c), work()).unwrap();
    assert!(h.reopen(c).is_err(), "the file is in use");
    fs::write(&file, "one\ntwo\nthree\n").unwrap();
    drop(h);
    let mut h = p.open();
    let Reopen::Resume(file) = h.reopen(c).unwrap() else { panic!() };
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\nthree\n");

    h.begin(3, Some(c), work()).unwrap();
    fs::write(&file, "one\ntwo\nthree\nfour\n").unwrap();
    h.record(3, E::Ended).unwrap();
    assert!(!Path::new(&file).exists(), "only one copy is kept");
    let Reopen::Resume(file) = h.reopen(c).unwrap() else { panic!() };
    assert_eq!(fs::read_to_string(&file).unwrap(), "one\ntwo\nthree\nfour\n");
}

#[test]
fn an_older_or_empty_transcript_never_replaces_a_good_copy() {
    let p = Place::new("older");
    let mut h = p.open();
    let own = p.transcript(S1, "good\n");
    let c = talk(&mut h, 1, S1, "hi", "ok");
    fs::write(&own, "").unwrap();
    h.catch_up().unwrap();
    fs::write(&own, "old").unwrap();
    let f = fs::OpenOptions::new().write(true).open(&own).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(9999)).unwrap();
    drop(f);
    let Reopen::Resume(file) = h.reopen(c).unwrap() else { panic!() };
    assert_eq!(fs::read_to_string(file).unwrap(), "good\n");
}

#[test]
fn recovers_from_the_saved_text() {
    let p = Place::new("recovers");
    let mut h = p.open();
    let c = talk(&mut h, 1, S1, "What is 6 times 7?", "It is 42.");
    let Reopen::Recover(words) = h.reopen(c).unwrap() else { panic!("there is no transcript") };
    assert!(words.contains("The person: What is 6 times 7?\n\nYou: It is 42."));
    // The new session belongs to the same chat, and is the one to resume next time.
    h.begin(2, Some(c), work()).unwrap();
    h.record(2, E::Loaded { session: S2, version: "3" }).unwrap();
    p.transcript(S1, "a");
    p.transcript(S2, "b");
    h.record(2, E::Said(&"z".repeat(59_999))).unwrap();
    h.record(2, E::Said("the end")).unwrap();
    h.record(2, E::Ended).unwrap();
    assert_eq!(h.reopen(c).unwrap(), Reopen::Resume(S2.into()));
    let words = h.recover(c).unwrap();
    assert!(words.contains("left out") && words.ends_with("the end\n\n") && !words.contains("42"));
    assert!(words.len() < 61_000);
}

#[test]
fn deletes_every_copy() {
    let p = Place::new("deletes");
    let secret = "xylophone";
    let mut h = p.open();
    for s in [S1, S2] {
        p.transcript(s, secret);
        p.write(&format!("home/projects/-work/{s}/tool-results/1.txt"), secret);
        p.write(&format!("home/projects/-work/{s}.jsonl.superseded-5"), secret);
        p.write(&format!("home/file-history/{s}/a@v1"), secret);
        p.write(&format!("home/debug/{s}.txt"), secret);
        p.write(&format!("temp/-work/{s}/images/1.png"), secret);
    }
    let line = |s: &str| format!("{{\"display\":\"{secret}\",\"sessionId\":\"{s}\"}}\n");
    p.write("home/history.jsonl", &format!("{}broken {S1}\n{}{}", line(S1), line(S2), line(S1)));
    p.write("home/projects/-work/memory/MEMORY.md", "keep");
    let a = talk(&mut h, 1, S1, secret, secret);
    h.begin(2, Some(a), work()).unwrap();
    h.record(2, E::Said(secret)).unwrap();
    assert!(h.delete(a).is_err(), "a running chat would be written again by claude");
    assert_eq!(h.search(secret, 9).unwrap().len(), 1);
    h.record(2, E::Ended).unwrap();
    let b = talk(&mut h, 3, S2, "other", "words");
    assert!(holds(&p.0.join("history"), secret));

    let d = h.delete(a).unwrap();
    assert_eq!((d.threads, d.left), (vec![1, 2], vec![]));
    assert!(h.search(secret, 9).unwrap().is_empty());
    assert!(
        h.chat(a).is_err() && h.entries(a, None, 9).unwrap().is_empty() && h.chat_of(1).unwrap().is_none()
    );
    assert!(h.delete(a).is_err() && h.reopen(a).is_err() && h.recover(a).is_err());
    assert!(h.begin(4, Some(a), work()).is_err(), "a deleted chat cannot come back");
    assert!(!files(&p.0).iter().any(|f| f.to_string_lossy().contains(S1)));
    assert!(
        !holds(&p.0.join("history/history.db"), secret)
            && !holds(&p.0.join("history/history.db-wal"), secret)
    );
    assert!(!holds(&p.0.join("history/history.db"), S1));

    // Everything of the other chat is still there.
    assert_eq!(
        fs::read_to_string(p.0.join("home/history.jsonl")).unwrap(),
        format!("broken {S1}\n{}", line(S2))
    );
    assert_eq!(files(&p.0).iter().filter(|f| f.to_string_lossy().contains(S2)).count(), 8);
    assert!(p.0.join("home/projects/-work/memory/MEMORY.md").exists());
    assert_eq!(h.reopen(b).unwrap(), Reopen::Resume(S2.into()));
    assert_ne!(
        talk(&mut h, 5, "31111111-1111-4111-8111-111111111111", "x", "y"),
        a,
        "numbers are not reused"
    );
}

/// A file that cannot be removed: on Windows because it is open, elsewhere because of its folder.
#[test]
fn a_stuck_file_is_reported_and_removed_later() {
    let p = Place::new("stuck");
    let mut h = p.open();
    let own = p.transcript(S1, "secret");
    let c = talk(&mut h, 1, S1, "secret", "ok");
    #[cfg(windows)]
    let stuck = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).share_mode(1).open(&own).unwrap()
    };
    // A folder in the way works for every user, even one who may do anything.
    #[cfg(unix)]
    let stuck = {
        fs::write(p.0.join("home/history.jsonl"), "").unwrap();
        fs::remove_file(p.0.join("home/history.jsonl")).unwrap();
        fs::create_dir(p.0.join("home/history.jsonl")).unwrap();
        p.0.join("home/history.jsonl")
    };
    let d = h.delete(c).unwrap();
    assert_eq!((d.threads, d.left.len()), (vec![1], 1));
    assert!(h.list(9, 0).unwrap().is_empty() && h.search("secret", 9).unwrap().is_empty());
    assert!(h.begin(2, Some(c), work()).is_err() && h.chat_of(1).unwrap().is_none());
    drop(h);
    let mut h = p.open();
    assert_eq!(h.catch_up().unwrap().len(), 1);
    #[cfg(windows)]
    drop(stuck);
    #[cfg(unix)]
    fs::remove_dir(stuck).unwrap();
    assert!(h.catch_up().unwrap().is_empty());
    assert!(!own.exists());
    assert!(h.delete(c).is_err(), "nothing is left of it");
}

#[test]
fn a_session_id_can_never_lead_outside() {
    let p = Place::new("ids");
    let mut h = p.open();
    let c = h.begin(1, None, work()).unwrap();
    h.record(1, E::Said("still saved")).unwrap();
    let odd = ["", "s1", "../../../../../../../../../../../etc", "*", "20ab8444-711c-4d93-97c5-c3b75056c26/"];
    for session in odd {
        assert!(h.record(1, E::Loaded { session, version: "" }).is_err(), "{session}");
    }
    h.record(1, E::Loaded { session: S1, version: "" }).unwrap();
    h.begin(2, None, work()).unwrap();
    assert!(h.record(2, E::Loaded { session: S1, version: "" }).is_err(), "it belongs to the first chat");
    h.record(1, E::Ended).unwrap();
    assert!(matches!(h.reopen(c).unwrap(), Reopen::Recover(_)));
}

#[cfg(unix)]
#[test]
fn links_are_not_followed_and_files_are_private() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let p = Place::new("links");
    let outside = p.write("outside/file", "keep");
    p.transcript(S1, "x");
    fs::create_dir_all(p.0.join("home/file-history")).unwrap();
    symlink(outside.parent().unwrap(), p.0.join("home/file-history").join(S1)).unwrap();
    let inner = p.0.join("home/projects/-work").join(S1);
    fs::create_dir_all(&inner).unwrap();
    symlink(outside.parent().unwrap(), inner.join("link")).unwrap();
    let mut h = p.open();
    let c = talk(&mut h, 1, S1, "hi", "ok");
    let kept = files(&p.0.join("history"));
    assert!(!kept.iter().any(|f| f.ends_with("file")));
    for f in kept {
        assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o077, 0, "{f:?}");
    }
    assert_eq!(fs::metadata(p.0.join("history")).unwrap().permissions().mode() & 0o077, 0);
    assert!(h.delete(c).unwrap().left.is_empty());
    assert!(outside.exists());
}

#[test]
fn refuses_a_damaged_or_newer_file() {
    let p = Place::new("damaged");
    p.write("history/history.db", &"not a database ".repeat(1000));
    assert!(History::open(&p.0.join("history"), p.claude()).is_err());
    assert!(holds(&p.0.join("history"), "not a database"), "it is left alone");

    let p = Place::new("newer");
    drop(p.open());
    let file = p.0.join("history/history.db");
    let mut bytes = fs::read(&file).unwrap();
    bytes[63] = 9; // where SQLite keeps the version number
    fs::write(&file, bytes).unwrap();
    let e = History::open(&p.0.join("history"), p.claude()).err().unwrap();
    assert!(e.0.contains("newer"), "{e}");
}

#[test]
fn finds_where_claude_keeps_its_files() {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let tmp = std::env::temp_dir();
    let usual = |vars: &[(&str, &Path)]| {
        Claude::usual(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.as_os_str().to_owned()))
    };
    assert!(usual(&[]).is_none());
    assert_eq!(usual(&[(home, &tmp)]).unwrap().home, tmp.join(".claude"));
    let c =
        usual(&[(home, &tmp), ("CLAUDE_CONFIG_DIR", &tmp.join("c")), ("CLAUDE_CODE_TMPDIR", &tmp)]).unwrap();
    assert_eq!(c.home, tmp.join("c"));
    assert!(c.temp.unwrap().starts_with(&tmp));
}
