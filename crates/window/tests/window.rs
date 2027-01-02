//! What the window shows and asks for, without opening one.
#![allow(clippy::unwrap_used, clippy::panic)]
use proven_link::{
    Author, Card, Day, Event, Look, Message, Mode, Note, NoteStatus, Picture, Reply, Request, State, Status,
    Team, Thread,
};
use proven_window::list::{lines, order, Line};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{summary, Alert, Item, Loaded, Model, Tell, GONE, PAGE, SETTLE};
use proven_window::prefs::{Appearance, Prefs, Section, Theme, View};
use std::collections::BTreeMap;
use std::time::Instant;

struct Test {
    m: Model,
    now: Instant,
    asked: u64,
    event: u64,
}

impl Test {
    /// Connected, with an empty chat for a folder.
    fn new() -> Self {
        let now = Instant::now();
        let mut m = Model::default();
        m.new_chat(now);
        m.connect(1);
        // Nothing is saved yet.
        assert!(matches!(m.out.remove(0).0, Request::Chats { skip: 0, .. }));
        let id = m.selected.unwrap();
        m.folder(id, " /work/app ");
        assert_eq!(m.chat().unwrap().folder, " /work/app ", "kept as typed");
        Self { m, now, asked: 0, event: 0 }
    }
    /// The one request that is waiting to be sent, which is then sent.
    fn asks(&mut self) -> (u64, Request) {
        assert_eq!(self.m.out.len(), 1, "{:?}", self.m.out);
        let (r, why) = self.m.out.remove(0);
        self.asked += 1;
        self.m.sent(self.asked, why);
        (self.asked, r)
    }
    fn answer(&mut self, id: u64, result: Result<Reply, &str>) {
        self.m.receive(Message::Answer { id, result: result.map_err(Into::into) }, self.now);
    }
    fn event(&mut self, thread: u64, event: Event) {
        self.event += 1;
        self.m.receive(Message::Event { number: self.event, thread, event }, self.now);
    }
    fn state(&mut self, threads: Vec<Thread>) {
        let s = State { number: self.event, threads, ..State::default() };
        self.m.receive(Message::State(s), self.now);
    }
    /// A chat that runs as thread 7.
    fn running() -> Self {
        let mut t = Self::new();
        assert!(t.m.say("hello"));
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Look(look(true))));
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Started { thread: 7, chat: Some(70) }));
        let (id, r) = t.asks();
        assert_eq!(r, Request::Say { thread: 7, text: "hello".into() });
        t.answer(id, Ok(Reply::Done {}));
        t.event(7, Event::Said { text: "hello".into() });
        t
    }
    fn items(&self) -> &[Item] {
        &self.m.chat().unwrap().items
    }
}

fn look(trusted: bool) -> Look {
    Look {
        folder: "/work/app".into(),
        program: "/bin/claude".into(),
        findings: vec!["runs x".into()],
        seen: 3,
        trusted,
    }
}
fn card(card: u64) -> Card {
    Card { card, tool: "Bash".into(), details: "{}".into(), call: format!("c{card}"), plan: false }
}
fn thread(cards: Vec<Card>) -> Thread {
    let status = if cards.is_empty() { Status::Idle } else { Status::Waiting };
    Thread {
        thread: 7,
        mode: Mode::Ask,
        team: Team::Alone,
        effort: None,
        context: None,
        folder: "/work/app".into(),
        chat: Some(70),
        session: Some("s".into()),
        status,
        cards,
        reply: None,
    }
}

#[test]
fn nothing_starts_in_a_folder_until_the_person_trusts_what_they_saw() {
    let mut t = Test::new();
    assert!(t.m.say("hello"));
    assert!(!t.m.say("again"), "one start at a time");
    let (id, r) = t.asks();
    assert_eq!(r, Request::Look { folder: "/work/app".into(), program: None });
    t.answer(id, Ok(Reply::Look(look(false))));
    assert!(t.m.out.is_empty());
    assert_eq!(t.m.chat().unwrap().look, Some(look(false)));
    // The second half of a double click on "Send" lands on this button.
    t.m.trust(t.now);
    assert!(t.m.out.is_empty());
    t.now += SETTLE;
    t.m.trust(t.now);
    t.m.trust(t.now);
    let (id, r) = t.asks();
    assert_eq!(r, Request::Trust { folder: "/work/app".into(), seen: 3 });
    t.answer(id, Ok(Reply::Done {}));
    assert!(matches!(t.asks().1, Request::Start { .. }));
}

#[test]
fn what_was_typed_is_never_lost() {
    // Not trusted.
    let mut t = Test::new();
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(false))));
    t.m.do_not_trust();
    assert_eq!(t.m.chat().unwrap().draft, "hello");
    assert!(t.m.out.is_empty());
    // Refused.
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Err("no such folder"));
    assert_eq!(
        (t.m.chat().unwrap().draft.as_str(), t.m.problem.as_deref()),
        ("hello", Some("no such folder"))
    );
    // The connection ends before the answer.
    let mut t = Test::running();
    t.m.say("more");
    t.asks();
    t.m.disconnect();
    assert_eq!(t.m.chat().unwrap().draft, "more");
    // It goes in front of what was typed since, and the box is told.
    let mut t = Test::running();
    t.m.say("first");
    let (id, _) = t.asks();
    t.m.draft("second");
    let before = t.m.chat().unwrap().given_back;
    t.answer(id, Err("no"));
    let c = t.m.chat().unwrap();
    assert_eq!((c.draft.as_str(), c.given_back), ("first\nsecond", before + 1));
    // It was never sent.
    t.m.say("third");
    t.m.disconnect();
    assert!(t.m.chat().unwrap().draft.starts_with("third"));
    let mut t = Test::new();
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(false))));
    t.now += SETTLE;
    t.m.trust(t.now);
    t.m.disconnect();
    let c = t.m.chat().unwrap();
    assert_eq!((c.draft.as_str(), c.starting), ("hello", false));
    assert!(!t.m.say("more"), "nothing is taken while there is no connection");
}

#[test]
fn allow_reaches_only_the_card_that_was_in_view_long_enough() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::Card(card(2)));
    t.m.answer(7, 1, true, t.now);
    assert!(t.m.out.is_empty(), "too soon");
    t.now += SETTLE;
    t.m.answer(7, 2, true, t.now);
    assert!(t.m.out.is_empty(), "not the card that is shown");
    t.m.answer(7, 1, true, t.now);
    t.m.answer(7, 1, true, t.now);
    let (id, r) = t.asks();
    assert_eq!(r, Request::Allow { thread: 7, card: 1, then: None });
    t.event(7, Event::Answered { card: 1, allowed: true });
    t.answer(id, Ok(Reply::Done {}));
    // The second one takes its place under the same button.
    t.m.answer(7, 2, true, t.now);
    assert!(t.m.out.is_empty(), "the next card has only just come up");
    t.now += SETTLE;
    // A card that is replaced by a state counts as new as well.
    t.state(vec![thread(vec![card(3)])]);
    t.m.answer(7, 3, true, t.now);
    assert!(t.m.out.is_empty());
    // Saying no is always possible.
    t.m.answer(7, 3, false, t.now);
    assert!(matches!(t.asks().1, Request::Deny { card: 3, .. }));
}

#[test]
fn coming_back_to_a_chat_does_not_make_its_card_ready() {
    let mut t = Test::running();
    let first = t.m.selected.unwrap();
    t.event(7, Event::Card(card(1)));
    t.m.new_chat(t.now);
    t.now += SETTLE * 3;
    t.m.select(first, t.now);
    assert!(!t.m.may_allow(t.now));
    assert!(t.m.may_allow(t.now + SETTLE));
}

#[test]
fn a_new_connection_forgets_presses_and_repeats_nothing() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::Text { text: "one".into() });
    t.now += SETTLE;
    t.m.answer(7, 1, true, t.now);
    t.m.disconnect();
    assert!(t.m.out.is_empty() && !t.m.may_allow(t.now));
    t.m.connect(1);
    // Only the list of saved chats is asked for again, which changes nothing.
    assert!(t.m.out.iter().all(|(r, _)| matches!(r, Request::Chats { .. })));
    let before = t.items().to_vec();
    for number in 1..=t.event {
        let event = Event::Text { text: "again".into() };
        t.m.receive(Message::Event { number, thread: 7, event }, t.now);
    }
    assert_eq!(t.items(), before);
    // A different process counts from the start, and none of the old threads run in it.
    t.m.connect(2);
    t.event = 0;
    t.state(vec![]);
    let c = t.m.chat().unwrap();
    assert_eq!((c.thread, c.cards.len()), (None, 0));
    t.event(9, Event::Said { text: "new".into() });
    assert_eq!(t.m.chats.len(), 2);
}

#[test]
fn a_chat_that_ended_continues_the_same_saved_chat() {
    let mut t = Test::running();
    t.event(7, Event::Loaded { session: "abc".into(), version: "1".into(), mode: "default".into() });
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::Ended { code: Some(1) });
    let c = t.m.chat().unwrap();
    assert_eq!((c.thread, c.cards.len()), (None, 0));
    let before = c.items.len();
    assert!(t.m.say("go on"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, r) = t.asks();
    assert_eq!(
        r,
        Request::Start {
            folder: "/work/app".into(),
            chat: Some(70),
            model: None,
            effort: None,
            mode: Mode::Ask,
            main: false
        }
    );
    // The first events come before the answer that says whose they are.
    t.event(
        8,
        Event::Started {
            folder: "/work/app".into(),
            program: String::new(),
            chat: Some(70),
            resume: None,
            findings: vec![],
            notes: false,
            mode: Mode::Ask,
            team: Team::Alone,
        },
    );
    t.event(8, Event::Complaint { text: "slow".into() });
    t.answer(id, Ok(Reply::Started { thread: 8, chat: Some(70) }));
    assert_eq!((t.m.chats.len(), t.m.chat().unwrap().thread), (1, Some(8)));
    assert_eq!(t.items().len(), before + 1);
    assert_eq!(t.asks().1, Request::Say { thread: 8, text: "go on".into() });
}

#[test]
fn replies_and_tools_are_put_together() {
    let mut t = Test::running();
    for text in ["a ", "b"] {
        t.event(7, Event::Text { text: text.into() });
    }
    t.event(7, Event::Tool { call: "c1".into(), tool: "Bash".into(), details: "{}".into() });
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::Answered { card: 1, allowed: false });
    t.event(7, Event::ToolDone { call: "c1".into(), ok: false, result: "no".into() });
    t.event(7, Event::Text { text: "c".into() });
    let [_, Item::Reply { text: first, began }, Item::Tool { allowed: Some(false), done: Some((false, _)), .. }, Item::Reply { text: last, .. }] =
        t.items()
    else {
        panic!("{:?}", t.items())
    };
    assert_eq!((first.as_str(), last.as_str()), ("a b", "c"));
    assert_eq!(*began, 2);
    // After a gap, the state brings the whole reply, and it does not appear twice.
    let mut now = thread(vec![]);
    now.reply = Some(proven_link::Reading { began: t.event, text: "c d e".into() });
    t.state(vec![now]);
    assert!(matches!(t.items().last(), Some(Item::Reply { text, .. }) if text == "c d e"));
    t.event += 5;
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    assert!(matches!(t.items().last(), Some(Item::Note(_))), "the gap is mentioned");
}

#[test]
fn a_look_that_comes_too_late_starts_nothing() {
    let mut t = Test::new();
    t.m.say("hello");
    let (id, _) = t.asks();
    t.m.do_not_trust();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(t.m.out.is_empty());
}

#[test]
fn markdown_is_split_into_parts() {
    let code = |l: &str, t: &str| Block::Code { language: l.into(), text: t.into() };
    let text = |t: &str| Block::Text(t.into());
    assert_eq!(
        blocks("# Big\nhello\nyou\n\n- a\n\n- b\n\nend\n```rust\nlet x;\n\n# no\n```\n> q\n> r\n---\n~~~\n```\n~~~"),
        [
            Block::Heading(1, "Big".into()),
            text("hello\nyou"),
            text("- a\n- b"),
            text("end"),
            code("rust", "let x;\n\n# no"),
            Block::Quote("q\nr".into()),
            code("", "```"),
        ]
    );
    assert_eq!(blocks("```\nstill being writ"), [code("", "still being writ")]);
    assert_eq!(blocks("| a | bb |\n|---|:-:|\n| ccc | d |"), [code("", "a     bb\nccc   d")]);
    assert_eq!(blocks("#hash ``x`` ```y```"), [text("#hash ``x`` ```y```")]);
    assert_eq!(
        blocks("Two:\n1. a\n\n\n   more\n\n2. b\n\nend"),
        [text("Two:\n1. a\n   more\n2. b"), text("end")]
    );
    assert_eq!(
        blocks("1. Run:\n\n       echo $((2*3*4))\n\n         _x_\n\n2. b"),
        [text("1. Run:"), code("", "echo $((2*3*4))\n\n  _x_"), text("2. b")]
    );
    // Anything at all can be cut anywhere, because replies arrive in pieces.
    let odd = "é```\n   ~~~ 日\n|\n||é|\n>\n>é\n######\n####### x\n1. é\n\n  - ``` a `\n```é";
    for i in (0..=odd.len()).filter(|i| odd.is_char_boundary(*i)) {
        blocks(&odd[..i]);
        blocks(&odd[i..]);
    }
}

