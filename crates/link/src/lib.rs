//! How a window talks to the background process that runs the sessions. One JSON message per line.
//!
//! Nothing here can allow anything. A window only reports what the person pressed; the background
//! process asks the proven core.
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(unix)]
#[path = "unix.rs"]
mod system;

mod client;
pub use client::{connect, open, Lines, OpenError, Receiver, Sender};
pub use system::{program_folder, Conn, Listener};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Goes up with every change to the messages. A window only works with a background process of the same
/// version. `Hello`, `Welcome`, `Request::Quit` and `Answer` must stay readable by every version, so that a
/// newer window in the same folder can ask an older background process to make way.
pub const VERSION: u32 = 1;

/// The person's private folder for this app. `PROVEN_HOME` replaces it.
pub fn home() -> Option<PathBuf> {
    let set = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    set("PROVEN_HOME").or_else(|| {
        if cfg!(windows) {
            Some(set("LOCALAPPDATA")?.join("Proven"))
        } else {
            let state = set("XDG_STATE_HOME").or_else(|| Some(set("HOME")?.join(".local/state")));
            Some(state?.join("proven"))
        }
    })
}

/// The first line from a window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub version: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    /// Chosen by the window. The answer carries the same number.
    pub id: u64,
    pub request: Request,
}

/// What the person did. Every request gets exactly one answer. Answers to `Look` and `Start` can come
/// after answers to later requests, so that a slow folder never holds up a stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Request {
    /// What would this folder run, and which `claude`? Answered with `Reply::Look`.
    Look {
        folder: String,
        /// Looked for on the search path when left out.
        program: Option<String>,
    },
    /// The person trusts what this look showed them. Refused if there has been a different one since.
    Trust {
        folder: String,
        seen: u64,
    },
    Distrust {
        folder: String,
    },
    /// Start `claude` in a trusted folder. Answered with `Reply::Started`.
    Start {
        folder: String,
        /// The ID of an earlier session to continue.
        resume: Option<String>,
        model: Option<String>,
    },
    Say {
        thread: u64,
        text: String,
    },
    Allow {
        thread: u64,
        card: u64,
    },
    Deny {
        thread: u64,
        card: u64,
        /// Told to `claude`. May be empty.
        why: String,
    },
    /// Stop the current reply. The thread stays open.
    Interrupt {
        thread: u64,
    },
    /// Let `claude` finish what it is writing and end. Its open cards go away.
    Close {
        thread: u64,
    },
    /// End `claude` and everything it started, now.
    End {
        thread: u64,
    },
    /// End every thread and start nothing until `Resume`.
    StopEverything {},
    Resume {},
    /// End the background process. Refused while a thread is running.
    Quit {},
    /// This window is closing. Threads carry on.
    Bye {},
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Done {},
    Look(Look),
    Started { thread: u64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// The folder with every link followed. Use this exact text in later requests.
    pub folder: String,
    pub program: String,
    /// What `claude` would do by itself in this folder. Safe to show. All of it must be shown.
    pub findings: Vec<String>,
    pub seen: u64,
    /// The person has trusted this folder already, when the findings and the program were the same.
    pub trusted: bool,
}

/// A line from the background process.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Message {
    /// Always the first.
    Welcome {
        version: u32,
    },
    Answer {
        id: u64,
        result: Result<Reply, String>,
    },
    /// Something happened in a thread. Numbers go up by one. A gap means this window fell behind, and
    /// a `State` follows.
    Event {
        number: u64,
        thread: u64,
        event: Event,
    },
    /// Everything as it is now. Replaces whatever the window had.
    State(State),
}

/// All text is safe to show, except in `Said`, which is what the person typed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Started {
        folder: String,
        program: String,
        resume: Option<String>,
        /// What the folder was allowed to make `claude` do by itself.
        findings: Vec<String>,
    },
    Ready {},
    Loaded {
        session: String,
        version: String,
        mode: String,
    },
    Said {
        text: String,
    },
    /// The next piece of the reply.
    Text {
        text: String,
    },
    /// `claude` is using a tool, whether or not it asks first.
    Tool {
        call: String,
        tool: String,
        details: String,
    },
    ToolDone {
        call: String,
        ok: bool,
        /// The start of what came back. It says how much is left out.
        result: String,
    },
    Card(Card),
    /// `claude` no longer needs an answer, or has ended.
    CardGone {
        card: u64,
    },
    /// The person answered. `allowed` says what `claude` was really told.
    Answered {
        card: u64,
        allowed: bool,
    },
    TurnEnded {
        ok: bool,
        reason: String,
    },
    /// The conversation so far was cleared or replaced with a summary.
    ContextLost {},
    /// A message nobody here understands. Nothing was allowed because of it.
    Unknown {
        what: String,
    },
    /// A line of `claude`'s error output.
    Complaint {
        text: String,
    },
    /// Something this app did or could not do.
    Notice {
        text: String,
    },
    Ended {
        code: Option<i32>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub card: u64,
    pub tool: String,
    /// The full request. All of it must be shown.
    pub details: String,
    /// The `Tool` event this belongs to. Empty if unknown.
    pub call: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct State {
    /// Every event up to and including this number is part of this state.
    pub number: u64,
    /// "Stop everything" is in force.
    pub stopped: bool,
    pub trusted: Vec<String>,
    pub threads: Vec<Thread>,
    /// A problem the person should know about, such as a full disk.
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub thread: u64,
    pub folder: String,
    pub session: Option<String>,
    pub status: Status,
    pub cards: Vec<Card>,
    pub reply: Option<Reading>,
}

/// The piece of reply being written now: all `Text` since the last `Said`, `Tool`, `ContextLost` or
/// `TurnEnded`. Later `Text` events continue it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// The number of the event it began with.
    pub began: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Starting,
    /// Nothing to do until the person says something.
    Idle,
    Working,
    /// Waiting for the person to answer a card.
    Waiting,
}
