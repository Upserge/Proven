//! Tool requests from one running `claude` program.
use crate::pairs::{add, has, remove_first, Pairs};

pub struct Gate {
    /// Requests waiting for the person, as (request, card). A card number stands for the exact
    /// text shown on screen and is never reused.
    waiting: Pairs,
}

pub enum Event {
    Request {
        id: u64,
        card: u64,
    },
    UserAllow {
        id: u64,
        card: u64,
    },
    UserDeny {
        id: u64,
    },
    Cancel {
        id: u64,
    },
    /// The program ended or was restarted.
    Crash,
    /// Anything claude sent that we do not recognise.
    Unknown,
}

/// Permission to tell claude "allowed", once, for one request.
pub struct Approval {
    id: u64,
    card: u64,
}

impl Approval {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn card(&self) -> u64 {
        self.card
    }
}

pub enum Action {
    Nothing,
    Allow(Approval),
    Deny { id: u64 },
}

pub fn new() -> Gate {
    Gate { waiting: Pairs::Nil }
}

pub fn step(g: Gate, e: Event) -> (Gate, Action) {
    let Gate { waiting } = g;
    match e {
        Event::Request { id, card } => {
            // A repeated request replaces the old one, so an old click cannot approve new text.
            let rest = remove_first(waiting, id);
            (Gate { waiting: add(rest, id, card) }, Action::Nothing)
        }
        Event::UserAllow { id, card } => {
            let ok = has(&waiting, id, card);
            let waiting = remove_first(waiting, id);
            if ok {
                (Gate { waiting }, Action::Allow(Approval { id, card }))
            } else {
                (Gate { waiting }, Action::Deny { id })
            }
        }
        Event::UserDeny { id } => (Gate { waiting: remove_first(waiting, id) }, Action::Deny { id }),
        Event::Cancel { id } => (Gate { waiting: remove_first(waiting, id) }, Action::Nothing),
        Event::Crash => (Gate { waiting: Pairs::Nil }, Action::Nothing),
        Event::Unknown => (Gate { waiting }, Action::Nothing),
    }
}