#[test]
fn only_ordinary_web_addresses_are_opened() {
    for good in ["https://example.com/a?b=c&d#e", "http://x.y"] {
        assert!(web(good), "{good}");
    }
    for bad in [
        "file:///c:/x.exe",
        "javascript:x",
        "ms-settings:",
        "https://a\" b",
        "https://a\n",
        "-x",
        "",
        "https://a^b",
    ] {
        assert!(!web(bad), "{bad}");
    }
}

#[test]
fn a_tool_has_a_short_line() {
    assert_eq!(summary("{\n  \"command\": \"cargo \\\"x\\\"\",\n  \"b\": \"no\"\n}"), "cargo \"x\"");
    assert_eq!(summary(r#"  "file_path": "C:\\Users\\nick\\notes.txt""#), r"C:\Users\nick\notes.txt");
    assert_eq!(summary("  \"a\": \"one\\ntwo\""), "one two");
    assert_eq!(summary("{}"), "");
}

#[test]
fn a_reply_with_notes_in_it_stays_one_reply() {
    let mut t = Test::running();
    t.event(7, Event::Text { text: "a".into() });
    let began = t.event;
    t.event(7, Event::Complaint { text: "slow".into() });
    t.event(7, Event::Text { text: "b".into() });
    let mut now = thread(vec![]);
    now.reply = Some(proven_link::Reading { began, text: "abc".into() });
    t.state(vec![now]);
    let replies = |t: &Test| -> Vec<String> {
        let text = |i: &Item| if let Item::Reply { text, .. } = i { Some(text.clone()) } else { None };
        t.items().iter().filter_map(text).collect()
    };
    assert_eq!(replies(&t), ["abc"]);
    t.event(7, Event::Text { text: "d".into() });
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::Text { text: "e".into() });
    assert_eq!(replies(&t), ["abcd", "e"]);
}

#[test]
fn opening_the_window_again_shows_the_same_chats() {
    let start = || Event::Started {
        folder: "/work/app".into(),
        program: String::new(),
        chat: Some(70),
        resume: None,
        findings: vec![],
        notes: false,
        mode: Mode::Ask,
        team: Team::Alone,
    };
    let mut t = Test::new();
    t.event(7, start());
    t.event(7, Event::Loaded { session: "abc".into(), version: "1".into(), mode: "default".into() });
    t.event(7, Event::Said { text: "one".into() });
    t.event(7, Event::Ended { code: None });
    t.event(8, start());
    t.event(8, Event::Said { text: "two".into() });
    t.event(8, Event::Card(card(1)));
    t.event(8, Event::Said { text: "three".into() });
    let c: Vec<_> = t.m.chats.iter().filter(|c| !c.items.is_empty()).collect();
    assert_eq!(
        (c.len(), c[0].thread, c[0].title(), c[0].status),
        (1, Some(8), "one".into(), Status::Waiting)
    );
    // One whose beginning is no longer there says so.
    t.event(9, Event::Text { text: "rest".into() });
    assert!(matches!(t.m.chats.last().unwrap().items[0], Item::Note(_)));
}

#[test]
fn the_same_number_in_another_thread_is_another_card() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.now += SETTLE;
    t.m.answer(6, 1, true, t.now);
    assert!(t.m.out.is_empty());
    t.m.answer(7, 1, true, t.now);
    assert!(matches!(t.asks().1, Request::Allow { thread: 7, card: 1, then: None }));
}

#[test]
fn a_folder_goes_only_to_a_chat_that_has_not_begun() {
    let mut t = Test::running();
    let id = t.m.selected.unwrap();
    t.event(7, Event::Ended { code: Some(0) });
    t.m.folder(id, "/other");
    assert_eq!(t.m.chat().unwrap().folder, "/work/app");
}

#[test]
fn a_double_click_on_stop_everything_does_not_resume() {
    let mut t = Test::running();
    let stopped = |t: &mut Test| {
        let s = State { number: t.event, stopped: true, ..State::default() };
        t.m.receive(Message::State(s), t.now);
    };
    stopped(&mut t);
    t.m.resume(t.now);
    assert!(t.m.out.is_empty());
    t.now += SETTLE;
    stopped(&mut t);
    t.m.resume(t.now);
    assert!(matches!(t.asks().1, Request::Resume {}));
}

#[test]
fn what_was_hidden_cannot_be_allowed_the_moment_it_shows() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.now += SETTLE;
    assert!(t.m.may_allow(t.now));
    t.m.uncovered(t.now);
    assert!(!t.m.may_allow(t.now));
}

#[test]
fn a_chat_that_ends_before_its_start_is_answered_can_go_on() {
    let started = || Event::Started {
        folder: "/work/app".into(),
        program: String::new(),
        chat: Some(70),
        resume: None,
        findings: vec![],
        notes: false,
        mode: Mode::Ask,
        team: Team::Alone,
    };
    let mut t = Test::new();
    // Once, and once more after that.
    for thread in [8, 9] {
        assert!(t.m.say("hello"));
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Look(look(true))));
        let (id, _) = t.asks();
        t.event(thread, started());
        t.event(thread, Event::Ended { code: Some(1) });
        t.answer(id, Ok(Reply::Started { thread, chat: Some(70) }));
        assert!(t.m.out.is_empty(), "nothing is said to a thread that has ended");
        let c = t.m.chat().unwrap();
        assert_eq!((t.m.chats.len(), c.thread, c.starting, c.draft.as_str()), (1, None, false, "hello"));
        assert!(matches!(c.items.last(), Some(Item::Note(n)) if n.contains("code 1")));
        t.m.draft("");
    }
}

#[test]
fn after_a_gap_a_reply_is_shown_once_and_apart() {
    let mut t = Test::running();
    t.event(7, Event::Text { text: "A".into() });
    t.event += 5;
    let began = t.event;
    t.event(7, Event::Text { text: "nd".into() });
    let mut now = thread(vec![]);
    now.reply = Some(proven_link::Reading { began, text: "second".into() });
    t.state(vec![now]);
    t.event(7, Event::Text { text: "!".into() });
    let text = |i: &Item| if let Item::Reply { text, .. } = i { Some(text.clone()) } else { None };
    assert_eq!(t.items().iter().filter_map(text).collect::<Vec<_>>(), ["A", "second!"]);
}

#[test]
fn another_background_process_with_the_same_process_number_is_heard() {
    let mut t = Test::running();
    t.event = 5000;
    t.event(7, Event::Text { text: "old".into() });
    t.m.disconnect();
    t.m.connect(1);
    t.event = 0;
    t.state(vec![]);
    let mut now = thread(vec![]);
    (now.thread, now.reply) = (9, Some(proven_link::Reading { began: 2, text: "new".into() }));
    t.event = 2;
    t.state(vec![now]);
    t.event(9, Event::Card(card(1)));
    assert_eq!(t.m.chats.last().unwrap().cards.len(), 1);
    assert!(t.items().contains(&Item::Reply { began: 0, text: "old".into() }), "what was there stays");
}

#[test]
fn a_chat_that_could_not_be_saved_says_so_when_it_goes_on() {
    let mut t = Test::new();
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Started { thread: 7, chat: None }));
    t.asks();
    t.event(7, Event::Said { text: "hello".into() });
    t.event(7, Event::Ended { code: Some(0) });
    t.m.say("more");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { chat: None, .. }));
    assert!(matches!(t.items().last(), Some(Item::Note(n)) if n.contains("is not saved")));
}

#[test]
fn a_reply_that_claude_will_not_remember_is_said_so() {
    let mut t = Test::new();
    t.event(7, Event::Text { text: "a reply".into() });
    t.event(7, Event::Ended { code: Some(0) });
    t.m.select(t.m.chats.last().unwrap().id, t.now);
    let id = t.m.selected.unwrap();
    t.m.chats.iter_mut().find(|c| c.id == id).unwrap().folder = "/work/app".into();
    t.m.say("more");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { chat: None, .. }));
    assert!(matches!(t.items().last(), Some(Item::Note(n)) if n.contains("is not saved")));
}

#[test]
fn a_chat_that_is_gone_goes_on_as_a_new_one() {
    // It says so even when only notes are above, because a note can stand for something that was said.
    for said in [false, true] {
        let mut t = Test::running();
        if !said {
            t.m.chats[0].items.clear();
        }
        t.event(7, Event::Ended { code: Some(1) });
        t.m.say("more");
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Look(look(true))));
        let (id, r) = t.asks();
        assert!(matches!(r, Request::Start { chat: Some(70), .. }));
        t.answer(id, Err(GONE));
        assert_eq!((t.m.problem.as_ref(), t.m.chat().unwrap().draft.as_str()), (None, ""));
        assert!(matches!(t.items().last(), Some(Item::Note(n)) if n.contains("is not saved")));
        let (id, r) = t.asks();
        assert!(matches!(r, Request::Start { chat: None, .. }));
        t.answer(id, Ok(Reply::Started { thread: 8, chat: Some(71) }));
        assert_eq!(t.asks().1, Request::Say { thread: 8, text: "more".into() });
        assert_eq!(t.m.chat().unwrap().saved, Some(71));
    }
    // Any other refusal leaves the chat as it is.
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(1) });
    t.m.say("more");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Err("Everything is stopped."));
    let c = t.m.chat().unwrap();
    assert_eq!((c.saved, c.draft.as_str()), (Some(70), "more"));
    assert!(t.m.out.is_empty());
}

#[test]
fn the_history_says_that_a_chat_is_gone_in_these_words() {
    use proven_history::{ChatId, Claude, History};
    let folder = std::env::temp_dir().join(format!("proven-window-gone-{}", std::process::id()));
    let claude = Claude { home: folder.join("claude"), temp: None };
    let mut h = History::open(&folder.join("history"), claude).unwrap();
    let chat = h.begin(1, None, &folder).unwrap();
    h.record(1, proven_history::Event::Ended).unwrap();
    h.delete(chat).unwrap();
    for id in [chat, ChatId(99)] {
        assert_eq!(h.reopen(id, &folder).unwrap_err().to_string(), GONE);
        assert_eq!(h.recover(id).unwrap_err().to_string(), GONE);
    }
    drop(h);
    std::fs::remove_dir_all(&folder).unwrap();
}

fn saved(chat: u64, title: &str) -> proven_link::Chat {
    proven_link::Chat { chat, title: title.into(), folder: "/work/app".into(), changed: 0, team: Team::Alone }
}

/// Connected, with two saved chats, of which 5 was used last.
fn with_saved() -> Test {
    let now = Instant::now();
    let mut t = Test { m: Model::default(), now, asked: 0, event: 0 };
    t.m.new_chat(now);
    t.m.connect(1);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Chats(vec![saved(5, "five"), saved(3, "three")])));
    t
}

#[test]
fn a_saved_chat_is_listed_opened_and_continued() {
    use proven_link::{Entry, Kind};
    let mut t = with_saved();
    assert!(t.m.out.is_empty(), "what is in them is not asked for yet");
    let titles = |t: &Test| t.m.chats.iter().rev().map(|c| c.title()).collect::<Vec<_>>();
    assert_eq!(titles(&t), ["app", "five", "three"]);
    t.m.open(3, t.now);
    let (id, r) = t.asks();
    assert_eq!(r, Request::Entries { chat: 3, before: None, most: PAGE });
    assert!(!t.m.say("too early"));
    let entry = |entry, kind, text: &str| Entry { entry, kind, at: 0, text: text.into() };
    let page = (100..100 + u64::from(PAGE)).map(|n| entry(n, Kind::Said, "hi")).collect();
    t.answer(id, Ok(Reply::Entries(page)));
    assert_eq!((t.items().len(), &t.items()[0]), (PAGE as usize + 1, &Item::Earlier(100)));
    t.m.open_tool(0);
    t.m.open_tool(0);
    let (id, r) = t.asks();
    assert_eq!(r, Request::Entries { chat: 3, before: Some(100), most: PAGE });
    t.answer(id, Ok(Reply::Entries(vec![entry(1, Kind::Said, "first"), entry(2, Kind::Denied, "Bash\n{}")])));
    assert_eq!((t.items().len(), &t.items()[0]), (PAGE as usize + 2, &Item::Said("first".into())));
    assert!(
        matches!(&t.items()[1], Item::Tool { tool, details, allowed: Some(false), .. } if tool == "Bash" && details == "{}")
    );
    // Saying something goes on with it, and moves it up.
    assert!(t.m.say("more"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { chat: Some(3), .. }));
    let started = Event::Started {
        folder: "/work/app".into(),
        program: String::new(),
        chat: Some(3),
        resume: None,
        findings: vec![],
        notes: false,
        mode: Mode::Ask,
        team: Team::Alone,
    };
    t.event(9, started);
    t.event(9, Event::Said { text: "more".into() });
    assert_eq!(titles(&t), ["three", "app", "five"]);
    // A press on "New chat" never opens a saved one.
    t.m.new_chat(t.now);
    assert!(t.m.chat().unwrap().saved.is_none());
}

#[test]
fn what_cannot_be_loaded_can_be_tried_again() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Err("The disk is slow."));
    assert_eq!(t.m.chat().unwrap().loaded, Loaded::No);
    t.m.open(5, t.now);
    t.asks();
    t.m.disconnect();
    t.m.connect(1);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Chats(vec![saved(5, "five")])));
    assert!(matches!(t.asks().1, Request::Entries { chat: 5, .. }));
}

#[test]
fn a_saved_chat_that_runs_elsewhere_is_shown_once() {
    let mut t = with_saved();
    let mut now = thread(vec![card(1)]);
    now.chat = Some(5);
    t.state(vec![now]);
    let same: Vec<_> = t.m.chats.iter().filter(|c| c.saved == Some(5)).collect();
    assert_eq!((same.len(), same[0].thread, same[0].cards.len()), (1, Some(7), 1));
    assert!(matches!(same[0].items[0], Item::Note(_)));
}

