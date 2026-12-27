//! How much one running `claude` may do without asking.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// It looks around and writes a plan. Changes wait until the person approves the plan.
    Plan,
    /// It asks before it changes or runs anything.
    Ask,
    /// It changes and deletes files in the project folder without asking, and asks for everything else.
    Edits,
}

pub struct Modes {
    chosen: Mode,
    /// The number of the person's last choice.
    change: u64,
    /// `claude` has not answered that choice yet, so it may still be in an earlier mode.
    waiting: bool,
}

pub enum Event {
    /// The person picked a mode, or approved a plan and said how to go on. No number is used twice.
    UserChose { mode: Mode, change: u64 },
    /// `claude` answered this choice. Everything it says from here on is said in the new mode.
    Answered { change: u64 },
    /// `claude` says which mode it is in. `None` is any mode that this app does not offer.
    Reported { mode: Option<Mode> },
}

/// Permission to put `claude` in one mode, once.
pub struct ModePermit {
    mode: Mode,
}

impl ModePermit {
    pub fn mode(&self) -> Mode {
        self.mode
    }
}

pub enum Action {
    Nothing,
    Use(ModePermit),
    /// `claude` does more without asking than the person chose, so it must end now.
    End,
}

/// Could the person have wanted `claude` in this mode, when this is the most they chose?
fn within(mode: Mode, most: Mode) -> bool {
    match mode {
        Mode::Plan => true,
        Mode::Ask => match most {
            Mode::Plan => false,
            Mode::Ask | Mode::Edits => true,
        },
        Mode::Edits => match most {
            Mode::Plan | Mode::Ask => false,
            Mode::Edits => true,
        },
    }
}

pub fn new() -> Modes {
    Modes { chosen: Mode::Plan, change: 0, waiting: false }
}

pub fn step(m: Modes, e: Event) -> (Modes, Action) {
    let Modes { chosen, change, waiting } = m;
    match e {
        Event::UserChose { mode, change } => {
            (Modes { chosen: mode, change, waiting: true }, Action::Use(ModePermit { mode }))
        }
        Event::Answered { change: answered } => {
            let waiting = waiting && answered != change;
            (Modes { chosen, change, waiting }, Action::Nothing)
        }
        Event::Reported { mode } => {
            let good = match mode {
                Some(mode) => within(mode, chosen),
                None => false,
            };
            let action = if good || waiting { Action::Nothing } else { Action::End };
            (Modes { chosen, change, waiting }, action)
        }
    }
}
