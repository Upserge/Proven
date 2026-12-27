//! Which chats may be written to and which may be deleted.
use crate::pairs::{add, has, has_first, remove, Pairs};

pub struct History {
    /// (chat, thread) for every thread that is running.
    running: Pairs,
    /// (chat, chat) for every chat the person deleted. Chat numbers are never reused.
    deleted: Pairs,
}

pub enum Event {
    /// A thread wants to start on a chat.
    Begin { chat: u64, thread: u64 },
    /// Something happened in a thread and should be saved.
    Save { chat: u64, thread: u64 },
    /// The thread's program has exited.
    End { chat: u64, thread: u64 },
    /// The person asked to delete a chat.
    UserDelete { chat: u64 },
}

/// Permission to add one thing to a chat.
pub struct SavePermit {
    chat: u64,
    thread: u64,
}

impl SavePermit {
    pub fn chat(&self) -> u64 {
        self.chat
    }
    pub fn thread(&self) -> u64 {
        self.thread
    }
}

/// Permission to delete every copy of one chat.
pub struct DeletePermit {
    chat: u64,
}

impl DeletePermit {
    pub fn chat(&self) -> u64 {
        self.chat
    }
}

pub enum Action {
    Nothing,
    Save(SavePermit),
    Delete(DeletePermit),
    Refuse,
}

pub fn new() -> History {
    History { running: Pairs::Nil, deleted: Pairs::Nil }
}

pub fn step(h: History, e: Event) -> (History, Action) {
    let History { running, deleted } = h;
    match e {
        Event::Begin { chat, thread } => {
            if has_first(&deleted, chat) || has_first(&running, chat) {
                (History { running, deleted }, Action::Refuse)
            } else {
                (History { running: add(running, chat, thread), deleted }, Action::Nothing)
            }
        }
        Event::Save { chat, thread } => {
            if has(&running, chat, thread) {
                (History { running, deleted }, Action::Save(SavePermit { chat, thread }))
            } else {
                (History { running, deleted }, Action::Refuse)
            }
        }
        Event::End { chat, thread } => {
            (History { running: remove(running, chat, thread), deleted }, Action::Nothing)
        }
        Event::UserDelete { chat } => {
            if has_first(&running, chat) {
                (History { running, deleted }, Action::Refuse)
            } else {
                (
                    History { running, deleted: add(deleted, chat, chat) },
                    Action::Delete(DeletePermit { chat }),
                )
            }
        }
    }
}
