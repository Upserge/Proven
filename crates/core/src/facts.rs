//! Which saved facts may be put in front of a running chat, and which chats may send each other messages.
use crate::memory::ReadPermit;
use crate::pairs::{add, has, has_first, remove_first, Pairs};

pub struct Facts {
    /// Chats that have read the web or a connected tool, or a message from such a chat, as (chat, 0).
    outside: Pairs,
    /// Facts waiting for the person, as (fact, project). A fact number stands for one exact text and
    /// is never reused.
    waiting: Pairs,
    /// Facts in use, as (fact, project).
    shared: Pairs,
    /// Chats that a main chat started, as (chat, main chat).
    team: Pairs,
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
    /// A main chat starts another chat.
    Starts {
        main: u64,
        chat: u64,
    },
    /// Give `to` something that `from` wrote. The two can belong to different projects.
    Message {
        from: u64,
        to: u64,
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

/// Permission to give one chat one message from another.
pub struct PassPermit {
    from: u64,
    to: u64,
}

impl PassPermit {
    pub fn from(&self) -> u64 {
        self.from
    }
    pub fn to(&self) -> u64 {
        self.to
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
    /// The chat belongs to that main chat from now on.
    Joined,
    Pass(PassPermit),
    Refuse,
}

pub fn new() -> Facts {
    Facts { outside: Pairs::Nil, waiting: Pairs::Nil, shared: Pairs::Nil, team: Pairs::Nil }
}

pub fn step(f: Facts, e: Event) -> (Facts, Action) {
    let Facts { outside, waiting, shared, team } = f;
    match e {
        Event::ReadOutside { chat } => {
            (Facts { outside: add(outside, chat, 0), waiting, shared, team }, Action::Nothing)
        }
        Event::ChatSaves { chat, fact, project } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            if has_first(&outside, chat) {
                (Facts { outside, waiting: add(waiting, fact, project), shared, team }, Action::Waits)
            } else {
                (Facts { outside, waiting, shared: add(shared, fact, project), team }, Action::Shared)
            }
        }
        Event::UserSaves { fact, project } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            (Facts { outside, waiting, shared: add(shared, fact, project), team }, Action::Shared)
        }
        Event::UserApproves { fact, project } => {
            if has(&waiting, fact, project) {
                let waiting = remove_first(waiting, fact);
                (Facts { outside, waiting, shared: add(shared, fact, project), team }, Action::Shared)
            } else {
                (Facts { outside, waiting, shared, team }, Action::Refuse)
            }
        }
        Event::Remove { fact } => {
            let waiting = remove_first(waiting, fact);
            let shared = remove_first(shared, fact);
            (Facts { outside, waiting, shared, team }, Action::Nothing)
        }
        Event::Replace { old, new, project } => {
            if old != new && has(&shared, new, project) && has(&shared, old, project) {
                (Facts { outside, waiting, shared: remove_first(shared, old), team }, Action::Replaced)
            } else {
                (Facts { outside, waiting, shared, team }, Action::Refuse)
            }
        }
        Event::Give { fact, permit } => {
            if has(&shared, fact, permit.owner()) {
                (Facts { outside, waiting, shared, team }, Action::Give(GivePermit { fact }))
            } else {
                (Facts { outside, waiting, shared, team }, Action::Refuse)
            }
        }
        Event::Starts { main, chat } => {
            if main == chat || has_first(&team, main) || has_first(&team, chat) {
                (Facts { outside, waiting, shared, team }, Action::Refuse)
            } else {
                (Facts { outside, waiting, shared, team: add(team, chat, main) }, Action::Joined)
            }
        }
        Event::Message { from, to } => {
            if from != to {
                // Whatever `from` read can be in what it wrote.
                let outside = if has_first(&outside, from) && !has_first(&outside, to) {
                    add(outside, to, 0)
                } else {
                    outside
                };
                (Facts { outside, waiting, shared, team }, Action::Pass(PassPermit { from, to }))
            } else {
                (Facts { outside, waiting, shared, team }, Action::Refuse)
            }
        }
    }
}
