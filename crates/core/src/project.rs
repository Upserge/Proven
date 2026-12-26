//! Starting threads and passing messages inside one project.

pub struct Project {
    trusted: bool,
    stopped: bool,
    running: u32,
    limit: u32,
    /// Messages still allowed before the person has to say something.
    left: u32,
    cap: u32,
}

pub enum Event {
    TrustFolder,
    /// The person withdrew trust.
    DistrustFolder,
    StartThread,
    ThreadEnded,
    /// A thread or project wants to send a message to another.
    SendMessage,
    /// The person typed something, so the message allowance starts again.
    UserSpoke,
    /// The person pressed "stop everything".
    StopAll,
    /// The person pressed "resume".
    Resume,
}

/// Permission to start one `claude` program.
pub struct StartPermit(());

/// Permission to deliver one message.
pub struct MessagePermit(());

pub enum Action {
    Nothing,
    Start(StartPermit),
    Deliver(MessagePermit),
    Refuse,
}

pub fn new(limit: u32, cap: u32) -> Project {
    Project { trusted: false, stopped: false, running: 0, limit, left: cap, cap }
}

pub fn step(p: Project, e: Event) -> (Project, Action) {
    let Project { trusted, stopped, running, limit, left, cap } = p;
    match e {
        Event::TrustFolder => {
            (Project { trusted: true, stopped, running, limit, left, cap }, Action::Nothing)
        }
        Event::DistrustFolder => {
            (Project { trusted: false, stopped, running, limit, left, cap }, Action::Nothing)
        }
        Event::StartThread => {
            if trusted && !stopped && running < limit {
                let running = running + 1;
                (Project { trusted, stopped, running, limit, left, cap }, Action::Start(StartPermit(())))
            } else {
                (Project { trusted, stopped, running, limit, left, cap }, Action::Refuse)
            }
        }
        Event::ThreadEnded => {
            let running = if running > 0 { running - 1 } else { 0 };
            (Project { trusted, stopped, running, limit, left, cap }, Action::Nothing)
        }
        Event::SendMessage => {
            if !stopped && left > 0 {
                let left = left - 1;
                (Project { trusted, stopped, running, limit, left, cap }, Action::Deliver(MessagePermit(())))
            } else {
                (Project { trusted, stopped, running, limit, left, cap }, Action::Refuse)
            }
        }
        Event::UserSpoke => (Project { trusted, stopped, running, limit, left: cap, cap }, Action::Nothing),
        Event::StopAll => (Project { trusted, stopped: true, running, limit, left, cap }, Action::Nothing),
        Event::Resume => (Project { trusted, stopped: false, running, limit, left, cap }, Action::Nothing),
    }
}
