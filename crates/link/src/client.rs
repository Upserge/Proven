//! The window's end.
use crate::{system, Ask, Conn, Hello, Message, Reply, Request, RUNNING, UNHEARD, VERSION};
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Longest message either way.
const MOST: u64 = 512 * 1024 * 1024;

/// Reads messages, one per line, up to a length limit.
pub struct Lines<R> {
    from: BufReader<R>,
    most: u64,
    line: Vec<u8>,
}

impl<R: Read> Lines<R> {
    pub fn new(from: R, most: u64) -> Self {
        Self { from: BufReader::with_capacity(1 << 16, from), most, line: Vec::new() }
    }

    /// The next line, or `None` at the end. A line cut short, or longer than the limit, is an error.
    pub fn read(&mut self) -> io::Result<Option<&[u8]>> {
        self.line.clear();
        let n = self.from.by_ref().take(self.most).read_until(b'\n', &mut self.line)?;
        match self.line.last() {
            None => Ok(None),
            Some(b'\n') => Ok(Some(&self.line[..n - 1])),
            Some(_) => Err(io::Error::other("a message was cut short or too long")),
        }
    }
}

#[derive(Debug)]
pub enum OpenError {
    /// A background process from another version of the app is running, and did not quit because of this:
    /// `RUNNING` or `UNHEARD`.
    OtherVersion(String),
    Failed(io::Error),
}

impl From<io::Error> for OpenError {
    fn from(e: io::Error) -> Self {
        Self::Failed(e)
    }
}

struct Out {
    conn: Conn,
    turn: Mutex<()>,
    next: AtomicU64,
}

impl Out {
    fn send(&self, request: Request) -> io::Result<u64> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut line = serde_json::to_vec(&Ask { id, request })?;
        line.push(b'\n');
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        (&self.conn).write_all(&line)?;
        Ok(id)
    }
}

impl Drop for Out {
    fn drop(&mut self) {
        // If this fails, the background process has gone or will notice by itself.
        let _ = self.send(Request::Bye {});
    }
}

/// Sends requests. Copies share one connection, which closes when the last copy is dropped.
#[derive(Clone)]
pub struct Sender(Arc<Out>);

impl Sender {
    /// Returns the number that the answer will carry.
    pub fn send(&self, request: Request) -> io::Result<u64> {
        self.0.send(request)
    }
}

pub struct Receiver {
    lines: Lines<Conn>,
    /// The background process's own process number.
    pub process: u32,
    /// The version of the app that it is part of.
    pub app: String,
}

impl Receiver {
    /// Waits for the next message. `None` means the background process has ended or let go: open a
    /// new connection, and forget any request that has no answer yet.
    pub fn receive(&mut self) -> io::Result<Option<Message>> {
        Ok(match self.lines.read()? {
            Some(line) => Some(serde_json::from_slice(line)?),
            None => None,
        })
    }
}

