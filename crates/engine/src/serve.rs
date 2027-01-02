//! Windows: letting them in, answering them, and sending each one what it has not seen.
use crate::engine::Engine;
use crate::files::{private_file, private_folder};
use proven_link::{Ask, Conn, Hello, Lines, Listener, Message, Reply, Request, APP, VERSION};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::{OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Longest request.
const MOST: u64 = 64 << 20;
/// Sent to one window before looking again for anything more urgent.
const BATCH: usize = 1 << 20;
/// A window with this many answers waiting is not reading them.
const ANSWERS: usize = 1000;

/// How long the chats that were told to end have for it. Leaving ends them in any case.
const ENDING: Duration = Duration::from_secs(10);

/// Requests from one window that may be waiting for a disk at the same time.
const SLOW: usize = 8;

/// Runs until asked to quit, or until no window and no thread has been there for `idle`. Only programs
/// from the folder `windows` may connect. This stops a script that claude started in a way that hides
/// where it came from. `None` lets in every program of this person.
pub fn serve(home: &Path, idle: Duration, windows: Option<PathBuf>) -> io::Result<()> {
    private_folder(home)?;
    // Held until this process ends, however it ends. Only the holder may write in the folder.
    let lock = private_file(OpenOptions::new().write(true).create(true).truncate(false), &home.join("lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        // Another one is running already, which is all the window wanted.
        Err(TryLockError::WouldBlock) => return Ok(()),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    let mut listener = Listener::new(home)?;
    let engine = Engine::new(home)?;
    let tidying = Arc::clone(&engine);
    std::thread::Builder::new().name("tidy".into()).spawn(move || tidying.tidy())?;
    let letting_in = Arc::clone(&engine);
    std::thread::Builder::new().name("door".into()).spawn(move || loop {
        match listener.accept() {
            Ok(conn) => {
                let (engine, windows) = (Arc::clone(&letting_in), windows.clone());
                // If there is no room for another thread, this window is turned away.
                let _ = std::thread::Builder::new()
                    .name("window".into())
                    .spawn(move || Window::new(&engine, conn).run(windows.as_deref()));
            }
            // Not worth ending every session for. Waiting keeps a lasting problem from using up the
            // processor.
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    })?;

    let (mut since, mut busy) = (Instant::now(), false);
    let mut all = engine.lock();
    loop {
        if all.quitting {
            // What the chats said last is still written down.
            let until = Instant::now() + ENDING;
            while (!all.threads.is_empty() || all.slow > 0) && Instant::now() < until {
                all = engine.wait_for(all, Duration::from_millis(50));
            }
            // Let the answer reach the window.
            drop(all);
            engine.save_all();
            std::thread::sleep(Duration::from_millis(200));
            return Ok(());
        }
        // Counted from the moment the last window or thread went away.
        if busy || !all.idle() {
            since = Instant::now();
            busy = !all.idle();
        }
        match idle.checked_sub(since.elapsed()) {
            // Set before leaving, so that a request arriving now cannot start anything.
            None => all.quitting = true,
            Some(left) => all = engine.wait_for(all, left.max(Duration::from_millis(1))),
        }
    }
}

struct Window {
    engine: Arc<Engine>,
    conn: Conn,
    /// Answers not sent yet. `None` once the window has gone. Always locked after `Engine::lock`.
    answers: Mutex<Option<VecDeque<String>>>,
    slow: AtomicUsize,
}

fn json(v: &impl Serialize) -> io::Result<String> {
    Ok(serde_json::to_string(v)?)
}

impl Window {
    fn new(engine: &Arc<Engine>, conn: Conn) -> Arc<Self> {
        let answers = Mutex::new(Some(VecDeque::new()));
        Arc::new(Self { engine: Arc::clone(engine), conn, answers, slow: AtomicUsize::new(0) })
    }

    fn run(self: Arc<Self>, from: Option<&Path>) {
        // Any error means the window has gone or is not one of ours. Threads carry on either way.
        let _ = self.talk(from);
        self.conn.hang_up();
    }

    fn talk(self: &Arc<Self>, from: Option<&Path>) -> io::Result<()> {
        // Fails if the other end belongs to another person.
        let pid = self.conn.peer()?;
        if self.engine.lock().owns(pid) {
            return Err(io::Error::other("claude may not answer for the person"));
        }
        // After the check above, because this fails for a process that has ended. One that claude
        // started and that has just been ended would otherwise no longer be recognised.
        let folder = proven_link::program_folder(pid)?;
        if from.is_some_and(|f| f != folder) {
            return Err(io::Error::other("this is not our window"));
        }
        let mut lines = Lines::new(self.conn.clone(), MOST);
        let Some(hello) = lines.read()? else { return Ok(()) };
        let hello: Hello = serde_json::from_slice(hello)?;
        self.send(&json(&Message::Welcome { version: VERSION, app: APP.into() })?)?;
        if hello.version != VERSION {
            // All a window of another version can do is ask this process to make way for its own.
            let Some(line) = lines.read()? else { return Ok(()) };
            let ask: Ask = serde_json::from_slice(line)?;
            let result = match ask.request {
                r @ (Request::Quit {} | Request::MakeWay {}) => self.engine.request(r),
                _ => Err("This window is from another version of the app.".into()),
            };
            self.send(&json(&Message::Answer { id: ask.id, result })?)?;
            // Hanging up at once could lose the answer.
            let _ = lines.read();
            return Ok(());
        }
        self.engine.lock().windows += 1;
        let me = Arc::clone(self);
        let sending = std::thread::Builder::new().name("to-window".into()).spawn(move || {
            let _ = me.feed();
            me.conn.hang_up();
        });
        let r = sending.and_then(|_| self.listen(&mut lines));
        let mut all = self.engine.lock();
        *self.answers.lock().unwrap_or_else(PoisonError::into_inner) = None;
        all.windows -= 1;
        drop(all);
        self.engine.wake();
        r
    }

    fn listen(self: &Arc<Self>, lines: &mut Lines<Conn>) -> io::Result<()> {
        while let Some(line) = lines.read()? {
            // Anything not understood is refused, and the window carries on.
            let (id, result) = match serde_json::from_slice::<Ask>(line) {
                Ok(Ask { request: Request::Bye {}, .. }) => return Ok(()),
                Ok(ask) if slow(&ask.request) => {
                    let mut all = self.engine.lock();
                    if all.quitting {
                        drop(all);
                        self.answer(ask.id, Err("The background process is ending. Try again.".into()))?;
                        continue;
                    }
                    if self.slow.fetch_add(1, Ordering::Relaxed) < SLOW {
                        all.slow += 1;
                        drop(all);
                        let counted = Slow(Arc::clone(self));
                        std::thread::Builder::new().name("slow-request".into()).spawn(move || {
                            let me = Arc::clone(&counted.0);
                            let result = me.engine.request(ask.request);
                            drop(counted);
                            if me.answer(ask.id, result).is_err() {
                                me.conn.hang_up();
                            }
                        })?;
                        continue;
                    }
                    drop(all);
                    self.slow.fetch_sub(1, Ordering::Relaxed);
                    (ask.id, Err("Still busy with earlier requests. Try again.".into()))
                }
                Ok(ask) => (ask.id, self.engine.request(ask.request)),
                Err(e) => (number(line), Err(format!("This request was not understood: {e}"))),
            };
            self.answer(id, result)?;
        }
        Ok(())
    }

    fn answer(&self, id: u64, result: Result<Reply, String>) -> io::Result<()> {
        let answer = json(&Message::Answer { id, result })?;
        // Taken so that a sender about to wait cannot miss this.
        let all = self.engine.lock();
        if let Some(a) = &mut *self.answers.lock().unwrap_or_else(PoisonError::into_inner) {
            if a.len() >= ANSWERS {
                return Err(io::Error::other("this window does not read its answers"));
            }
            a.push_back(answer);
        }
        drop(all);
        self.engine.wake();
        Ok(())
    }

    /// Sends events, then answers, then the state whenever the window needs it. An answer goes after all
    /// that happened before it, so that a window knows whether it includes an event.
    fn feed(&self) -> io::Result<()> {
        let (mut seen, mut version, mut needs_state) = (0, 0, true);
        loop {
            let mut out = Vec::new();
            let mut all = self.engine.lock();
            loop {
                let (events, last, missed) = all.log.after(seen, BATCH);
                out.extend(events);
                seen = last;
                match &mut *self.answers.lock().unwrap_or_else(PoisonError::into_inner) {
                    Some(a) if seen == all.log.last() => out.extend(a.drain(..).map(Arc::<str>::from)),
                    Some(_) => {}
                    None => return Ok(()),
                }
                needs_state |= missed || version != all.version;
                version = all.version;
                // The state says what is true after the newest event, so it goes after that one.
                if needs_state && seen == all.log.last() {
                    out.push(json(&Message::State(all.state()))?.into());
                    needs_state = false;
                }
                if !out.is_empty() {
                    break;
                }
                all = self.engine.wait(all);
            }
            drop(all);
            for line in out {
                self.send(&line)?;
            }
        }
    }

    fn send(&self, line: &str) -> io::Result<()> {
        (&self.conn).write_all(format!("{line}\n").as_bytes())
    }
}

/// Counts one slow request, until it is dropped in whatever way.
struct Slow(Arc<Window>);

impl Drop for Slow {
    fn drop(&mut self) {
        self.0.slow.fetch_sub(1, Ordering::Relaxed);
        self.0.engine.lock().slow -= 1;
    }
}

/// Requests that can wait for a disk. The others must never wait behind these.
fn slow(r: &Request) -> bool {
    match r {
        Request::Look { .. }
        | Request::Start { .. }
        | Request::Chats { .. }
        | Request::Search { .. }
        | Request::Entries { .. }
        | Request::RenameChat { .. }
        | Request::DeleteChat { .. }
        | Request::Notes { .. }
        | Request::SaveNote { .. }
        | Request::ApproveNote { .. }
        | Request::RemoveNote { .. } => true,
        Request::Trust { .. }
        | Request::Distrust { .. }
        | Request::Say { .. }
        | Request::SetMode { .. }
        | Request::KeepMode { .. }
        | Request::SetEffort { .. }
        | Request::Pictures {}
        | Request::Allow { .. }
        | Request::Deny { .. }
        | Request::Interrupt { .. }
        | Request::Close { .. }
        | Request::End { .. }
        | Request::StopEverything {}
        | Request::Resume {}
        | Request::Quit {}
        | Request::MakeWay {}
        | Request::Bye {} => false,
    }
}

/// The number of a request that was not understood, so that its sender can still be told. 0 if none.
fn number(line: &[u8]) -> u64 {
    let v: serde_json::Value = serde_json::from_slice(line).unwrap_or_default();
    v.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0)
}