#[test]
fn only_the_newest_words_are_looked_for() {
    let mut t = with_saved();
    t.m.search("f");
    let (id, _) = t.asks();
    t.m.search("fo");
    t.m.search("four");
    assert!(t.m.out.is_empty());
    let four = proven_link::Found { chat: saved(4, "four"), entry: Some((8, "number four".into())) };
    t.answer(id, Ok(Reply::Found(vec![])));
    let (id, r) = t.asks();
    assert_eq!(r, Request::Search { words: "four".into(), most: 50 });
    t.answer(id, Ok(Reply::Found(vec![four])));
    // It was not in the list.
    t.m.open(4, t.now);
    assert!(matches!(t.asks().1, Request::Entries { chat: 4, .. }));
    t.m.search("");
    assert!(t.m.found.is_empty());
}

#[test]
fn a_chat_is_deleted_only_when_the_person_means_it() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    t.asks();
    t.m.delete(t.now);
    t.m.ask_delete(t.now);
    // The second half of a double click.
    t.m.delete(t.now);
    assert!(t.m.out.is_empty());
    t.now += SETTLE;
    t.m.open(3, t.now);
    t.asks();
    t.m.delete(t.now);
    assert!(t.m.out.is_empty(), "the question was about another chat");
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    let (id, r) = t.asks();
    assert_eq!(r, Request::DeleteChat { chat: 3 });
    t.answer(id, Ok(Reply::Deleted { left: vec!["a file".into()] }));
    assert!(t.m.chats.iter().all(|c| c.saved != Some(3)) && t.m.chat().is_some());
    assert!(matches!(t.m.deleted[..], [(_, Some(3))]), "its notification goes too");
    assert!(t.m.problem.as_deref().unwrap().contains("a file"));
    // Not while Claude works in it.
    let mut t = Test::running();
    t.m.ask_delete(t.now);
    assert_eq!(t.m.deleting(t.now), None);
    // One that waits for the person ends first.
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    assert!(!t.m.say("wait"));
    let (id, r) = t.asks();
    assert_eq!(r, Request::End { thread: 7 });
    t.answer(id, Ok(Reply::Done {}));
    assert!(t.m.out.is_empty());
    t.event(7, Event::Ended { code: Some(0) });
    assert_eq!(t.asks().1, Request::DeleteChat { chat: 70 });
}

#[test]
fn a_new_name_shows_once_it_is_saved() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    t.asks();
    t.m.rename("  ");
    t.m.rename(" better ");
    let (id, r) = t.asks();
    assert_eq!(r, Request::RenameChat { chat: 5, title: "better".into() });
    assert_eq!(t.m.chat().unwrap().title(), "five");
    t.answer(id, Ok(Reply::Done {}));
    assert_eq!(t.m.chat().unwrap().title(), "better");
}

fn said(entry: u64, text: &str) -> proven_link::Entry {
    proven_link::Entry { entry, kind: proven_link::Kind::Said, at: 0, text: text.into() }
}
fn started(chat: u64) -> Event {
    Event::Started {
        folder: "/work/app".into(),
        program: String::new(),
        chat: Some(chat),
        resume: None,
        findings: vec![],
        notes: false,
        mode: Mode::Ask,
        team: Team::Alone,
    }
}

#[test]
fn a_chat_that_goes_on_without_this_window_is_shown_whole() {
    let mut t = Test { m: Model::default(), now: Instant::now(), asked: 0, event: 0 };
    t.m.connect(1);
    let (list, _) = t.asks();
    // What this window hears again comes before the list.
    t.event(9, started(5));
    t.event(9, Event::Said { text: "new".into() });
    t.answer(list, Ok(Reply::Chats(vec![saved(5, "five")])));
    assert_eq!(t.m.chats.len(), 1);
    t.m.open(5, t.now);
    assert!(t.m.out.is_empty(), "not while Claude works in it");
    t.event(9, Event::Text { text: "reply".into() });
    t.event(9, Event::TurnEnded { ok: true, reason: String::new() });
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Entries { chat: 5, before: None, .. }));
    // Something happens before the answer, so it is asked for again.
    t.event(9, Event::Said { text: "newer".into() });
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old"), said(2, "new")])));
    assert!(t.m.out.is_empty() && t.items().contains(&Item::Said("newer".into())));
    t.event(9, Event::TurnEnded { ok: false, reason: "tired".into() });
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old"), said(2, "new"), said(3, "newer")])));
    let one = |s: &str| Item::Said(s.into());
    // The reply that this window heard is kept, although the answer above left it out.
    assert!(matches!(&t.items()[2], Item::Reply { text, .. } if text == "reply"));
    assert_eq!((&t.items()[..2], &t.items()[3]), (&[one("old"), one("new")][..], &one("newer")));
    assert_eq!(t.items()[4..], [Item::Note("Stopped: tired".into())]);
}

#[test]
fn nothing_can_be_lost_in_a_chat_that_is_being_deleted() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![])));
    let delete = |t: &mut Test| {
        t.m.ask_delete(t.now);
        t.now += SETTLE;
        t.m.delete(t.now);
        t.asks().0
    };
    let id = delete(&mut t);
    assert!(!t.m.say("wait"));
    t.m.rename("x");
    t.m.ask_delete(t.now);
    assert!(t.m.out.is_empty() && t.m.deleting(t.now).is_none());
    // It could not be deleted, so it can be used again.
    t.answer(id, Err("The disk is slow."));
    let id = delete(&mut t);
    // Another window was faster.
    t.answer(id, Err(GONE));
    assert!(t.m.chats.iter().all(|c| c.saved != Some(5)));
}

#[test]
fn a_search_typed_too_early_is_done_after_connecting() {
    let mut t = Test { m: Model::default(), now: Instant::now(), asked: 0, event: 0 };
    t.m.search("word");
    assert!(!t.m.searched);
    t.m.connect(1);
    assert!(t.m.out.iter().any(|(r, _)| matches!(r, Request::Search { .. })));
}

#[test]
fn a_chat_whose_start_was_missed_is_shown_once() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old")])));
    t.m.draft("typed");
    t.event(8, Event::Text { text: "a".into() });
    let mut now = thread(vec![]);
    (now.thread, now.chat) = (8, Some(5));
    t.state(vec![now]);
    let same: Vec<_> = t.m.chats.iter().filter(|c| c.saved == Some(5)).collect();
    assert_eq!((same.len(), same[0].draft.as_str(), same[0].thread), (1, "typed", Some(8)));
    assert_eq!(t.m.chat().unwrap().saved, Some(5));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old"), said(2, "a")])));
    assert_eq!(t.items(), [Item::Said("old".into()), Item::Said("a".into())]);
}

#[test]
fn a_chat_continued_before_it_was_loaded_shows_nothing_twice() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Err("busy"));
    assert!(t.m.say("more"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Started { thread: 9, chat: Some(5) }));
    t.asks();
    t.event(9, started(5));
    t.event(9, Event::Said { text: "more".into() });
    t.event(9, Event::TurnEnded { ok: true, reason: String::new() });
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old"), said(2, "more")])));
    assert_eq!(t.items(), [Item::Said("old".into()), Item::Said("more".into())]);
}

#[test]
fn what_a_state_skips_is_loaded_again() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "one")])));
    let mut now = thread(vec![]);
    now.chat = Some(5);
    t.event = 1;
    t.state(vec![now.clone()]);
    // An old page is on its way when this window misses something.
    t.m.chats.iter_mut().find(|c| c.saved == Some(5)).unwrap().items.insert(0, Item::Earlier(1));
    t.m.open_tool(0);
    let (old, _) = t.asks();
    t.event = 9;
    t.state(vec![now]);
    let (id, _) = t.asks();
    t.answer(old, Ok(Reply::Entries(vec![said(0, "zero")])));
    assert!(!t.items().contains(&Item::Said("zero".into())), "too old");
    t.answer(id, Ok(Reply::Entries(vec![said(1, "one"), said(2, "two")])));
    assert_eq!(t.items(), [Item::Said("one".into()), Item::Said("two".into())]);
}

#[test]
fn a_deletion_that_was_cut_short_is_known() {
    let mut t = Test::running();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    assert!(t.m.busy_deleting());
    t.asks();
    t.m.disconnect();
    assert!(!t.m.busy_deleting());
    assert!(matches!(t.items().last(), Some(Item::Note(n)) if n.starts_with("This chat was not deleted.")));
}

/// Chat 70, in which Claude waits, after "Delete for good".
fn deleting() -> (Test, u64) {
    let mut t = Test::running();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    let (id, _) = t.asks();
    (t, id)
}

#[test]
fn a_chat_that_ends_by_itself_is_still_deleted() {
    let (mut t, end) = deleting();
    t.event(7, Event::Ended { code: Some(1) });
    let (delete, _) = t.asks();
    t.answer(end, Err("That thread is no longer running."));
    assert!(t.m.busy_deleting() && t.m.problem.is_none() && !t.m.say("wait"));
    t.answer(delete, Ok(Reply::Deleted { left: vec![] }));
    assert!(t.m.chats.iter().all(|c| c.saved != Some(70)));
}

#[test]
fn a_deletion_without_an_answer_is_looked_up() {
    for gone in [true, false] {
        let (mut t, _) = deleting();
        t.event(7, Event::Ended { code: Some(0) });
        t.asks();
        t.m.disconnect();
        let unsure = |t: &Test| matches!(t.items().last(), Some(Item::Note(n)) if n.contains("not known"));
        assert!(unsure(&t));
        t.m.connect(1);
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Chats(vec![])));
        let (id, r) = t.asks();
        assert!(matches!(r, Request::Entries { chat: 70, .. }));
        t.answer(id, if gone { Err(GONE) } else { Ok(Reply::Entries(vec![said(1, "hello")])) });
        assert_eq!(t.m.chats.iter().any(|c| c.saved == Some(70)), !gone);
        assert!(!unsure(&t) && t.m.problem.is_none());
    }
}

#[test]
fn a_chat_deleted_elsewhere_goes_but_not_what_is_being_typed() {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.m.draft("typed");
    t.answer(id, Err(GONE));
    let c = t.m.chat().unwrap();
    assert_eq!((c.saved, c.draft.as_str(), c.items.len()), (None, "typed", 1));
    t.m.open(3, t.now);
    let (id, _) = t.asks();
    t.answer(id, Err(GONE));
    assert!(t.m.chats.iter().all(|c| c.saved != Some(3)));
}

#[test]
fn hidden_characters_do_not_hide_what_was_heard() {
    let mut t = with_saved();
    t.event(9, started(5));
    t.event(9, Event::Said { text: "good \u{2764}\u{fe0f}\r\nyes".into() });
    t.event(9, Event::Tool { call: "c".into(), tool: "Read".into(), details: String::new() });
    t.m.open(5, t.now);
    t.event(9, Event::TurnEnded { ok: true, reason: String::new() });
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "old"), said(2, "good \u{2764}<U+FE0F>\nyes")])));
    assert_eq!(t.items().len(), 3);
    assert!(matches!(t.items()[2], Item::Tool { .. }));
}

#[test]
fn nothing_new_begins_while_the_window_closes() {
    let mut t = with_saved();
    t.m.new_chat(t.now);
    let id = t.m.selected.unwrap();
    t.m.folder(id, "/work/app");
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    t.m.start_nothing();
    assert!(t.m.out.is_empty());
}

/// Chat 5 selected, with a request for what is in it on its way.
fn asked_for() -> (Test, u64) {
    let mut t = with_saved();
    t.m.open(5, t.now);
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Entries { chat: 5, .. }));
    (t, id)
}

#[test]
fn an_old_answer_does_not_remove_a_chat_that_went_on() {
    let (mut t, old) = asked_for();
    t.event(9, started(5));
    t.event(9, Event::Said { text: "hello".into() });
    t.event(9, Event::TurnEnded { ok: true, reason: String::new() });
    t.answer(old, Err(GONE));
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Entries { chat: 5, .. }));
    t.answer(id, Ok(Reply::Entries(vec![said(1, "hello")])));
    assert!(t.items().contains(&Item::Said("hello".into())));
}

#[test]
fn a_chat_that_failed_before_anything_was_said_keeps_the_reason() {
    let mut t = with_saved();
    t.event(9, started(5));
    t.event(9, Event::Ended { code: Some(1) });
    t.m.open(5, t.now);
    let (id, _) = t.asks();
    t.answer(id, Err(GONE));
    let c = t.m.chat().unwrap();
    assert!(c.saved.is_none() && t.m.problem.is_none());
    assert!(
        matches!(t.items(), [Item::Note(n), Item::Note(gone)] if n.contains("code 1") && gone == GONE),
        "{:?}",
        t.items()
    );
}

#[test]
fn a_deleted_chat_is_asked_for_again_when_a_start_is_refused() {
    let mut t = with_saved();
    t.event(9, started(5));
    t.event(9, Event::Ended { code: Some(0) });
    t.m.open(5, t.now);
    let (first, _) = t.asks();
    assert!(t.m.say("go on"));
    let (look_id, _) = t.asks();
    t.answer(first, Err(GONE));
    assert!(t.m.out.is_empty());
    t.answer(look_id, Ok(Reply::Look(look(false))));
    t.m.do_not_trust();
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Entries { chat: 5, .. }));
    t.answer(id, Err(GONE));
    let c = t.m.chat().unwrap();
    assert_eq!((c.saved, c.draft.as_str()), (None, "go on"));
}

