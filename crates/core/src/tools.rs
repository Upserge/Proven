//! Every tool that one running `claude` uses, also those that it would use without asking.
use crate::modes::{Mode, SharePermit};
use crate::pairs::{add, has_first, remove_first, Pairs};

pub struct Tools {
    /// Uses that may go ahead and have not finished, as (use, 0).
    may: Pairs,
}

/// What a tool would do. Whoever cannot tell says `Other`.
pub enum Kind {
    /// It only looks at the project folder, or keeps `claude`'s or this app's own notes.
    Looks,
    /// It changes or deletes files in the project folder, and nothing else.
    Edits,
    Other,
}

pub enum Event {
    /// `claude` is about to use a tool. The permit says how much the person lets this chat do.
    Uses { id: u64, kind: Kind, permit: SharePermit },
    /// The person allowed this use.
    UserAllowed { id: u64 },
    /// `claude` says that the tool has finished. `ran` is false when it failed or was refused.
    Finished { id: u64, ran: bool },
}

/// Permission not to ask the person about one use of a tool.
pub struct UsePermit {
    id: u64,
}

impl UsePermit {
    pub fn id(&self) -> u64 {
        self.id
    }
}

pub enum Action {
    Nothing,
    /// The app does not object. `claude`'s own rules can still ask or refuse.
    Go(UsePermit),
    /// The person has to be asked first.
    Ask,
    /// A tool ran that nobody let through, so `claude` must end now.
    End,
}

/// May a tool of this kind go ahead without a question, when the person lets the chat do this much?
fn free(kind: Kind, mode: Mode) -> bool {
    match kind {
        Kind::Looks => true,
        Kind::Edits => match mode {
            Mode::Plan | Mode::Ask => false,
            Mode::Edits => true,
        },
        Kind::Other => false,
    }
}

pub fn new() -> Tools {
    Tools { may: Pairs::Nil }
}

pub fn step(t: Tools, e: Event) -> (Tools, Action) {
    let Tools { may } = t;
    match e {
        Event::Uses { id, kind, permit } => {
            // What was let through before under the same number does not count for this one.
            let rest = remove_first(may, id);
            if free(kind, permit.mode()) {
                (Tools { may: add(rest, id, 0) }, Action::Go(UsePermit { id }))
            } else {
                (Tools { may: rest }, Action::Ask)
            }
        }
        Event::UserAllowed { id } => (Tools { may: add(may, id, 0) }, Action::Nothing),
        Event::Finished { id, ran } => {
            let action = if ran && !has_first(&may, id) { Action::End } else { Action::Nothing };
            (Tools { may: remove_first(may, id) }, action)
        }
    }
}
