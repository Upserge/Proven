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
#[cfg(unix)]
pub mod shell;
pub use client::{connect, join, make_way, open, Lines, OpenError, Receiver, Sender};
pub use system::{program_folder, uninstalled, Conn, Listener};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Goes up with every change to the messages. A window only works with a background process of the same
/// version. `Hello`, `Welcome`, `Request::Quit`, `Request::MakeWay` and `Answer` must stay readable by every
/// version, so that after an update a newer window can ask an older background process to make way.
pub const VERSION: u32 = 9;

/// The version of the app that this program is part of. Another one is set only to test updates.
pub const APP: &str = match option_env!("PROVEN_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Why a background process does not quit when it is asked to. Any other reason passes by itself. Every version
/// has to know these.
pub const RUNNING: &str = "Threads are still running.";
pub const UNHEARD: &str = "A chat has not heard yet what another one said last.";

/// The folder in `home` for pictures that the person pasted. A message names each one as `@"path"`, and
/// deleting its chat deletes it.
pub const PICTURES: &str = "pictures";

/// The person's private folder for this app. `PROVEN_HOME` replaces it.
pub fn home() -> Option<PathBuf> {
    let set = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    set("PROVEN_HOME").or_else(|| {
        if cfg!(windows) {
            Some(set("LOCALAPPDATA")?.join("Proven"))
        } else if cfg!(target_os = "macos") {
            Some(set("HOME")?.join("Library/Application Support/Proven"))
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
/// after answers to later requests, so that a slow disk never holds up a stop. So can the answers about
/// saved chats and notes, from `Chats` to `RemoveNote`.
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
        /// A saved chat to continue. A new chat when left out.
        chat: Option<u64>,
        model: Option<String>,
        /// What `claude` chooses when left out.
        effort: Option<Effort>,
        mode: Mode,
        /// A new chat becomes the main chat of a project: Claude can start other chats from it, in the same
        /// folder, and hears when they are done. A saved chat stays what it is.
        main: bool,
    },
    /// The person chose how much Claude thinks before it answers. `Thread::effort` says what it does,
    /// because not every model can do all of them.
    SetEffort {
        thread: u64,
        effort: Effort,
    },
    /// The person chose how much Claude may do without asking in a running thread. A change of
    /// `Thread::mode` follows.
    SetMode {
        thread: u64,
        mode: Mode,
    },
    /// The same for a saved chat that does not run, for when its main chat starts it again.
    KeepMode {
        chat: u64,
        mode: Mode,
    },
    Say {
        thread: u64,
        text: String,
    },
    Allow {
        thread: u64,
        card: u64,
        /// How to go on after a plan. Refused for other cards.
        then: Option<Mode>,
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
    /// Saved chats, most recently used first. Answered with `Reply::Chats`.
    Chats {
        most: u32,
        skip: u32,
    },
    /// Chats where one entry, or the title, contains every word. Answered with `Reply::Found`.
    Search {
        words: String,
        most: u32,
    },
    /// The newest entries of a chat before entry `before`, oldest first. Answered with
    /// `Reply::Entries`.
    Entries {
        chat: u64,
        before: Option<u64>,
        most: u32,
    },
    RenameChat {
        chat: u64,
        title: String,
    },
    /// Deletes every copy, including what `claude` keeps and the activity record. Refused while a
    /// thread is running the chat. Answered with `Reply::Deleted`.
    DeleteChat {
        chat: u64,
    },
    /// The notes that the chats in this folder share, oldest first. Answered with `Reply::Notes`.
    Notes {
        folder: String,
    },
    /// The person writes a note, or a better version of note `replaces`. To change one that is waiting,
    /// use `ApproveNote`. Answered with `Reply::NoteSaved`.
    SaveNote {
        folder: String,
        text: String,
        replaces: Option<u64>,
    },
    /// The person lets the chats have a waiting note. Refused if it changed since it was shown.
    ApproveNote {
        folder: String,
        note: u64,
        /// As it was shown.
        replaces: Option<u64>,
        /// The person's own words, if they changed it first.
        text: Option<String>,
    },
    /// Deletes a note and the older versions of it. Chats that have it are told that it no longer holds.
    /// Refused if it changed since it was shown.
    RemoveNote {
        folder: String,
        note: u64,
        /// As it was shown.
        status: NoteStatus,
    },
    /// Every day that has a picture, the newest first. Answered with `Reply::Pictures`.
    Pictures {},
    /// End the background process. Refused while a thread is running.
    Quit {},
    /// End every thread and then the background process, for an update or because the app is removed. The
    /// chats stay saved.
    MakeWay {},
    /// This window is closing. Threads carry on.
    Bye {},
}

/// How much Claude may do without asking, from the least to the most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// It looks around and writes a plan. Changes wait until the person approves the plan.
    Plan,
    /// It asks before it changes or runs anything.
    #[default]
    Ask,
    /// It changes and deletes files in the folder without asking, and asks for everything else.
    Edits,
}

/// How much Claude thinks before it answers. These are also the names that `claude` uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub const ALL: [(Self, &str); 5] = [
        (Self::Low, "low"),
        (Self::Medium, "medium"),
        (Self::High, "high"),
        (Self::Xhigh, "xhigh"),
        (Self::Max, "max"),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(e, _)| *e == self).map_or("", |(_, name)| name)
    }

    pub fn read(name: &str) -> Option<Self> {
        Self::ALL.iter().find(|(_, n)| *n == name).map(|(e, _)| *e)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Done {},
    Look(Look),
    Started {
        thread: u64,
        /// `None` when the chat cannot be saved. `State::trouble` says why.
        chat: Option<u64>,
    },
    Chats(Vec<Chat>),
    Found(Vec<Found>),
    Entries(Vec<Entry>),
    /// Files that could not be removed yet, and why. They are tried again later.
    Deleted {
        left: Vec<String>,
    },
    Notes(Vec<Note>),
    Pictures(Vec<Day>),
    /// The number of the note that says this now. It can be an older one with the same words.
    NoteSaved {
        note: u64,
    },
}

/// One thing that the chats in a folder know.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub note: u64,
    /// Exactly what a chat gets. `None` once it was deleted.
    pub text: Option<String>,
    pub from: Author,
    /// Milliseconds since 1970.
    pub at: u64,
    pub status: NoteStatus,
    /// The note that this one corrects, or would correct.
    pub replaces: Option<u64>,
    pub replaced_by: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Author {
    Person,
    /// A saved chat, or `None` if it is not saved any more.
    Chat(Option<u64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteStatus {
    /// Its chat may have read something from the web or a connected tool, so no other chat gets it
    /// before the person approves it.
    Waiting,
    InUse,
    Replaced,
}

/// A saved chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chat {
    pub chat: u64,
    /// Empty until the person has said something.
    pub title: String,
    pub folder: String,
    /// Milliseconds since 1970.
    pub changed: u64,
    pub team: Team,
}

/// What a chat has to do with other chats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Team {
    #[default]
    Alone,
    /// The main chat of a project.
    Main,
    /// This main chat started it. It may have been deleted since.
    StartedBy(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub chat: Chat,
    /// The newest entry that fits and the words around the match. `None` when only the title fits.
    pub entry: Option<(u64, String)>,
}

/// One thing said or done in a saved chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub entry: u64,
    pub kind: Kind,
    /// Milliseconds since 1970.
    pub at: u64,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Said,
    Reply,
    /// A tool that needed an answer. The first line of the text is its name.
    Allowed,
    Denied,
    /// It was never answered.
    Unanswered,
    /// `claude` changed a file. The first line says how many lines are new and how many are gone, and
    /// which file: `+2 -1 /work/app/main.rs`. Below it are the lines, as in `diff -u` without its head.
    Changed,
    /// Another chat wrote this to Claude here. The first line is the number of that chat.
    Passed,
    /// Claude started another chat from this one. The first line is its number, and the second its title.
    Began,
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
        /// The version of the app, such as `1.2.3`.
        #[serde(default)]
        app: String,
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
        chat: Option<u64>,
        /// The session that is continued, or the file it is continued from.
        resume: Option<String>,
        /// What the folder was allowed to make `claude` do by itself.
        findings: Vec<String>,
        /// The chat shares notes with the others in this folder.
        notes: bool,
        mode: Mode,
        team: Team,
    },
    /// Claude is in this mode now, because the person chose it or because it began a plan by itself.
    Mode {
        mode: Mode,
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
    /// Something that another chat wrote, given to `claude`. It is safe to show, but not from the person.
    Passed {
        from: u64,
        text: String,
    },
    /// Claude started another chat from this one.
    Began {
        chat: u64,
        title: String,
    },
    /// Notes of this project that `claude` gets with the next `Said`: new ones, and ones that changed.
    Notes {
        notes: Vec<u64>,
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
    /// A tool changed a file. `change` says what, as an entry of kind `Changed` does.
    Changed {
        call: String,
        change: String,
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
    /// Chats of this project have something for this main chat, but no more messages may pass until the
    /// person says something.
    Held {},
    /// Claude finished something, and this is the picture of the day now. It is
    /// not part of the record or of the saved chat.
    Painted {
        picture: Picture,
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
    /// `details` is a plan that Claude wants to begin with. Empty if it did not say what the plan is.
    pub plan: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct State {
    /// Every event up to and including this number is part of this state.
    pub number: u64,
    /// "Stop everything" is in force.
    pub stopped: bool,
    pub trusted: Vec<String>,
    pub threads: Vec<Thread>,
    /// How many notes wait for the person, for each folder that has any. A new state follows every change
    /// to a note, so a window that shows them can ask again.
    pub notes_waiting: BTreeMap<String, u32>,
    /// How much of the person's plan is used, as the model service last said.
    pub limits: BTreeMap<Span, Limit>,
    /// The picture of the day. `None` if what was kept of earlier ones cannot be read.
    pub picture: Option<Picture>,
    /// A problem the person should know about, such as a full disk.
    pub trouble: Option<String>,
}

/// The layers that a picture has when it is full.
pub const LAYERS: u8 = 8;

/// What it takes to paint the picture of a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// The same for all pictures of a person.
    pub seed: u32,
    pub day: Day,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Day {
    /// Days since 1970, as `today` counts them.
    pub day: i32,
    /// One for each thing that was finished, up to `LAYERS`.
    pub layers: u8,
}

/// Which day it is where the person is. It begins at four in the morning, so that work after midnight still
/// belongs to the day before.
pub fn today() -> i32 {
    day_of(chrono::Local::now().naive_local())
}

fn day_of(now: chrono::NaiveDateTime) -> i32 {
    (now - chrono::TimeDelta::hours(4)).date().to_epoch_days()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_day_begins_at_four() {
        let at = |h| {
            chrono::NaiveDate::from_ymd_opt(1970, 1, 3)
                .and_then(|d| d.and_hms_opt(h, 0, 0))
                .map(super::day_of)
        };
        assert_eq!((at(3), at(4), at(23)), (Some(1), Some(2), Some(2)));
    }
}

/// What a limit of the person's plan counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    FiveHours,
    Week,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    /// It can be more than 100.
    pub percent: u32,
    /// Seconds since 1970, when it begins again.
    pub resets: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub thread: u64,
    pub folder: String,
    pub chat: Option<u64>,
    pub session: Option<String>,
    pub status: Status,
    pub mode: Mode,
    pub team: Team,
    /// `None` until `claude` says it, or if its model has none.
    pub effort: Option<Effort>,
    /// How full the conversation is: what is used, and all there is. `None` until the first answer.
    pub context: Option<(u64, u64)>,
    pub cards: Vec<Card>,
    pub reply: Option<Reading>,
}

/// The piece of reply being written now: all `Text` since the last `Said`, `Passed`, `Tool`, `ContextLost` or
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