#[test]
fn what_is_here_of_a_deleted_chat_stays_when_the_person_goes_on() {
    let mut t = with_saved();
    t.event(9, started(5));
    t.event(9, Event::Said { text: "old".into() });
    t.event(9, Event::Ended { code: Some(0) });
    t.m.open(5, t.now);
    let (entries, _) = t.asks();
    assert!(t.m.say("go on"));
    let (id, _) = t.asks();
    t.answer(entries, Err(GONE));
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Err(GONE));
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Start { chat: None, .. }));
    t.answer(id, Ok(Reply::Started { thread: 10, chat: Some(71) }));
    t.asks();
    t.event(10, Event::Said { text: "go on".into() });
    t.event(10, Event::TurnEnded { ok: true, reason: String::new() });
    assert!(t.m.out.is_empty(), "what is saved does not replace it");
    assert!(t.items().contains(&Item::Said("old".into())));
}

#[test]
fn a_start_refused_because_the_chat_is_gone_settles_what_was_not_known() {
    let (mut t, _) = deleting();
    t.event(7, Event::Said { text: "after a part that is not here".into() });
    t.event(7, Event::Ended { code: Some(0) });
    t.asks();
    let earlier = t.items().len();
    t.m.chats[0].items.insert(0, Item::Note("The earlier part of this chat is not shown yet.".into()));
    t.m.disconnect();
    t.m.connect(1);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Chats(vec![])));
    let (entries, _) = t.asks();
    assert!(t.m.say("go on"));
    let (id, _) = t.asks();
    t.answer(entries, Err(GONE));
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Err(GONE));
    let notes = |w: &str| t.items().iter().any(|i| matches!(i, Item::Note(n) if n.contains(w)));
    assert!(!notes("not known") && !notes("not shown yet") && notes("does not know what is above"));
    assert!(
        matches!(&t.items()[0], Item::Note(n) if n.contains("missing here")),
        "a missing part is still told"
    );
    assert_eq!(t.items().len(), earlier + 3);
}

fn note(note: u64, status: NoteStatus, replaces: Option<u64>) -> Note {
    let text = Some(format!("text {note}"));
    Note { note, text, from: Author::Chat(Some(70)), at: 0, status, replaces, replaced_by: None }
}

impl Test {
    /// The page with shared notes, which holds these.
    fn notes(notes: Vec<Note>) -> Self {
        let mut t = Self::running();
        t.m.open_notes(t.now);
        t.lists(notes);
        t
    }
    /// Answers the one request there is, which is for all notes.
    fn lists(&mut self, notes: Vec<Note>) {
        let (id, r) = self.asks();
        assert_eq!(r, Request::Notes { folder: "/work/app".into() });
        self.answer(id, Ok(Reply::Notes(notes)));
    }
    fn on_notes(&mut self, f: impl FnOnce(&mut proven_window::notes::Notes, Instant)) {
        let now = self.now;
        self.m.on_notes(|n| f(n, now));
    }
    /// Which note the person is asked about.
    fn asked_about(&self) -> Option<(u64, usize)> {
        self.m.notes.waiting().map(|(n, count)| (n.note, count))
    }
}

#[test]
fn a_waiting_note_is_shared_only_after_it_was_on_the_screen() {
    use NoteStatus::{InUse, Waiting};
    let mut t = Test::notes(vec![note(1, InUse, None), note(2, Waiting, Some(1)), note(3, Waiting, None)]);
    assert_eq!(t.asked_about(), Some((2, 2)));
    t.on_notes(|n, now| n.approve(2, now));
    assert!(t.m.out.is_empty(), "it has only just come up");
    t.now += SETTLE;
    t.on_notes(|n, now| n.approve(3, now));
    assert!(t.m.out.is_empty(), "that one is not on the screen");
    t.on_notes(|n, now| n.approve(2, now));
    t.on_notes(|n, now| n.approve(2, now));
    let (id, r) = t.asks();
    let folder = "/work/app".to_owned();
    assert_eq!(r, Request::ApproveNote { folder, note: 2, replaces: Some(1), text: None });
    t.answer(id, Ok(Reply::NoteSaved { note: 2 }));
    // The list on the screen is old until the new one is here.
    t.now += SETTLE;
    t.on_notes(|n, now| n.approve(2, now));
    t.lists(vec![note(1, NoteStatus::Replaced, None), note(2, InUse, Some(1)), note(3, Waiting, None)]);
    assert_eq!(t.asked_about(), Some((3, 1)));
    assert_eq!(t.m.notes.in_use().map(|n| n.note).collect::<Vec<_>>(), [2]);
    // The second half of a double click.
    t.on_notes(|n, now| n.approve(3, now));
    assert!(t.m.out.is_empty());
}

#[test]
fn a_waiting_note_can_be_left_for_later() {
    use NoteStatus::Waiting;
    let mut t = Test::notes(vec![note(1, Waiting, None), note(2, Waiting, None)]);
    t.now += SETTLE;
    t.on_notes(|n, now| n.later(1, now));
    assert_eq!(t.asked_about(), Some((2, 2)));
    t.on_notes(|n, now| n.approve(2, now));
    assert!(t.m.out.is_empty(), "it has only just come up");
    t.on_notes(|n, now| n.later(2, now));
    assert_eq!(t.asked_about(), Some((1, 2)));
}

#[test]
fn a_note_is_deleted_as_it_was_shown_and_only_after_a_question() {
    use NoteStatus::{InUse, Waiting};
    let mut t = Test::notes(vec![note(1, InUse, None), note(2, Waiting, None)]);
    t.now += SETTLE;
    t.on_notes(|n, now| n.ask_remove(1, now));
    t.on_notes(|n, now| n.remove(now));
    assert!(t.m.out.is_empty(), "the question has only just come up");
    t.now += SETTLE;
    t.on_notes(|n, now| n.approve(2, now));
    assert!(t.m.out.is_empty(), "the question hides that one");
    t.on_notes(|n, now| n.remove(now));
    let (id, r) = t.asks();
    assert_eq!(r, Request::RemoveNote { folder: "/work/app".into(), note: 1, status: InUse });
    t.answer(id, Err("This note changed since it was shown. Look at it again."));
    assert!(t.m.problem.is_some());
    t.lists(vec![note(1, InUse, None)]);
    // It changes while the person is asked.
    t.on_notes(|n, now| n.ask_remove(1, now));
    t.state(vec![]);
    t.lists(vec![note(1, NoteStatus::Replaced, None), note(3, InUse, Some(1))]);
    assert!(t.m.notes.removing().is_none());
}

#[test]
fn what_the_person_writes_stays_until_it_is_saved() {
    use NoteStatus::{InUse, Waiting};
    let mut t = Test::notes(vec![note(1, InUse, None), note(2, Waiting, None)]);
    t.on_notes(|n, now| n.write(None, now));
    t.on_notes(|n, _| n.typed(" mine "));
    // Looking at something else keeps it.
    let id = t.m.selected.unwrap();
    t.m.select(id, t.now);
    assert_eq!(t.m.notes.folder(), None);
    t.m.open_notes(t.now);
    t.lists(vec![note(1, InUse, None), note(2, Waiting, None)]);
    t.now += SETTLE;
    t.on_notes(|n, now| n.save(now));
    let (id, r) = t.asks();
    assert_eq!(r, Request::SaveNote { folder: "/work/app".into(), text: "mine".into(), replaces: None });
    t.on_notes(|n, _| n.typed("too late"));
    t.answer(id, Err("Not saved: this looks like a password."));
    assert_eq!(t.m.notes.writing().unwrap().text, " mine ");
    t.lists(vec![note(1, InUse, None), note(2, Waiting, None)]);
    t.now += SETTLE;
    t.on_notes(|n, now| n.save(now));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::NoteSaved { note: 3 }));
    assert!(t.m.notes.writing().is_none());
    t.lists(vec![note(1, InUse, None), note(2, Waiting, None)]);
    // A better version of one that is in use, and of one that waits.
    for (which, request) in [
        (1, Request::SaveNote { folder: "/work/app".into(), text: "text 1".into(), replaces: Some(1) }),
        (
            2,
            Request::ApproveNote {
                folder: "/work/app".into(),
                note: 2,
                replaces: None,
                text: Some("text 2".into()),
            },
        ),
    ] {
        t.on_notes(|n, now| n.write(Some(which), now));
        t.now += SETTLE;
        t.on_notes(|n, now| n.save(now));
        let (id, r) = t.asks();
        assert_eq!(r, request);
        t.answer(id, Ok(Reply::NoteSaved { note: 4 }));
        t.lists(vec![note(1, InUse, None), note(2, Waiting, None)]);
    }
}

#[test]
fn a_note_that_changes_while_the_person_writes_becomes_a_new_one() {
    let mut t = Test::notes(vec![note(1, NoteStatus::Waiting, None)]);
    t.on_notes(|n, now| n.write(Some(1), now));
    t.on_notes(|n, _| n.typed("better"));
    t.state(vec![]);
    t.lists(vec![note(1, NoteStatus::InUse, None)]);
    let w = t.m.notes.writing().unwrap();
    assert_eq!((w.text.as_str(), &w.changes), ("better", &None));
    assert!(t.m.problem.is_some());
}

#[test]
fn a_lost_connection_does_not_lose_or_repeat_anything_about_notes() {
    let mut t = Test::notes(vec![note(1, NoteStatus::Waiting, None)]);
    t.on_notes(|n, now| n.write(None, now));
    t.on_notes(|n, _| n.typed("mine"));
    t.now += SETTLE;
    t.on_notes(|n, now| n.save(now));
    t.asks();
    t.m.disconnect();
    assert!(t.m.out.is_empty() && !t.m.may_change_notes(t.now + SETTLE));
    // The button can still be pressed for a moment.
    t.now += SETTLE;
    t.on_notes(|n, now| n.save(now));
    let w = t.m.notes.writing().unwrap();
    assert!(w.text == "mine" && !w.saving);
    t.m.connect(1);
    let asked: Vec<_> = t.m.out.iter().map(|(r, _)| r).collect();
    assert!(matches!(asked[..], [Request::Chats { .. }, Request::Notes { .. }]), "{asked:?}");
}

#[test]
fn a_change_during_a_request_for_notes_is_asked_for_again() {
    let mut t = Test::notes(vec![]);
    t.state(vec![]);
    let (id, _) = t.asks();
    t.state(vec![]);
    assert!(t.m.out.is_empty(), "one at a time");
    t.answer(id, Ok(Reply::Notes(vec![])));
    t.lists(vec![note(1, NoteStatus::Waiting, None)]);
    assert_eq!(t.asked_about(), Some((1, 1)));
}

#[test]
fn waiting_notes_are_found_in_every_folder() {
    let mut t = Test::running();
    let state = |t: &mut Test, folders: &[&str]| {
        let notes_waiting = folders.iter().map(|f| ((*f).to_owned(), 1)).collect();
        let s = State { number: t.event, notes_waiting, threads: vec![thread(vec![])], ..State::default() };
        t.m.receive(Message::State(s), t.now);
        t.m.out.clear();
    };
    state(&mut t, &["/a", "/work/app", "/z"]);
    for folder in ["/work/app", "/z", "/a", "/work/app"] {
        t.m.open_waiting(t.now);
        assert_eq!(t.m.notes.folder(), Some(folder));
    }
    t.m.close_notes(t.now);
    state(&mut t, &["/z"]);
    t.m.open_waiting(t.now);
    assert_eq!(t.m.notes.folder(), Some("/z"));
}

#[test]
fn a_chat_shows_when_claude_gets_notes() {
    let mut t = Test::running();
    t.event(7, Event::Notes { notes: vec![1, 2] });
    t.event(7, Event::Said { text: "next".into() });
    t.event(7, Event::Said { text: "last".into() });
    let last = t.items().iter().rev().take(3).collect::<Vec<_>>();
    assert!(matches!(last[1], Item::Note(n) if n.contains("new in the shared notes")), "{last:?}");
}

#[test]
fn notes_that_cannot_be_read_are_not_asked_for_over_and_over() {
    let mut t = Test::notes(vec![note(1, NoteStatus::Waiting, None)]);
    t.state(vec![]);
    let (id, _) = t.asks();
    t.answer(id, Err("Still busy with earlier requests. Try again."));
    t.state(vec![]);
    assert!(t.m.out.is_empty());
    assert!(t.m.notes.failing() && t.asked_about().is_some(), "what was there stays");
    t.now += SETTLE;
    assert!(!t.m.may_change_notes(t.now), "it may be old");
    t.on_notes(|n, _| n.ask());
    t.lists(vec![note(1, NoteStatus::Waiting, None)]);
    assert!(t.m.may_change_notes(t.now));
}

#[test]
fn a_question_that_was_hidden_has_only_just_come_up() {
    let mut t = Test::running();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    // About was in front of it.
    t.m.uncovered(t.now);
    assert_eq!(t.m.deleting(t.now), Some(false));
    t.m.open_notes(t.now);
    t.m.close_notes(t.now);
    assert_eq!(t.m.deleting(t.now), None);
}

