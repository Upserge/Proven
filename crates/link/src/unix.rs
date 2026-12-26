//! A Unix socket in the person's private folder.
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;

#[derive(Clone)]
pub struct Conn(Arc<UnixStream>);

fn address(home: &Path) -> PathBuf {
    home.join("window.sock")
}

impl Conn {
    pub fn connect(home: &Path) -> io::Result<Self> {
        let conn = Self(Arc::new(UnixStream::connect(address(home))?));
        conn.peer()?;
        Ok(conn)
    }

    /// The process at the other end. An error if it belongs to another person.
    pub fn peer(&self) -> io::Result<u32> {
        let (pid, uid) = peer(&self.0)?;
        // SAFETY: a plain system call that cannot fail.
        if uid != unsafe { libc::geteuid() } {
            return Err(io::Error::other("the other end belongs to someone else"));
        }
        Ok(pid)
    }

    /// Ends the connection, also for a thread that is waiting on it.
    pub fn hang_up(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
}

#[cfg(target_os = "linux")]
fn peer(s: &UnixStream) -> io::Result<(u32, u32)> {
    let mut who = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut size = std::mem::size_of_val(&who) as libc::socklen_t;
    // SAFETY: the pointers and size describe `who`, which outlives the call.
    let r = unsafe {
        libc::getsockopt(
            s.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            std::ptr::from_mut(&mut who).cast(),
            &mut size,
        )
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u32::try_from(who.pid).map_err(io::Error::other)?, who.uid))
}

#[cfg(not(target_os = "linux"))]
fn peer(s: &UnixStream) -> io::Result<(u32, u32)> {
    let _ = s.as_raw_fd();
    Err(io::Error::other("this system is not supported yet"))
}

/// The folder of the program that a process runs. An error if the process has ended.
pub fn program_folder(pid: u32) -> io::Result<PathBuf> {
    let program = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    program.parent().map(Path::to_path_buf).ok_or_else(|| io::Error::other("no folder"))
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for &Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Listener(UnixListener);

impl Listener {
    /// Only for the holder of the folder's lock: an address left by an earlier process is replaced.
    pub fn new(home: &Path) -> io::Result<Self> {
        let at = address(home);
        match std::fs::remove_file(&at) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(Self(UnixListener::bind(at)?))
    }

    pub fn accept(&mut self) -> io::Result<Conn> {
        Ok(Conn(Arc::new(self.0.accept()?.0)))
    }
}

pub fn spawn_apart(cmd: &mut Command) -> io::Result<Child> {
    // SAFETY: `setsid` is safe to call between fork and exec. It cuts the tie to the terminal, so
    // closing that does not end the new process.
    unsafe {
        cmd.pre_exec(|| if libc::setsid() < 0 { Err(io::Error::last_os_error()) } else { Ok(()) });
    }
    cmd.spawn()
}
