//! What the person's shell sets up, such as the search path. For systems that do not tell it to apps.
use crate::system::spawn_apart;
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The argument that makes the background process only call `tell`.
pub const TELL: &str = "--environment";
/// What the shell is told for this. Neither is passed on further.
const PROGRAM: &str = "PROVEN_TELLS";
const MARK: &str = "PROVEN_MARK";

/// Starts the shell as a new terminal window would, and has it run `program` with `TELL`. Nothing if that
/// does not work or takes longer than `limit`: what a shell runs at its start can wait for the person.
pub fn environment(shell: &Path, program: &Path, limit: Duration) -> Vec<(OsString, OsString)> {
    ask(shell, program, limit).unwrap_or_default()
}

fn ask(shell: &Path, program: &Path, limit: Duration) -> io::Result<Vec<(OsString, OsString)>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
    // Tells the answer from what the person's own commands print.
    let mark = format!("proven-{}-{}", std::process::id(), now.as_nanos());
    let mut cmd = Command::new(shell);
    // This name makes it a login shell. Not every shell takes `-l` together with something else.
    let mut name = OsString::from("-");
    name.push(shell.file_name().unwrap_or_default());
    cmd.arg0(name);
    // Every usual shell reads this line in the same way, whatever is in the name of the program.
    cmd.args(["-i", "-c", &format!("exec \"${PROGRAM}\" {TELL}")]);
    cmd.env(PROGRAM, program).env(MARK, &mark);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = spawn_apart(&mut cmd)?;
    let out = child.stdout.take().ok_or_else(|| io::Error::other("no output"))?;
    let (done, wait) = channel();
    std::thread::Builder::new().name("shell".into()).spawn(move || {
        // Not until the end of the output: something that the shell left running can hold it open.
        let _ = done.send(read(BufReader::new(out), mark.as_bytes()));
    })?;
    let found = wait.recv_timeout(limit);
    if !matches!(found, Ok(Some(_))) {
        if let Ok(id) = i32::try_from(child.id()) {
            // SAFETY: a plain system call. The shell leads its own group and has not been collected yet.
            unsafe { libc::kill(-id, libc::SIGKILL) };
        }
    }
    std::thread::Builder::new().name("shell-end".into()).spawn(move || child.wait())?;
    found.ok().flatten().ok_or_else(|| io::Error::other("the shell did not say"))
}

/// Prints the environment for `environment`. False if nobody asked.
pub fn tell(mut to: impl Write) -> bool {
    let Some(mark) = std::env::var_os(MARK) else { return false };
    let mut all = [b"\0", mark.as_bytes(), b"\0"].concat();
    for (k, v) in std::env::vars_os() {
        all.extend([k.as_bytes(), b"=", v.as_bytes(), b"\0"].concat());
    }
    all.extend([mark.as_bytes(), b"\0"].concat());
    to.write_all(&all).and_then(|()| to.flush()).is_ok()
}

/// Everything between the two marks. `None` if one is missing.
fn read(mut from: impl BufRead, mark: &[u8]) -> Option<Vec<(OsString, OsString)>> {
    let mut found: Option<Vec<_>> = None;
    loop {
        let mut part = Vec::new();
        from.read_until(0, &mut part).ok()?;
        if part.pop() != Some(0) {
            return None;
        }
        match &mut found {
            None if part == mark => found = Some(Vec::new()),
            None => {}
            Some(_) if part == mark => return found,
            Some(all) => {
                let at = part.iter().position(|b| *b == b'=')?;
                let (k, v) = (OsStr::from_bytes(&part[..at]), part[at + 1..].to_vec());
                // These are about that shell, not about the person.
                if ![PROGRAM, MARK, "_", "SHLVL", "PWD", "OLDPWD"].iter().any(|own| k == *own) {
                    all.push((k.to_owned(), OsString::from_vec(v)));
                }
            }
        }
    }
}