#[test]
fn there_is_one_request_for_notes_at_a_time() {
    for refused in [false, true] {
        let mut t = Test::running();
        t.m.open_notes(t.now);
        let (first, _) = t.asks();
        t.m.close_notes(t.now);
        t.m.open_notes(t.now);
        assert!(t.m.out.is_empty());
        t.now += SETTLE;
        t.answer(first, if refused { Err("Still busy.") } else { Ok(Reply::Notes(vec![])) });
        assert!(!t.m.may_change_notes(t.now), "the answer can be from before the page was opened");
        t.lists(vec![note(2, NoteStatus::Waiting, None)]);
        assert_eq!(t.asked_about(), Some((2, 1)));
        assert!(!t.m.notes.failing() && t.m.may_change_notes(t.now + SETTLE));
        // Nobody looks when the answer comes, and later somebody does.
        t.state(vec![]);
        let (id, _) = t.asks();
        t.m.close_notes(t.now);
        t.answer(id, Ok(Reply::Notes(vec![])));
        t.m.open_notes(t.now);
        assert!(!t.m.notes.loaded());
        t.lists(vec![]);
    }
}

/// Three saved chats in two folders, newest first, next to an empty new one.
fn some_chats() -> Test {
    let mut t = Test { m: Model::default(), now: Instant::now(), asked: 0, event: 0 };
    t.m.new_chat(t.now);
    t.m.connect(1);
    let (id, _) = t.asks();
    let chat = |chat, title: &str, folder: &str| proven_link::Chat {
        chat,
        title: title.into(),
        folder: folder.into(),
        changed: 0,
        team: Team::Alone,
    };
    let all = vec![chat(3, "c", "/work/site"), chat(2, "b", "/work/app"), chat(1, "a", "/work/site")];
    t.answer(id, Ok(Reply::Chats(all)));
    t
}

fn shown(t: &Test, p: &Prefs) -> Vec<String> {
    let line = |l| match l {
        Line::Heading(h) => format!("# {h}"),
        Line::Section(h) => format!("## {h}"),
        Line::Chat(c) => c.title(),
        Line::Nested(c) => format!("- {}", c.title()),
    };
    lines(&t.m.chats, p).into_iter().map(line).collect()
}

#[test]
fn the_list_has_pinned_chats_first_and_parts_for_folders() {
    let t = some_chats();
    let mut p = Prefs::default();
    assert_eq!(shown(&t, &p), ["# Recents", "c", "b", "a"], "the empty chat is not in it");
    p.pin(1, true);
    assert_eq!(shown(&t, &p), ["# Pinned", "a", "# Recents", "c", "b"]);
    p.by_folder = true;
    assert_eq!(shown(&t, &p), ["# Pinned", "a", "# site", "c", "# app", "b"]);
    p.pin(1, false);
    assert_eq!(shown(&t, &p), ["# site", "c", "a", "# app", "b"]);
    assert!(lines(&[], &p).is_empty());
}

#[test]
fn a_chat_can_be_put_in_a_section_of_its_own() {
    let t = some_chats();
    let mut p = Prefs::default();
    p.put(2, Some(" Work "));
    p.put(1, Some("Home"));
    assert_eq!(shown(&t, &p), ["## Work", "b", "## Home", "a", "# Recents", "c"]);
    // It is in one at most, and one with nothing in it stays until it is removed.
    p.put(2, Some("Home"));
    p.pin(3, true);
    assert_eq!(shown(&t, &p), ["# Pinned", "c", "## Work", "## Home", "b", "a"]);
    p.put(2, Some("  "));
    p.rename_section("Home", "Work");
    p.rename_section("Home", " ");
    p.rename_section("Home", "Family");
    p.remove_section("Work");
    assert_eq!(shown(&t, &p), ["# Pinned", "c", "## Family", "a", "# Recents", "b"]);
    p.remove_section("Family");
    assert_eq!(shown(&t, &p), ["# Pinned", "c", "# Recents", "b", "a"]);
}

#[test]
fn an_archived_chat_is_listed_when_asked_for_or_while_it_runs() {
    let mut t = some_chats();
    let mut p = Prefs::default();
    p.pin(3, true);
    p.archive(&[3, 1], true);
    assert_eq!(shown(&t, &p), ["# Recents", "b"]);
    p.show_archived = true;
    assert_eq!(shown(&t, &p), ["# Recents", "b", "# Archived", "c", "a"]);
    p.show_archived = false;
    t.m.chats.iter_mut().find(|c| c.saved == Some(1)).unwrap().thread = Some(9);
    assert_eq!(shown(&t, &p), ["# Recents", "b", "a"]);
    p.archive(&[2], true);
    p.archive(&[3], false);
    assert_eq!(shown(&t, &p), ["# Pinned", "c", "# Recents", "a"]);
    // The menu that shows them again needs a heading.
    t.m.chats.iter_mut().for_each(|c| c.thread = None);
    p.archive(&[1, 2, 3], true);
    assert_eq!(shown(&t, &p), ["# Recents"]);
}

#[test]
fn several_chats_can_be_deleted_after_one_question() {
    let mut t = some_chats();
    let id = |t: &Test, saved| t.m.chats.iter().find(|c| c.saved == Some(saved)).unwrap().id;
    let (a, b, c) = (id(&t, 1), id(&t, 2), id(&t, 3));
    t.m.pick(a);
    assert_eq!(t.m.picked, None, "not while nothing is being picked");
    t.m.pick_some(true);
    t.m.ask_delete(t.now);
    assert_eq!(t.m.deleting(t.now), None);
    for one in [a, b, c, b] {
        t.m.pick(one);
    }
    t.m.ask_delete(t.now);
    assert_eq!(t.m.to_delete(), ["c", "a"]);
    // What the question is about does not change, and a double click does not answer it.
    t.m.pick(b);
    t.m.delete(t.now);
    assert!(t.m.out.is_empty());
    t.now += SETTLE;
    t.m.delete(t.now);
    let asked: Vec<_> = t.m.out.drain(..).map(|(r, _)| r).collect();
    assert_eq!(asked, [Request::DeleteChat { chat: 1 }, Request::DeleteChat { chat: 3 }]);
    assert_eq!((t.m.picked.take(), t.m.deleting(t.now)), (None, None));
}

/// The background process refuses more than a few slow requests at once.
#[test]
fn many_chats_are_deleted_a_few_at_a_time() {
    let mut t = Test { m: Model::default(), now: Instant::now(), asked: 0, event: 0 };
    t.m.connect(1);
    let (id, _) = t.asks();
    let chat = |chat| proven_link::Chat {
        chat,
        title: "x".into(),
        folder: "/a".into(),
        changed: 0,
        team: Team::Alone,
    };
    t.answer(id, Ok(Reply::Chats((1..=20).rev().map(chat).collect())));
    t.m.pick_some(true);
    let all: Vec<u64> = t.m.chats.iter().filter(|c| c.saved.is_some()).map(|c| c.id).collect();
    assert_eq!(all.len(), 20);
    all.iter().for_each(|id| t.m.pick(*id));
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    let (mut asked, mut done) = (vec![], 0);
    let send = |t: &mut Test, asked: &mut Vec<u64>| {
        for (r, why) in std::mem::take(&mut t.m.out) {
            assert!(matches!(r, Request::DeleteChat { .. }));
            t.asked += 1;
            t.m.sent(t.asked, why);
            asked.push(t.asked);
        }
    };
    send(&mut t, &mut asked);
    while done < 15 {
        assert!(asked.len() - done <= 4 && t.m.busy_deleting());
        t.answer(asked[done], Ok(Reply::Deleted { left: vec![] }));
        done += 1;
        send(&mut t, &mut asked);
    }
    // The rest is not forgotten when the connection goes.
    t.m.disconnect();
    assert!(!t.m.busy_deleting());
    let left: Vec<_> = t.m.chats.iter().filter(|c| c.saved.is_some()).collect();
    assert_eq!(left.len(), 5);
    assert!(left.iter().all(|c| matches!(c.items.last(), Some(Item::Note(_)))));
}

#[test]
fn a_chat_in_which_claude_is_busy_is_not_put_away() {
    let mut t = Test::running();
    let id = t.m.selected.unwrap();
    t.m.pick_some(true);
    t.m.pick(id);
    t.m.ask_delete(t.now);
    assert_eq!(t.m.deleting(t.now), None);
    assert!(t.m.problem.take().unwrap().contains("busy"));
    assert!(t.m.archive(&[id], t.now).is_empty());
    assert!(t.m.problem.take().unwrap().contains("busy") && t.m.out.is_empty());
    // One that waits for the person ends.
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.out.clear();
    assert_eq!(t.m.archive(&[id], t.now), [70]);
    assert!(t.m.out.iter().any(|(r, _)| *r == Request::End { thread: 7 }));
    assert_ne!(t.m.selected, Some(id));
}

#[test]
fn the_person_is_told_when_claude_is_done_or_needs_them() {
    let mut t = Test::running();
    let id = t.m.selected.unwrap();
    assert_eq!(t.m.alerts, []);
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::TurnEnded { ok: false, reason: "tired".into() });
    assert_eq!(t.m.alerts, [], "what comes before the first state is old");
    let idle = |status| Thread { status, ..thread(vec![]) };
    t.state(vec![idle(Status::Idle)]);
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::TurnEnded { ok: false, reason: "tired".into() });
    assert_eq!(std::mem::take(&mut t.m.alerts), [(id, Alert::Done), (id, Alert::Stopped)]);
    // It ends by itself, first with nothing to do and then in the middle of something.
    for (text, alerts) in [(None, vec![]), (Some("go on"), vec![(id, Alert::Stopped)])] {
        t.state(vec![idle(Status::Idle)]);
        if let Some(text) = text {
            t.event(7, Event::Said { text: text.into() });
        }
        t.event(7, Event::Ended { code: Some(1) });
        assert_eq!(std::mem::take(&mut t.m.alerts), alerts);
    }
    // The same, when its end was missed.
    t.state(vec![idle(Status::Working)]);
    t.state(vec![]);
    assert_eq!(t.m.alerts, [(id, Alert::Stopped)]);
}

#[test]
fn the_next_chat_is_the_one_below_in_the_list() {
    let mut t = some_chats();
    let mut p = Prefs::default();
    p.pin(1, true);
    let list = order(&t.m.chats, &p);
    let mut seen = vec![];
    for by in [1, 1, 1, 1, -1] {
        t.m.step(by, &list, t.now);
        t.m.out.clear();
        seen.push(t.m.chat().unwrap().title());
    }
    assert_eq!(seen, ["a", "c", "b", "a", "b"]);
    t.m.step(1, &[], t.now);
    assert_eq!(t.m.chat().unwrap().title(), "b");
}

#[test]
fn a_new_chat_begins_in_the_folder_used_last() {
    let mut t = some_chats();
    assert_eq!(t.m.chat().unwrap().folder, "/work/site");
    // Not when the person chose one.
    let id = t.m.selected.unwrap();
    t.m.folder(id, "/other");
    t.m.disconnect();
    t.m.connect(1);
    let (id, _) = t.asks();
    let chat = proven_link::Chat {
        chat: 2,
        title: "b".into(),
        folder: "/work/app".into(),
        changed: 0,
        team: Team::Alone,
    };
    t.answer(id, Ok(Reply::Chats(vec![chat])));
    assert_eq!(t.m.chat().unwrap().folder, "/other");
}

#[test]
fn a_new_chat_follows_the_chat_that_was_open() {
    let mut t = some_chats();
    let go = |t: &mut Test, saved| {
        t.m.open(saved, t.now);
        t.m.out.clear();
        t.m.new_chat(t.now);
        t.m.chat().unwrap().folder.clone()
    };
    assert_eq!(go(&mut t, 2), "/work/app");
    t.m.new_chat(t.now);
    assert_eq!(t.m.chat().unwrap().folder, "/work/app", "a second press changes nothing");
    assert_eq!(go(&mut t, 1), "/work/site");
    let id = t.m.selected.unwrap();
    t.m.folder(id, "/other");
    assert_eq!(go(&mut t, 2), "/other", "the person chose it");
}

#[test]
fn a_new_chat_after_a_deletion_has_a_folder() {
    let mut t = some_chats();
    // The empty chat is used, so there is none.
    t.m.chats.retain(|c| !c.fresh());
    t.m.selected = None;
    t.m.new_chat(t.now);
    assert_eq!(t.m.chat().unwrap().folder, "/work/site");
}

#[test]
fn the_model_that_is_already_used_does_not_restart_a_chat() {
    let mut t = Test::running();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.choose_model("default");
    assert!(t.m.out.is_empty());
    t.m.choose_model("opus");
    assert!(matches!(t.asks().1, Request::End { thread: 7 }));
    // Going back has to be said, or the chat would stay with the last one.
    t.event(7, Event::Ended { code: None });
    t.m.choose_model("default");
    assert_eq!(t.m.chat().unwrap().model.as_deref(), Some("default"));
}

#[test]
fn a_chat_starts_with_the_chosen_model() {
    let mut t = Test::new();
    assert!(t.m.may_choose_model());
    t.m.choose_model("opus");
    assert!(t.m.out.is_empty());
    assert!(t.m.say("hello"));
    let (id, _) = t.asks();
    assert!(!t.m.may_choose_model(), "it is starting");
    t.answer(id, Ok(Reply::Look(look(true))));
    let (_, r) = t.asks();
    assert!(matches!(r, Request::Start { model: Some(m), .. } if m == "opus"));
    // The next new chat has it too.
    t.m.new_chat(t.now);
    assert_eq!(t.m.chat().unwrap().model.as_deref(), Some("opus"));
}

