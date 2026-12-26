//! What the window shows and asks for, without opening one.
#![allow(clippy::unwrap_used, clippy::panic)]
use proven_link::{Card, Event, Look, Message, Reply, Request, State, Status, Thread};
use proven_window::markdown::{blocks, web, Block};
use proven_window::model::{summary, Item, Model, SETTLE};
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
        m.folder("/work/app");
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
        t.answer(id, Ok(Reply::Started { thread: 7 }));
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
    Thread { thread: 7, folder: "/work/app".into(), session: Some("s".into()), status, cards, reply: None }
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
    t.m.trust();
    t.m.trust();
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
    assert!(!t.m.say("more"), "nothing is taken while there is no connection");
}

#[test]
fn allow_reaches_only_the_card_that_was_in_view_long_enough() {
    let mut t = Test::running();
    t.event(7, Event::Card(card(1)));
    t.event(7, Event::Card(card(2)));
    t.m.answer(1, true, t.now);
    assert!(t.m.out.is_empty(), "too soon");
    t.now += SETTLE;
    t.m.answer(2, true, t.now);
    assert!(t.m.out.is_empty(), "not the card that is shown");
    t.m.answer(1, true, t.now);
    t.m.answer(1, true, t.now);
    let (id, r) = t.asks();
    assert_eq!(r, Request::Allow { thread: 7, card: 1 });
    t.event(7, Event::Answered { card: 1, allowed: true });
    t.answer(id, Ok(Reply::Done {}));
    // The second one takes its place under the same button.
    t.m.answer(2, true, t.now);
    assert!(t.m.out.is_empty(), "the next card has only just come up");
    t.now += SETTLE;
    // A card that is replaced by a state counts as new as well.
    t.state(vec![thread(vec![card(3)])]);
    t.m.answer(3, true, t.now);
    assert!(t.m.out.is_empty());
    // Saying no is always possible.
    t.m.answer(3, false, t.now);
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
    t.m.answer(1, true, t.now);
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
fn a_chat_that_ended_continues_the_same_session() {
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
    assert_eq!(r, Request::Start { folder: "/work/app".into(), resume: Some("abc".into()), model: None });
    // The first events come before the answer that says whose they are.
    t.event(
        8,
        Event::Started { folder: "/work/app".into(), program: String::new(), resume: None, findings: vec![] },
    );
    t.event(8, Event::Complaint { text: "slow".into() });
    t.answer(id, Ok(Reply::Started { thread: 8 }));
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
            text("hello\nyou\n\n- a\n\n- b"),
            text("end"),
            code("rust", "let x;\n\n# no"),
            Block::Quote("q\nr".into()),
            code("", "```"),
        ]
    );
    assert_eq!(blocks("```\nstill being writ"), [code("", "still being writ")]);
    assert_eq!(blocks("| a | bb |\n|---|:-:|\n| ccc | d |"), [code("", "a     bb\nccc   d")]);
    assert_eq!(blocks("#hash ``x`` ```y```"), [text("#hash ``x`` ```y```")]);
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
    assert_eq!(summary("{}"), "");
}
