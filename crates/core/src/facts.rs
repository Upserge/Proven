//! Which saved facts may be put in front of a running chat.
use crate::memory::ReadPermit;
use crate::pairs::{add, has, has_first, remove_first, Pairs};

pub struct Facts {
    /// Chats that have read the web or a connected tool, as (chat, 0).
    outside: Pairs,
    /// Facts waiting for the person, as (fact, project). A fact number stands for one exact text and
    /// is never reused.
    waiting: Pairs,
    /// Facts in use, as (fact, project).
    shared: Pairs,
}

pub enum Event {
    /// The chat read the web or a connected tool.
    ReadOutside {
        chat: u64,
    },
    ChatSaves {
        chat: u64,
        fact: u64,
        project: u64,
    },
    UserSaves {
        fact: u64,
        project: u64,
    },
    UserApproves {
        fact: u64,
        project: u64,
    },
    /// The person rejected or deleted the fact, or it was a waiting copy of one now in use.
    Remove {
        fact: u64,
    },
    /// `new` corrects `old`.
    Replace {
        old: u64,
        new: u64,
        project: u64,
    },
    /// Put the fact in a chat's next message. The permit comes from the rule about whose memory a
    /// project may read.
    Give {
        fact: u64,
        permit: ReadPermit,
    },
}

/// Permission to put one fact in one message.
pub struct GivePermit {
    fact: u64,
}

impl GivePermit {
    pub fn fact(&self) -> u64 {
        self.fact
    }
}

pub enum Action {
    Nothing,
    /// The fact is now in use.
    Shared,
    /// The fact waits for the person.
    Waits,
    Replaced,
    Give(GivePermit),
    Refuse,
}

pub fn new() -> Facts {
    Facts { outside: Pairs::Nil, waiting: Pairs::Nil, shared: Pairs::Nil }
}

pub fn step(f: Facts, e: Event) -> (Facts, Action) {
    let Facts { outside, waiting, shared } = f;
    match e {
        Event::ReadOutside { chat } => {
            (Facts { outside: add(outside, chat, 0), waiting, shared }, Action::Nothing)
        }
        Event::ChatSaves { chat, fact, project } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            if has_first(&outside, chat) {
                (Facts { outside, waiting: add(waiting, fact, project), shared }, Action::Waits)
            } else {
                (Facts { outside, waiting, shared: add(shared, fact, project) }, Action::Shared)
            }
        }
        Event::UserSaves { fact, project } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            (Facts { outside, waiting, shared: add(shared, fact, project) }, Action::Shared)
        }
        Event::UserApproves { fact, project } => {
            if has(&waiting, fact, project) {
                let waiting = remove_first(waiting, fact);
                (Facts { outside, waiting, shared: add(shared, fact, project) }, Action::Shared)
            } else {
                (Facts { outside, waiting, shared }, Action::Refuse)
            }
        }
        Event::Remove { fact } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            (Facts { outside, waiting, shared }, Action::Nothing)
        }
        Event::Replace { old, new, project } => {
            if old != new && has(&shared, new, project) && has(&shared, old, project) {
                (Facts { outside, waiting, shared: remove_first(shared, old) }, Action::Replaced)
            } else {
                (Facts { outside, waiting, shared }, Action::Refuse)
            }
        }
        Event::Give { fact, permit } => {
            if has(&shared, fact, permit.owner()) {
                (Facts { outside, waiting, shared }, Action::Give(GivePermit { fact }))
            } else {
                (Facts { outside, waiting, shared }, Action::Refuse)
            }
        }
    }
}