#[test]
fn another_model_waits_for_claude_and_then_restarts_the_chat() {
    let mut t = Test::running();
    t.m.choose_model("haiku");
    assert!(t.m.out.is_empty() && t.m.chat().unwrap().model.is_none(), "Claude is busy");
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    assert!(!t.m.may_choose_model(), "a card is open");
    t.event(7, Event::CardGone { card: 1 });
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.choose_model("haiku");
    let (id, r) = t.asks();
    assert_eq!(r, Request::End { thread: 7 });
    t.answer(id, Ok(Reply::Done {}));
    t.event(7, Event::Ended { code: None });
    // The same one again does nothing.
    t.m.choose_model("haiku");
    assert!(t.m.out.is_empty());
    assert!(t.m.say("go on"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (_, r) = t.asks();
    assert!(matches!(r, Request::Start { chat: Some(70), model: Some(m), .. } if m == "haiku"));
}

#[test]
fn what_is_said_while_the_model_changes_waits_for_it() {
    let begin = || {
        let mut t = Test::running();
        t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
        t.m.choose_model("opus");
        t.m.choose_model("haiku");
        let (id, r) = t.asks();
        assert_eq!(r, Request::End { thread: 7 }, "it ends only once");
        assert!(t.m.say("go on"));
        assert!(t.m.out.is_empty() && !t.m.say("more"));
        (t, id)
    };
    let goes_on = |t: &mut Test| {
        let (id, r) = t.asks();
        assert!(matches!(r, Request::Look { .. }));
        t.answer(id, Ok(Reply::Look(look(true))));
        assert!(matches!(t.asks().1, Request::Start { model: Some(m), .. } if m == "haiku"));
    };
    let (mut t, id) = begin();
    t.answer(id, Ok(Reply::Done {}));
    t.event(7, Event::Ended { code: None });
    goes_on(&mut t);
    // The end was not heard of, but it is not there any more.
    let (mut t, id) = begin();
    t.answer(id, Ok(Reply::Done {}));
    t.state(vec![]);
    goes_on(&mut t);
    // It could not end, so the words go back and nobody knows the model.
    let (mut t, id) = begin();
    t.answer(id, Err("no"));
    let c = t.m.chat().unwrap();
    assert_eq!((c.draft.as_str(), c.starting, &c.model), ("go on", false, &None));
}

#[test]
fn another_window_can_choose_the_model() {
    let mut t = Test::running();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.choose_model("haiku");
    t.asks();
    t.event(7, Event::Ended { code: None });
    let started = Event::Started {
        folder: "/work/app".into(),
        program: String::new(),
        chat: Some(70),
        resume: None,
        findings: vec![],
        notes: false,
        mode: Mode::Ask,
        team: Team::Alone,
    };
    t.event(9, started);
    let c = t.m.chat().unwrap();
    assert_eq!((c.thread, &c.model, c.usual), (Some(9), &None, false));
}

#[test]
fn choices_about_the_window_are_kept() {
    let home = std::env::temp_dir().join(format!("proven-prefs-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    let load = || Prefs::load(&home).unwrap();
    assert_eq!(load(), Prefs::default());
    let p = Prefs {
        pins: vec![4],
        by_folder: true,
        narrow: true,
        look: Appearance::Dark,
        theme: Theme::Slate,
        modes: BTreeMap::from([("/a".into(), Mode::Edits)]),
        sections: vec![Section { name: "Work".into(), chats: vec![4] }],
        archived: vec![5],
        show_archived: true,
        view: View::Answers,
        quiet: true,
        no_picture: true,
        manual_updates: true,
    };
    Prefs::change(&home, |k| *k = p.clone()).unwrap();
    assert_eq!(load(), p);
    // Another window made that change, and this one only pins.
    let both = Prefs::change(&home, |k| k.pin(2, true)).unwrap();
    assert_eq!((both.pins.as_slice(), both.theme), ([4, 2].as_slice(), Theme::Slate));
    assert_eq!(std::fs::read_dir(&home).unwrap().count(), 1, "nothing else is left there");
    assert!(!Prefs::may_update(&home));
    // A file from another version, or a broken one, is no reason not to open.
    std::fs::write(home.join("window.json"), r#"{"pins":[1],"new":3}"#).unwrap();
    assert_eq!(load().pins, [1]);
    std::fs::write(home.join("window.json"), r#"{"pins":[1],"theme":"ocean","look":"dark"}"#).unwrap();
    assert_eq!((load().pins.len(), load().theme, load().look), (1, Theme::Afternoon, Appearance::Dark));
    std::fs::write(home.join("window.json"), "{").unwrap();
    assert_eq!(load(), Prefs::default());
    // One that cannot be read now is not replaced.
    std::fs::remove_file(home.join("window.json")).unwrap();
    std::fs::create_dir(home.join("window.json")).unwrap();
    assert!(Prefs::change(&home, |k| k.pin(2, true)).is_err());
    std::fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_chat_begins_in_the_mode_that_was_chosen_last_in_its_folder() {
    let mut t = Test::new();
    let mode = |t: &Test| t.m.mode_of(t.m.chat().unwrap());
    assert_eq!(mode(&t), Mode::Ask);
    t.m.choose_mode(Mode::Edits);
    assert_eq!(mode(&t), Mode::Edits);
    assert_eq!(std::mem::take(&mut t.m.keep_modes), [("/work/app".to_owned(), Mode::Edits)]);

    // Another folder has its own, unless the person chose one for this chat.
    let mut t = Test::new();
    t.m.modes = [("/work/app".to_owned(), Mode::Edits), ("/other".to_owned(), Mode::Plan)].into();
    assert_eq!(mode(&t), Mode::Edits);
    let id = t.m.selected.unwrap();
    t.m.folder(id, "/other");
    assert_eq!(mode(&t), Mode::Plan);

    // What the person saw when they pressed counts, even if the folder turns out to be another one.
    t.m.folder(id, "/new");
    assert_eq!(mode(&t), Mode::Ask);
    assert!(t.m.say("hello"));
    let (n, _) = t.asks();
    assert!(!t.m.may_choose_mode(), "it is starting");
    t.answer(n, Ok(Reply::Look(look(true)))); // This is "/work/app".
    let (_, r) = t.asks();
    assert!(matches!(r, Request::Start { mode: Mode::Ask, .. }), "{r:?}");
    assert!(t.m.keep_modes.is_empty());
}

#[test]
fn the_effort_is_what_claude_says_while_it_runs() {
    use proven_link::Effort::{High, Low, Medium};
    let effort = |t: &Test| Model::effort_of(t.m.chat().unwrap());
    let mut t = Test::new();
    t.m.choose_effort(Some(High));
    assert!(t.m.out.is_empty() && effort(&t) == Some(High) && t.m.effort == Some(High));
    t.m.choose_effort(None);
    assert_eq!(effort(&t), None);
    t.m.choose_effort(Some(High));
    assert!(t.m.say("hello"));
    assert!(!t.m.may_choose_effort(), "it is starting");
    let (n, _) = t.asks();
    t.answer(n, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { effort: Some(High), .. }));

    let mut t = Test::running();
    let says = |t: &mut Test, effort, context| {
        t.state(vec![Thread { effort, context, ..thread(vec![]) }]);
    };
    says(&mut t, Some(Medium), Some((5, 10)));
    t.m.choose_effort(None);
    assert!(t.m.out.is_empty(), "a running claude cannot go back to its own choice");
    t.m.choose_effort(Some(Low));
    assert_eq!(t.asks().1, Request::SetEffort { thread: 7, effort: Low });
    assert_eq!(effort(&t), Some(Medium), "not yet");
    says(&mut t, Some(Low), None);
    assert_eq!((effort(&t), t.m.chat().unwrap().context), (Some(Low), Some((5, 10))));
    // Another window chose this one last, so the chat goes on with it.
    says(&mut t, Some(High), None);
    t.event(7, Event::ContextLost {});
    assert_eq!(t.m.chat().unwrap().context, None);
    t.event(7, Event::Ended { code: None });
    assert_eq!(effort(&t), Some(High), "it goes on like that");

    // It ends before Claude says that it does as the person chose.
    let mut t = Test::running();
    says(&mut t, Some(Medium), None);
    t.m.choose_effort(Some(Low));
    t.event(7, Event::Ended { code: None });
    assert_eq!(effort(&t), Some(Low));
}

#[test]
fn the_mode_changes_when_claude_says_so() {
    let mut t = Test::running();
    let mode = |t: &Test| t.m.mode_of(t.m.chat().unwrap());
    t.m.choose_mode(Mode::Edits);
    assert_eq!(t.asks().1, Request::SetMode { thread: 7, mode: Mode::Edits });
    assert_eq!(mode(&t), Mode::Ask, "not yet");
    t.event(7, Event::Mode { mode: Mode::Edits });
    assert_eq!(mode(&t), Mode::Edits);
    // It goes on in the same mode after it ended.
    t.event(7, Event::Mode { mode: Mode::Plan });
    t.event(7, Event::Ended { code: Some(0) });
    assert!(t.m.say("more"));
    let (n, _) = t.asks();
    t.answer(n, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { chat: Some(70), mode: Mode::Plan, .. }));

    // Kept at once while it does not run, because its main chat can start it again.
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(0) });
    t.m.choose_mode(Mode::Plan);
    assert_eq!(t.asks().1, Request::KeepMode { chat: 70, mode: Mode::Plan });

    let mut t = Test::running();
    t.m.disconnect();
    t.m.choose_mode(Mode::Edits);
    assert!(t.m.out.is_empty() && t.m.keep_modes.is_empty());
}

#[test]
fn a_plan_is_begun_in_the_way_the_person_picks() {
    let plan = Card { plan: true, ..card(1) };
    for (then, asked) in [(Mode::Ask, Mode::Ask), (Mode::Edits, Mode::Edits)] {
        let mut t = Test::running();
        t.event(7, Event::Card(plan.clone()));
        t.m.begin_plan(7, 1, then, t.now);
        assert!(t.m.out.is_empty(), "it has only just come up");
        t.now += SETTLE;
        t.m.begin_plan(7, 1, then, t.now);
        assert_eq!(t.asks().1, Request::Allow { thread: 7, card: 1, then: Some(asked) });
    }
    let mut t = Test::running();
    t.event(7, Event::Card(plan));
    t.m.answer(7, 1, false, t.now);
    assert!(matches!(t.asks().1, Request::Deny { why, .. } if why.contains("go on planning")));

    // A press meant for a plan cannot loosen anything else.
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.now += SETTLE;
    t.m.begin_plan(7, 1, Mode::Edits, t.now);
    assert_eq!(t.asks().1, Request::Allow { thread: 7, card: 1, then: None });
}

#[test]
fn a_chat_goes_on_in_the_mode_that_the_person_chose_last() {
    let goes_on = |t: &mut Test| {
        t.event(7, Event::Ended { code: None });
        assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Ask, "what is shown is what it will be");
        assert!(t.m.say("go on"));
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Look(look(true))));
        assert!(matches!(t.asks().1, Request::Start { chat: Some(70), mode: Mode::Ask, .. }));
    };
    let mut t = Test::running();
    t.event(7, Event::Mode { mode: Mode::Edits });
    t.m.choose_mode(Mode::Ask);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Done {}));
    // Claude never got there, and only repeats the old one.
    t.event(7, Event::Mode { mode: Mode::Edits });
    assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Edits, "it is still in it");
    goes_on(&mut t);

    // What Claude has confirmed is done with, so what comes later counts.
    let mut t = Test::running();
    t.m.choose_mode(Mode::Edits);
    t.asks();
    t.event(7, Event::Mode { mode: Mode::Edits });
    t.event(7, Event::Mode { mode: Mode::Ask });
    goes_on(&mut t);
}

#[test]
fn a_looser_mode_that_was_refused_does_not_count_later() {
    let mut t = Test::running();
    t.event(7, Event::Mode { mode: Mode::Ask });
    t.m.choose_mode(Mode::Edits);
    let (id, _) = t.asks();
    t.answer(id, Err("Not changed"));
    t.event(7, Event::Ended { code: None });
    assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Ask);
}

#[test]
fn the_mode_of_one_folder_is_not_used_in_another() {
    let mut t = Test::new();
    let id = t.m.selected.unwrap();
    t.m.modes.insert("/work/app".into(), Mode::Edits);
    assert!(t.m.say("hello"));
    let (ask, _) = t.asks();
    t.m.modes.insert("/work/app".into(), Mode::Plan);
    assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Edits, "as it was when the person sent it");
    t.answer(ask, Ok(Reply::Look(look(false))));
    t.m.do_not_trust();
    t.m.folder(id, "/other");
    assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Ask);
    assert!(t.m.say("hello"));
    let (ask, _) = t.asks();
    t.answer(ask, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { mode: Mode::Ask, .. }));
}

