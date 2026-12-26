//! Which project may read another project's memory.
use crate::pairs::{add, has, remove, Pairs};

pub struct Grants {
    /// (reader, owner)
    given: Pairs,
}

pub enum Event {
    /// The person let `reader` read `owner`'s memory.
    UserGrant {
        reader: u64,
        owner: u64,
    },
    UserRevoke {
        reader: u64,
        owner: u64,
    },
    Read {
        reader: u64,
        owner: u64,
    },
}

/// Permission for one read.
pub struct ReadPermit {
    owner: u64,
}

impl ReadPermit {
    pub fn owner(&self) -> u64 {
        self.owner
    }
}

pub enum Action {
    Nothing,
    Read(ReadPermit),
    Refuse,
}

pub fn new() -> Grants {
    Grants { given: Pairs::Nil }
}

pub fn step(g: Grants, e: Event) -> (Grants, Action) {
    let Grants { given } = g;
    match e {
        Event::UserGrant { reader, owner } => (Grants { given: add(given, reader, owner) }, Action::Nothing),
        Event::UserRevoke { reader, owner } => {
            (Grants { given: remove(given, reader, owner) }, Action::Nothing)
        }
        Event::Read { reader, owner } => {
            if reader == owner || has(&given, reader, owner) {
                (Grants { given }, Action::Read(ReadPermit { owner }))
            } else {
                (Grants { given }, Action::Refuse)
            }
        }
    }
}
