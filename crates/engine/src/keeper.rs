//! Hosts the chat history. It has a thread of its own, so a slow disk never holds up an approval.
use crate::engine::Engine;
use proven_history::{Answer, ChatId, Claude, Event as Saved, History};
use proven_link::Event;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Weak;
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce(&mut History) -> Result<(), String> + Send>;

#[derive(Clone)]
pub struct Keeper(Sender<Job>);

/// Its other end, until the engine is there.
pub struct Todo(Receiver<Job>);

/// The last pieces of a reply are saved after this much silence.
const QUIET: Duration = Duration::from_millis(500);

/// After a problem everything is tried again, first soon and then less and less often.
const SOON: Duration = Duration::from_secs(1);
const LATER: Duration = Duration::from_secs(60);

impl Todo {
    /// `folder` is only for the history. Problems are shown to the person through `engine`.
    pub fn run(self, folder: PathBuf, engine: Weak<Engine>) -> std::io::Result<()> {
        let todo = self.0;
        std::thread::Builder::new().name("history".into()).spawn(move || {
            let tell = |problem: Option<String>| {
                if let Some(e) = engine.upgrade() {
                    e.history_trouble(problem);
                }
            };
            let claude = Claude::usual(|k| std::env::var_os(k)).ok_or("claude's own folder was not found");
            let history = claude
                .map_err(str::to_owned)
                .and_then(|c| History::open(&folder, c).map_err(|e| e.to_string()));
            let mut history = match history {
                Ok(h) => h,
                // Every job is dropped from here on, and whoever waits for one is told.
                Err(e) => return tell(Some(format!("Chats are not being saved: {e}"))),
            };
            // While there is a problem: when to try again, and how long to wait after that.
            let mut again = Some((Instant::now(), SOON));
            loop {
                let done = match todo.recv_timeout(QUIET) {
                    Ok(job) => job(&mut history),
                    Err(RecvTimeoutError::Timeout) => history.flush().map_err(|e| e.to_string()),
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                if let Err(e) = done {
                    again = again.or_else(|| Some((Instant::now() + SOON, SOON)));
                    tell(Some(format!("The chat history has a problem: {e}")));
                }
                // The problem stays in sight until everything has been saved after all.
                if let Some((_, wait)) = again.filter(|(at, _)| *at <= Instant::now()) {
                    let problem = everything(&mut history);
                    again = problem.is_some().then(|| (Instant::now() + wait, LATER.min(wait * 2)));
                    tell(problem);
                }
            }
        })?;
        Ok(())
    }
}

/// Saves and copies whatever is missing, and returns what is still wrong.
fn everything(history: &mut History) -> Option<String> {
    let problems = match history.flush().and_then(|()| history.catch_up()) {
        Ok(p) => p,
        Err(e) => vec![e.to_string()],
    };
    (!problems.is_empty()).then(|| format!("The chat history has a problem: {}", problems.join("\n")))
}

impl Keeper {
    pub fn new() -> (Self, Todo) {
        let (jobs, todo) = channel();
        (Self(jobs), Todo(todo))
    }

    /// Asks the history something and waits. Never call this while holding `All`: the history may be
    /// waiting for that to report a problem.
    pub fn ask<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut History) -> proven_history::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        // The person who asked is told about an error, so it is not reported a second time.
        self.wait(f, |_| Ok(()))
    }

    /// The same, for something the person did not ask for.
    pub fn ask_and_report<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut History) -> proven_history::Result<T> + Send + 'static,
    ) -> Result<T, String> {
        self.wait(f, |problem| problem.map_or(Ok(()), Err))
    }

    fn wait<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut History) -> proven_history::Result<T> + Send + 'static,
        report: fn(Option<String>) -> Result<(), String>,
    ) -> Result<T, String> {
        let (answer, wait) = channel();
        let job: Job = Box::new(move |h| {
            let done = f(h).map_err(|e| e.to_string());
            let problem = done.as_ref().err().cloned();
            let _ = answer.send(done);
            report(problem)
        });
        let gone = "The chat history is not available.";
        self.0.send(job).map_err(|_| gone)?;
        wait.recv().map_err(|_| gone)?
    }

    /// Removes a chat in which nothing was said, without waiting.
    pub fn forget(&self, chat: u64) {
        let job: Job = Box::new(move |h| h.delete(ChatId(chat)).map(drop).map_err(|e| e.to_string()));
        let _ = self.0.send(job);
    }

    /// Keeps the number of a mode, without waiting.
    pub fn keep_mode(&self, chat: u64, mode: u8) {
        let job: Job = Box::new(move |h| h.keep_mode(ChatId(chat), mode).map_err(|e| e.to_string()));
        let _ = self.0.send(job);
    }

    /// Saves what happened in a thread, without waiting.
    pub fn save(&self, thread: u64, event: &Event) {
        // Only copied here. Everything slow happens on the other side.
        let job: Job = match event.clone() {
            Event::Said { text } => then(thread, move |f| f(Saved::Said(&text))),
            Event::Passed { from, text } => {
                then(thread, move |f| f(Saved::Passed(&format!("{from}\n{text}"))))
            }
            Event::Began { chat, title } => {
                then(thread, move |f| f(Saved::Began(&format!("{chat}\n{title}"))))
            }
            Event::Text { text } => then(thread, move |f| f(Saved::Reply(&text))),
            Event::Loaded { session, version, .. } => {
                then(thread, move |f| f(Saved::Loaded { session: &session, version: &version }))
            }
            Event::Card(c) => {
                then(thread, move |f| f(Saved::Tool { card: c.card, name: &c.tool, details: &c.details }))
            }
            Event::Answered { card, allowed } => {
                let answer = if allowed { Answer::Allowed } else { Answer::Denied };
                then(thread, move |f| f(Saved::Answered { card, answer }))
            }
            Event::CardGone { card } => {
                then(thread, move |f| f(Saved::Answered { card, answer: Answer::Cancelled }))
            }
            Event::Changed { change, .. } => then(thread, move |f| f(Saved::Changed(&change))),
            Event::TurnEnded { .. } => then(thread, |f| f(Saved::TurnEnded)),
            Event::Ended { .. } => then(thread, |f| f(Saved::Ended)),
            _ => return,
        };
        // If the history has stopped, that has been reported already.
        let _ = self.0.send(job);
    }
}

fn then(
    thread: u64,
    f: impl FnOnce(&mut dyn FnMut(Saved) -> proven_history::Result<()>) -> proven_history::Result<()>
        + Send
        + 'static,
) -> Job {
    Box::new(move |h| f(&mut |e| h.record(thread, e)).map_err(|e| e.to_string()))
}