#[test]
fn files_go_with_a_message_and_come_back_with_it() {
    let mut t = Test::new();
    let id = t.m.selected.unwrap();
    assert!(!t.m.say(" "), "there is nothing to send");
    let file = |s: &str| s.to_owned();
    assert!(!t.m.attach(id, vec![file("/a\nb"), file("/x/a b.png")]), "one of them cannot be named");
    assert!(t.m.attach(id, vec![file("/x/a b.png"), file("/x/c")]));
    assert_eq!(t.m.chat().unwrap().files, ["/x/a b.png", "/x/c"], "each of them once");
    assert_eq!(t.m.detach(1).as_deref(), Some("/x/c"));
    assert_eq!(t.m.detach(1), None);
    t.m.draft("look ");
    assert!(t.m.say("look "));
    assert!(t.m.chat().unwrap().files.is_empty() && t.m.chat().unwrap().draft.is_empty());
    let (ask, _) = t.asks();
    t.answer(ask, Err("no"));
    let c = t.m.chat().unwrap();
    assert_eq!((c.draft.as_str(), &c.files[..]), ("look", &[file("/x/a b.png")][..]), "given back");

    // It was not sent, so it is known at every moment until the chat goes.
    assert!(t.m.say("look"));
    assert_eq!(t.m.chat().unwrap().unsent(), ["/x/a b.png"]);

    let mut t = with_saved();
    t.m.open(3, t.now);
    let (ask, _) = t.asks();
    t.answer(ask, Ok(Reply::Entries(vec![said(1, "hi")])));
    let id = t.m.selected.unwrap();
    t.m.attach(id, vec![file("/x/p")]);
    t.m.ask_delete(t.now);
    t.now += SETTLE;
    t.m.delete(t.now);
    let (ask, _) = t.asks();
    t.answer(ask, Ok(Reply::Deleted { left: vec![] }));
    assert_eq!(t.m.forgotten, ["/x/p"]);

    let mut t = Test::running();
    let id = t.m.selected.unwrap();
    t.m.attach(id, vec![file("/x/c")]);
    assert!(t.m.say(""), "a file is enough");
    let Request::Say { text, .. } = t.asks().1 else { panic!("nothing was sent") };
    assert_eq!(text, "@\"/x/c\"");
}

#[test]
fn a_change_belongs_to_its_tool() {
    let tool = |i: &Item| match i {
        Item::Tool { tool, allowed, change, .. } => {
            (tool.clone(), *allowed, change.as_ref().map(|c| (c.file.clone(), c.added)))
        }
        i => panic!("{i:?}"),
    };
    let change = || "+1 -0 C:\\w\\a.rs\n+x".to_owned();
    let known = Some((r"C:\w\a.rs".to_owned(), 1));
    let mut t = Test::running();
    let (call, name) = ("c1".to_owned(), "Write".to_owned());
    t.event(7, Event::Tool { call: call.clone(), tool: name, details: String::new() });
    t.event(7, Event::ToolDone { call: call.clone(), ok: true, result: String::new() });
    t.event(7, Event::Changed { call, change: change() });
    let last = t.m.chat().unwrap().items.last().unwrap();
    assert_eq!(tool(last), ("Write".into(), None, known.clone()));

    // From a saved chat: one that was asked about, and one that was not.
    let mut t = with_saved();
    t.m.open(3, t.now);
    let (id, _) = t.asks();
    let entry = |entry, kind, text: String| proven_link::Entry { entry, kind, at: 0, text };
    let asked = "Write\n{\n  \"file_path\": \"C:\\\\w\\\\a.rs\"\n}".to_owned();
    use proven_link::Kind::{Allowed, Changed};
    let all = vec![entry(1, Allowed, asked), entry(2, Changed, change()), entry(3, Changed, change())];
    t.answer(id, Ok(Reply::Entries(all)));
    let items: Vec<_> = t.m.chat().unwrap().items.iter().map(tool).collect();
    assert_eq!(items, [("Write".into(), Some(true), known.clone()), ("Edit".into(), None, known)]);
}

fn passed(from: u64, text: &str) -> Item {
    Item::Passed { from, text: text.into(), open: false }
}
fn began(chat: u64, title: &str) -> Item {
    Item::Began { chat, title: title.into() }
}
fn entry(entry: u64, kind: proven_link::Kind, text: &str) -> proven_link::Entry {
    proven_link::Entry { entry, kind, at: 0, text: text.into() }
}
fn started_by(chat: u64, main: u64) -> Event {
    match started(chat) {
        Event::Started { folder, program, chat, resume, findings, notes, mode, .. } => {
            let team = Team::StartedBy(main);
            Event::Started { folder, program, chat, resume, findings, notes, mode, team }
        }
        e => e,
    }
}

/// A main chat with the number 70, which runs as thread 7 and has started chat 71 as thread 8.
fn project() -> Test {
    let mut t = Test::running();
    t.state(vec![Thread { team: Team::Main, status: Status::Working, ..thread(vec![]) }]);
    t.event(8, started_by(71, 70));
    t.event(8, Event::Passed { from: 70, text: "Look at the tests\nand run them".into() });
    t.event(7, Event::Began { chat: 71, title: "Tests".into() });
    t
}

/// The chat that the history knows by this number.
fn by_number(t: &Test, saved: u64) -> &proven_window::model::Chat {
    t.m.chats.iter().find(|c| c.saved == Some(saved)).unwrap()
}

#[test]
fn a_project_begins_with_a_main_chat() {
    let mut t = Test::new();
    let chat = t.m.selected;
    t.m.draft("typed");
    t.m.new_project(t.now);
    let project = t.m.selected;
    assert_ne!(chat, project);
    let c = t.m.chat().unwrap();
    assert_eq!((c.team, c.folder.as_str(), c.draft.as_str()), (Team::Main, " /work/app ", ""));
    // One of each sort is enough, and neither becomes the other.
    t.m.new_project(t.now);
    assert_eq!((t.m.selected, t.m.chats.len()), (project, 2));
    t.m.new_chat(t.now);
    assert_eq!((t.m.selected, t.m.chat().unwrap().team), (chat, Team::Alone));
    t.m.new_project(t.now);
    assert_eq!((t.m.selected, t.m.chats.len()), (project, 2));
    // It can be started again after the person did not trust the folder at first.
    for trusted in [false, true] {
        t.m.say("hello");
        let (id, _) = t.asks();
        t.answer(id, Ok(Reply::Look(look(trusted))));
        if !trusted {
            t.m.do_not_trust();
        }
    }
    let (id, r) = t.asks();
    assert!(matches!(r, Request::Start { chat: None, main: true, .. }), "{r:?}");
    t.answer(id, Ok(Reply::Started { thread: 7, chat: Some(70) }));
    t.asks();
    // Once it is saved, the history knows what it is.
    t.event(7, Event::Ended { code: Some(0) });
    t.m.say("more");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { chat: Some(70), main: false, .. }));
}

#[test]
fn an_ordinary_chat_is_no_main_chat() {
    let mut t = Test::new();
    t.m.new_project(t.now);
    t.m.new_chat(t.now);
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    assert!(matches!(t.asks().1, Request::Start { main: false, .. }));
}

#[test]
fn both_new_chats_begin_in_the_folder_used_last() {
    let mut t = Test { m: Model::default(), now: Instant::now(), asked: 0, event: 0 };
    t.m.new_chat(t.now);
    t.m.new_project(t.now);
    t.m.connect(1);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Chats(vec![saved(1, "a")])));
    assert_eq!(t.m.chats.iter().filter(|c| c.fresh() && c.folder == "/work/app").count(), 2);
}

#[test]
fn what_a_chat_belongs_to_is_known_from_everywhere() {
    let mut t = project();
    assert_eq!(by_number(&t, 70).team, Team::Main);
    assert_eq!(by_number(&t, 71).team, Team::StartedBy(70));
    let of = |chat, team| proven_link::Chat { team, ..saved(chat, "x") };
    t.m.connect(1);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Chats(vec![of(80, Team::Main), of(81, Team::StartedBy(80))])));
    assert_eq!((by_number(&t, 80).team, by_number(&t, 81).team), (Team::Main, Team::StartedBy(80)));
    // The first events of a main chat can come before the answer that says whose they are.
    let mut t = Test::new();
    t.m.new_project(t.now);
    t.m.say("hello");
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.event(7, Event::Complaint { text: "slow".into() });
    t.answer(id, Ok(Reply::Started { thread: 7, chat: Some(70) }));
    assert_eq!(t.m.chat().unwrap().team, Team::Main);
}

#[test]
fn a_chat_that_claude_starts_does_not_take_the_place_of_the_one_on_the_screen() {
    let t = project();
    assert_eq!(t.m.chat().unwrap().saved, Some(70));
    assert_eq!(t.items()[1..], [began(71, "Tests")]);
    let c = by_number(&t, 71);
    assert_eq!((c.title().as_str(), c.status, c.folder.as_str()), ("Tests", Status::Working, "/work/app"));
    assert_eq!(c.items, [passed(70, "Look at the tests\nand run them")]);
    // Until its name is known, it is called after its task.
    let mut t = Test::running();
    t.event(8, started_by(71, 70));
    t.event(8, Event::Passed { from: 70, text: "\nLook\nat it".into() });
    assert_eq!(by_number(&t, 71).title(), "Look");
}

#[test]
fn what_another_chat_wrote_begins_a_new_reply() {
    let mut t = project();
    t.event(7, Event::Text { text: "one".into() });
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::Notes { notes: vec![1] });
    t.event(7, Event::Passed { from: 71, text: "done".into() });
    assert_eq!(t.m.chat().unwrap().status, Status::Working);
    let at = t.items().iter().position(|i| *i == passed(71, "done")).unwrap();
    assert!(matches!(&t.items()[at + 1], Item::Note(n) if n.contains("shared notes")));
    t.event(7, Event::Text { text: "two".into() });
    let replies: Vec<_> = t.items().iter().filter(|i| matches!(i, Item::Reply { .. })).collect();
    assert_eq!(replies.len(), 2);
    // It is the newest chat now.
    assert_eq!(t.m.chats.last().unwrap().saved, Some(70));
    // A press shows all of it, and another view closes it.
    t.m.open_tool(at);
    assert!(matches!(t.items()[at], Item::Passed { open: true, .. }));
    t.m.close_tools();
    assert!(matches!(t.items()[at], Item::Passed { open: false, .. }));
}

#[test]
fn a_project_is_read_from_the_history_without_showing_anything_twice() {
    use proven_link::Kind;
    let mut t = project();
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::Passed { from: 71, text: "all\u{200b} good".into() });
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    let before = t.items().to_vec();
    // This window falls behind, so what is here is compared with what is saved.
    t.m.chats.iter_mut().for_each(|c| c.loaded = Loaded::No);
    t.m.select(t.m.selected.unwrap(), t.now);
    let (id, _) = t.asks();
    let all = vec![
        said(1, "hello"),
        entry(2, Kind::Began, "71\nTests"),
        entry(3, Kind::Passed, "71\nall<U+200B> good"),
    ];
    t.answer(id, Ok(Reply::Entries(all)));
    assert_eq!(t.items(), before);
    // The chat that Claude started has nothing that the person said.
    let task = "Look at the tests\nand run them";
    t.event(8, Event::Text { text: "fine".into() });
    t.event(8, Event::TurnEnded { ok: true, reason: String::new() });
    let before = by_number(&t, 71).items.clone();
    t.m.open(71, t.now);
    let (id, _) = t.asks();
    let all = |more: &[proven_link::Entry]| {
        let mut all = vec![entry(1, Kind::Passed, &format!("70\n{task}")), entry(2, Kind::Reply, "fine")];
        all.extend_from_slice(more);
        Ok(Reply::Entries(all))
    };
    t.answer(id, all(&[]));
    assert_eq!(t.items(), before);
    // More was passed on than this window heard.
    t.m.chats.iter_mut().for_each(|c| c.loaded = Loaded::No);
    t.m.open(71, t.now);
    let (id, _) = t.asks();
    t.answer(id, all(&[entry(3, Kind::Passed, "70\nagain")]));
    let reply = Item::Reply { began: 0, text: "fine".into() };
    assert_eq!(t.items(), [passed(70, task), reply, passed(70, "again")]);
}

#[test]
fn the_same_words_from_the_person_and_from_a_chat_are_not_the_same() {
    use proven_link::Kind;
    let mut t = project();
    t.event(8, Event::TurnEnded { ok: true, reason: String::new() });
    t.m.open(71, t.now);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Entries(vec![said(1, "Look at the tests and run them")])));
    assert_eq!(t.items(), [Item::Said("Look at the tests and run them".into())]);
    // Without a number nobody knows whose it is, but it is not lost.
    t.m.chats.iter_mut().for_each(|c| c.loaded = Loaded::No);
    t.m.open(71, t.now);
    let (id, _) = t.asks();
    let odd = vec![entry(1, Kind::Passed, "what?"), entry(2, Kind::Began, "what?")];
    t.answer(id, Ok(Reply::Entries(odd)));
    assert_eq!(t.items(), [passed(0, "what?")]);
}

#[test]
fn a_chat_that_claude_started_is_opened_from_its_main_chat() {
    let mut t = project();
    t.m.open(71, t.now);
    assert_eq!(t.m.chat().unwrap().saved, Some(71));
    t.m.open(99, t.now);
    assert_eq!(t.m.chat().unwrap().saved, Some(71));
    assert!(t.m.problem.take().is_some(), "the person is told why nothing opens");
}

#[test]
fn a_chat_that_claude_started_says_only_what_needs_the_person() {
    let mut t = project();
    t.m.alerts.clear();
    let id = by_number(&t, 71).id;
    t.event(8, Event::TurnEnded { ok: true, reason: String::new() });
    assert_eq!(t.m.alerts, [], "its main chat hears it");
    t.event(8, Event::TurnEnded { ok: false, reason: "tired".into() });
    assert!(by_number(&t, 71).failed);
    t.event(8, Event::Card(card(1)));
    assert_eq!(std::mem::take(&mut t.m.alerts), [(id, Alert::Stopped), (id, Alert::NeedsYou)]);
    t.event(8, Event::Answered { card: 1, allowed: true });
    t.event(8, Event::Passed { from: 70, text: "go on".into() });
    assert!(!by_number(&t, 71).failed);
    // Its main chat can hear no more until the person says something.
    let main = by_number(&t, 70).id;
    t.event(7, Event::Held {});
    assert_eq!(std::mem::take(&mut t.m.alerts), [(main, Alert::NeedsYou)]);
    // Nobody else would say it once the main chat has ended.
    t.event(7, Event::TurnEnded { ok: true, reason: String::new() });
    t.event(7, Event::Ended { code: Some(0) });
    t.m.alerts.clear();
    t.event(8, Event::TurnEnded { ok: true, reason: String::new() });
    assert_eq!(t.m.alerts, [(id, Alert::Done)]);
}

