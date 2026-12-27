//! What the window shows and asks for, without opening one.
#![allow(clippy::unwrap_used, clippy::panic)]
use proven_link::{Card, Event, Look, Message, Reply, Request, State, Status, Thread};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{summary, Item, Model, GONE, SETTLE};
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
    Card { card, tool: "Bash".into(), details: "{}".into(), call: format!("c{card}") }
}
fn thread(cards: Vec<Card>) -> Thread {
    let status = if cards.is_empty() { Status::Idle } else { Status::Waiting };
    Thread {
        thread: 7,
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
    assert_eq!(r, Request::Allow { thread: 7, card: 1 });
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
    assert!(t.m.out.is_empty());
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
    assert_eq!(r, Request::Start { folder: "/work/app".into(), chat: Some(70), model: None });
    // The first events come before the answer that says whose they are.
    t.event(
        8,
        Event::Started {
            folder: "/work/app".into(),
            program: String::new(),
            chat: Some(70),
            resume: None,
            findings: vec![],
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
    assert!(matches!(t.asks().1, Request::Allow { thread: 7, card: 1 }));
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