/// Connects to the background process, starting it from `program` if it is not running.
pub fn open(home: &Path, program: &Path) -> Result<(Sender, Receiver), OpenError> {
    let mut until = Instant::now() + Duration::from_secs(15);
    let mut started: Option<Instant> = None;
    let mut extra = None;
    loop {
        let e = match connect(home) {
            Ok((sender, receiver, VERSION)) if beside(program, receiver.process) => {
                return Ok((sender, receiver))
            }
            Ok((sender, receiver, _)) if ours_to_end(program, receiver.process) => {
                match answer(receiver, sender.send(Request::Quit {})?) {
                    Some(Err(why)) if why == RUNNING || why == UNHEARD => {
                        return Err(OpenError::OtherVersion(why))
                    }
                    _ => io::Error::other("the older background process did not end"),
                }
            }
            Ok(_) => io::Error::other("another program answered instead of the background process"),
            Err(e) => e,
        };
        if Instant::now() > until {
            return Err(e.into());
        }
        // A second start is harmless: only one background process can hold the folder.
        if started.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            let extra = extra.get_or_insert_with(|| {
                let found = from_shell(program);
                until = Instant::now() + Duration::from_secs(15);
                found
            });
            launch(home, program, extra)?;
            started = Some(Instant::now());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Connects to the background process that runs `program`, if it is there and has the same version. Never
/// starts one or asks one to end.
pub fn join(home: &Path, program: &Path) -> io::Result<(Sender, Receiver)> {
    match connect(home)? {
        (sender, receiver, VERSION) if beside(program, receiver.process) => Ok((sender, receiver)),
        _ => Err(io::Error::other("the background process is not the one for this window")),
    }
}

/// Ends the background process that runs `program`, whatever its version, with every chat that runs in it.
/// Waits until it is gone, but not forever. Fine if there is none.
pub fn make_way(home: &Path, program: &Path) -> io::Result<()> {
    let (home, program) = (home.to_owned(), program.to_owned());
    let (done, wait) = std::sync::mpsc::channel();
    // One that is stuck may never answer. Then this thread is left behind.
    std::thread::Builder::new().name("make-way".into()).spawn(move || {
        let _ = done.send(ask_to_make_way(&home, &program));
    })?;
    wait.recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|_| Err(io::Error::other("the background process does not answer")))
}

fn ask_to_make_way(home: &Path, program: &Path) -> io::Result<()> {
    let (sender, receiver, _) = match connect(home) {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused) => {
            return Ok(())
        }
        r => r?,
    };
    let process = receiver.process;
    if !ours_to_end(program, process) {
        return Err(io::Error::other("another program answered instead of the background process"));
    }
    let wait = match answer(receiver, sender.send(Request::MakeWay {})?) {
        Some(Err(why)) => return Err(io::Error::other(why)),
        Some(Ok(_)) => 20,
        // One that hangs up without an answer does not know the request.
        None => 2,
    };
    let until = Instant::now() + Duration::from_secs(wait);
    while system::runs(process) {
        if Instant::now() > until {
            return Err(io::Error::other("the background process did not end"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// The answer to a request, which can come after other news. `None` if the connection ends first.
fn answer(mut from: Receiver, asked: u64) -> Option<Result<Reply, String>> {
    while let Ok(Some(message)) = from.receive() {
        match message {
            Message::Answer { id, result } if id == asked => return Some(result),
            _ => {}
        }
    }
    None
}

/// May a window next to `program` ask this process to end? Not one that belongs to another copy of the app.
fn ours_to_end(program: &Path, process: u32) -> bool {
    beside(program, process) || system::uninstalled(process)
}

/// Does this process run a program from the same folder as `program`?
fn beside(program: &Path, process: u32) -> bool {
    let folder = program.parent().and_then(|f| f.canonicalize().ok());
    folder.is_some() && system::program_folder(process).ok() == folder
}

/// Connects to a background process that is already running. Also returns its version.
pub fn connect(home: &Path) -> io::Result<(Sender, Receiver, u32)> {
    let conn = Conn::connect(home)?;
    let process = conn.peer()?;
    let mut hello = serde_json::to_vec(&Hello { version: VERSION })?;
    hello.push(b'\n');
    (&conn).write_all(&hello)?;
    let mut receiver = Receiver { lines: Lines::new(conn.clone(), MOST), process, app: String::new() };
    let Some(Message::Welcome { version, app }) = receiver.receive()? else {
        return Err(io::Error::other("the background process refused this window"));
    };
    receiver.app = app;
    let out = Out { conn, turn: Mutex::new(()), next: AtomicU64::new(1) };
    Ok((Sender(Arc::new(out)), receiver, version))
}

/// What the background process, and so `claude`, has to be told beyond what this program was told. A Mac
/// does not tell an app what the person's shell sets up, such as where `claude` is.
fn from_shell(program: &Path) -> Vec<(OsString, OsString)> {
    #[cfg(target_os = "macos")]
    if std::env::var_os("SHLVL").is_none() {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
        let mut found = crate::shell::environment(Path::new(&shell), program, Duration::from_secs(10));
        // As Terminal does it. Without this, many programs only know the letters of English.
        if !found.iter().any(|(k, _)| k == "LC_ALL" || k == "LC_CTYPE" || k == "LANG") {
            found.push(("LC_CTYPE".into(), "UTF-8".into()));
        }
        return found;
    }
    let _ = program;
    Vec::new()
}

/// Starts the background process so that it outlives this one.
fn launch(home: &Path, program: &Path, extra: &[(OsString, OsString)]) -> io::Result<()> {
    let mut cmd = Command::new(program);
    // Not the current folder: a running program keeps its folder from being moved or deleted.
    if let Some(folder) = program.parent().filter(|p| p.is_absolute()) {
        cmd.current_dir(folder);
    }
    cmd.envs(extra.iter().map(|(k, v)| (k, v)));
    cmd.env("PROVEN_HOME", home).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = system::spawn_apart(&mut cmd)?;
    // On Unix an ended child stays listed until someone collects it.
    std::thread::Builder::new().name("background-process".into()).spawn(move || child.wait())?;
    Ok(())
}