#[test]
fn projects_have_their_chats_below_them() {
    let mut t = some_chats();
    let of = |chat, title: &str, team| proven_link::Chat { team, ..saved(chat, title) };
    t.m.connect(1);
    let (id, _) = t.asks();
    let by = Team::StartedBy(10);
    let all =
        vec![of(12, "new", by), of(11, "old", by), of(10, "main", Team::Main), of(20, "other", Team::Main)];
    t.answer(id, Ok(Reply::Chats(all)));
    let mut p = Prefs::default();
    let projects = ["# Projects", "main", "- new", "- old", "other"];
    let check = |t: &Test, p: &Prefs, want: &[&[&str]]| {
        assert_eq!(shown(t, p), want.concat());
        let by_id = |id: u64| t.m.chats.iter().find(|c| c.id == id).unwrap().title();
        let order: Vec<_> = order(&t.m.chats, p).into_iter().map(by_id).collect();
        let chats =
            want.concat().into_iter().filter(|l| !l.starts_with('#')).map(|l| l.trim_start_matches("- "));
        assert_eq!(order, chats.collect::<Vec<_>>());
    };
    check(&t, &p, &[&projects, &["# Recents", "c", "b", "a"]]);
    p.by_folder = true;
    check(&t, &p, &[&projects, &["# site", "c", "a", "# app", "b"]]);
    p.by_folder = false;
    // What the person put somewhere stays there.
    p.pin(11, true);
    p.put(12, Some("Work"));
    let rest = ["# Recents", "c", "b", "a"];
    check(&t, &p, &[&["# Pinned", "old", "# Projects", "main", "other", "## Work", "new"], &rest]);
    p = Prefs::default();
    p.pin(10, true);
    p.put(20, Some("Work"));
    check(&t, &p, &[&["# Pinned", "main", "- new", "- old", "## Work", "other"], &rest]);
    // Without their main chat they are chats like the others, unless they are put away with it.
    p = Prefs::default();
    p.archive(&[10, 11], true);
    check(&t, &p, &[&["# Projects", "other", "# Recents", "c", "b", "a", "new"]]);
    p.show_archived = true;
    let away = ["# Archived", "main", "- old"];
    check(&t, &p, &[&["# Projects", "other", "# Recents", "c", "b", "a", "new"], &away]);
    // One that runs is never left out.
    p = Prefs::default();
    p.archive(&[11, 12], true);
    check(&t, &p, &[&["# Projects", "main", "other"], &rest]);
    t.m.chats.iter_mut().find(|c| c.saved == Some(11)).unwrap().thread = Some(9);
    check(&t, &p, &[&["# Projects", "main", "- old", "other"], &rest]);
}

#[test]
fn a_chat_has_a_window_of_its_own() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.m.draft("not sent");
    let id = t.m.selected.unwrap();
    let mut own = t.m.alone(id, t.now).unwrap();
    assert_eq!(own.chats.len(), 1);
    assert_eq!(own.chat().unwrap().items, t.m.chat().unwrap().items);
    assert_eq!(own.chat().unwrap().draft, "", "it stays where it was typed");
    // It cannot allow anything before it is connected, and before the person could see the request there.
    let later = t.now + SETTLE;
    assert!(!own.may_allow(later));
    own.connect(1);
    assert!(!own.may_allow(t.now));
    assert!(own.may_allow(later));
    own.out.clear();
    // Events come again after a connection was made. Those that are known count once.
    own.receive(
        Message::Event { number: t.event, thread: 7, event: Event::Text { text: "twice".into() } },
        t.now,
    );
    assert_eq!(own.chat().unwrap().items, t.m.chat().unwrap().items);
    own.receive(
        Message::Event { number: t.event + 1, thread: 7, event: Event::Text { text: "new".into() } },
        t.now,
    );
    assert!(matches!(own.chat().unwrap().items.last(), Some(Item::Reply { text, .. }) if text == "new"));
    assert!(t.m.alone(99, t.now).is_none());
}

#[test]
fn a_window_of_its_own_keeps_the_mode_and_closes_with_its_chat() {
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(0) });
    t.m.choose_mode(Mode::Plan);
    t.m.out.clear();
    let id = t.m.selected.unwrap();
    let mut own = t.m.alone(id, t.now).unwrap();
    assert_eq!(own.mode_of(own.chat().unwrap()), Mode::Plan);
    own.connect(1);
    own.out.clear();
    own.uncovered(t.now);
    own.ask_delete(t.now);
    own.delete(t.now + SETTLE);
    let (request, why) = own.out.remove(0);
    assert_eq!(request, Request::DeleteChat { chat: 70 });
    own.sent(1, why);
    own.receive(Message::Answer { id: 1, result: Ok(Reply::Deleted { left: vec![] }) }, t.now);
    assert!(own.chat().unwrap().fresh());
}

/// Two saved chats that do not run, 71 on the left and 70 on the right, which was opened last.
fn split() -> (Test, u64, u64) {
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(0) });
    t.m.out.clear();
    let right = t.m.selected.unwrap();
    t.m.new_chat(t.now);
    assert!(t.m.say("other"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Started { thread: 8, chat: Some(71) }));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Done {}));
    t.event(8, Event::Said { text: "other".into() });
    t.event(8, Event::Ended { code: Some(0) });
    let left = t.m.selected.unwrap();
    t.m.open_beside(right, t.now);
    t.m.out.clear();
    assert_eq!(on_screen(&t.m), [left, right]);
    (t, left, right)
}

fn on_screen(m: &Model) -> Vec<u64> {
    m.shown().iter().map(|c| c.id).collect()
}

#[test]
fn two_chats_are_shown_next_to_each_other() {
    let (mut t, left, right) = split();
    assert_eq!(t.m.selected, Some(right), "the new one is used next");
    // Going to the other one moves neither.
    t.m.turn();
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(left), vec![left, right]));
    t.m.select(right, t.now);
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(right), vec![left, right]));
    t.m.open_beside(left, t.now);
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(left), vec![left, right]));
    // Another chat takes the place of the one that was used last, or of the other one.
    t.m.new_chat(t.now);
    let new = t.m.selected.unwrap();
    assert_eq!(on_screen(&t.m), [new, right]);
    t.m.open_beside(left, t.now);
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(left), vec![new, left]));
    t.m.close_pane(t.now);
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(new), vec![new]));
    // There is nothing to close or to go to.
    t.m.close_pane(t.now);
    t.m.turn();
    t.m.open_beside(new, t.now);
    t.m.open_beside(99, t.now);
    assert_eq!(on_screen(&t.m), [new]);
}

#[test]
fn a_chat_that_goes_leaves_its_place_to_the_other() {
    let (mut t, left, right) = split();
    t.m.archive(&[left], t.now);
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(right), vec![right]));
    let (mut t, left, right) = split();
    t.m.ask_delete(t.now);
    t.m.delete(t.now + SETTLE);
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Deleted { left: vec![] }));
    assert!(!t.m.chats.iter().any(|c| c.id == right));
    assert_eq!((t.m.selected, on_screen(&t.m)), (Some(left), vec![left]));
    let (mut t, left, right) = split();
    t.m.archive(&[left, right], t.now);
    assert!(t.m.shown().len() == 1 && t.m.chat().unwrap().fresh());
}

#[test]
fn a_request_next_to_the_chat_in_use_waits_until_it_could_be_seen() {
    let (mut t, left, right) = split();
    t.event(
        9,
        Event::Started {
            folder: "/work/app".into(),
            chat: Some(71),
            mode: Mode::Ask,
            team: Team::Alone,
            program: "claude".into(),
            resume: None,
            findings: vec![],
            notes: false,
        },
    );
    t.event(9, Event::Card(card(1)));
    let may = |t: &Test, after| {
        let c = t.m.chats.iter().find(|c| c.id == left).unwrap();
        t.m.may_allow_in(c, t.now + after)
    };
    assert!(!may(&t, SETTLE / 2));
    assert!(may(&t, SETTLE));
    // It stands still when the person goes to it.
    t.m.turn();
    assert!(may(&t, SETTLE));
    // It gets another width.
    t.now += SETTLE;
    t.m.turn();
    t.m.close_pane(t.now);
    assert_eq!(t.m.selected, Some(left));
    assert!(!may(&t, SETTLE / 2));
    // A press on one answers only that one.
    t.m.open_beside(right, t.now);
    t.m.out.clear();
    t.m.answer(9, 1, true, t.now + SETTLE);
    assert!(t.m.out.is_empty(), "the other chat is in use");
    t.m.turn();
    t.m.answer(9, 1, true, t.now + SETTLE);
    assert!(matches!(t.asks().1, Request::Allow { thread: 9, card: 1, .. }));
}

#[test]
fn a_chat_that_takes_the_place_of_another_has_only_just_come_up() {
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(0) });
    // This window missed the start of the same chat, and hears about its request first.
    t.event(9, Event::Card(card(1)));
    t.now += SETTLE;
    let mut run = thread(vec![card(1)]);
    (run.thread, run.chat) = (9, Some(70));
    t.state(vec![run]);
    assert!(!t.m.chat().unwrap().cards.is_empty());
    assert!(!t.m.may_allow(t.now));
    assert!(t.m.may_allow(t.now + SETTLE));
}

#[test]
fn windows_tell_each_other() {
    let mut t = Test::running();
    t.event(7, Event::Mode { mode: Mode::Edits });
    t.event(7, Event::Ended { code: Some(0) });
    let mut own = t.m.alone(t.m.selected.unwrap(), t.now).unwrap();
    own.connect(1);
    own.out.clear();
    let pass = |own: &mut Model, t: &mut Test| {
        std::mem::take(&mut own.tell).into_iter().for_each(|x| t.m.told(x, t.now));
    };
    // A stricter mode counts in the other window too.
    own.choose_mode(Mode::Plan);
    own.choose_model("haiku");
    pass(&mut own, &mut t);
    assert_eq!(t.m.mode_of(t.m.chat().unwrap()), Mode::Plan);
    assert_eq!(t.m.chat().unwrap().model.as_deref(), Some("haiku"));
    // What was typed is not lost with the window.
    t.m.draft("one");
    own.draft("two");
    own.leave_drafts();
    pass(&mut own, &mut t);
    assert_eq!(t.m.chat().unwrap().draft, "one\ntwo");
    // A deleted chat goes everywhere, but not what is typed.
    t.m.told(Tell::Deleted { chat: 70 }, t.now);
    assert_eq!(t.m.chat().unwrap().draft, "one\ntwo");
    assert_eq!(t.m.chat().unwrap().saved, None);
    own.told(Tell::Deleted { chat: 70 }, t.now);
    assert!(own.chat().unwrap().fresh() && own.tell.is_empty());
}

#[test]
fn a_closed_window_waits_until_the_message_is_sent() {
    let mut t = Test::running();
    t.event(7, Event::Ended { code: Some(0) });
    assert!(!t.m.closing());
    assert!(t.m.say("one more"));
    assert!(t.m.closing());
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(true))));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Started { thread: 8, chat: Some(70) }));
    assert!(t.m.closing());
    let (id, _) = t.asks();
    assert!(t.m.closing());
    t.answer(id, Ok(Reply::Done {}));
    assert!(!t.m.closing());
    // A question that nobody can answer there gives the words back.
    t.event(8, Event::Ended { code: Some(0) });
    assert!(t.m.say("again"));
    let (id, _) = t.asks();
    t.answer(id, Ok(Reply::Look(look(false))));
    assert!(!t.m.closing());
    assert_eq!(t.m.chat().unwrap().draft, "again");
}

#[test]
fn what_was_written_and_not_sent_is_noticed_before_a_restart() {
    let mut m = Model::default();
    m.new_chat(Instant::now());
    assert!(!m.has_unsent());
    m.draft("half a message");
    assert!(m.has_unsent());
    m.draft("");
    assert!(!m.has_unsent());
    let id = m.selected.unwrap();
    assert!(m.attach(id, vec!["/a/file.txt".into()]) && m.has_unsent());
}

#[test]
fn what_claude_finishes_shows_in_the_picture_of_the_day() {
    let mut t = Test::running();
    let picture = |layers| Picture { seed: 5, day: Day { day: 9, layers } };
    let s = State {
        number: t.event,
        picture: Some(picture(2)),
        threads: vec![thread(vec![])],
        ..State::default()
    };
    t.m.receive(Message::State(s), t.now);
    assert_eq!(t.m.pictures.of(9), Some(picture(2)));
    assert!(t.m.chats.iter().all(|c| c.finished.is_none()), "nothing was finished just now");
    t.event(7, Event::Painted { picture: picture(3) });
    assert_eq!(t.m.pictures.of(9), Some(picture(3)));
    assert!(t.m.chats.iter().any(|c| c.finished == Some(t.now)));
    t.m.out.clear();
    t.m.ask_pictures();
    let (id, r) = t.asks();
    assert_eq!(r, Request::Pictures {});
    t.answer(id, Ok(Reply::Pictures(vec![Day { day: 9, layers: 3 }, Day { day: 4, layers: 1 }])));
    assert_eq!(t.m.pictures.all(9), [picture(3), Picture { seed: 5, day: Day { day: 4, layers: 1 } }]);
}
