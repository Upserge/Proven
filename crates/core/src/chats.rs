//! Only one program may run a chat at a time, because two can lose each other's messages.
use crate::pairs::{add, has_first, remove, Pairs};

pub struct Chats {
    /// (chat, holder)
    open: Pairs,
}

pub enum Event {
    Open { chat: u64, holder: u64 },
    Close { chat: u64, holder: u64 },
}

/// Permission to run one chat.
pub struct ChatPermit {
    chat: u64,
    holder: u64,
}

impl ChatPermit {
    pub fn chat(&self) -> u64 {
        self.chat
    }
    pub fn holder(&self) -> u64 {
        self.holder
    }
}

pub enum Action {
    Nothing,
    Opened(ChatPermit),
    Busy,
}

pub fn new() -> Chats {
    Chats { open: Pairs::Nil }
}

pub fn step(c: Chats, e: Event) -> (Chats, Action) {
    let Chats { open } = c;
    match e {
        Event::Open { chat, holder } => {
            if has_first(&open, chat) {
                (Chats { open }, Action::Busy)
            } else {
                (Chats { open: add(open, chat, holder) }, Action::Opened(ChatPermit { chat, holder }))
            }
        }
        Event::Close { chat, holder } => (Chats { open: remove(open, chat, holder) }, Action::Nothing),
    }
}
