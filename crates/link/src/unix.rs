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

#[cfg(target_os = "macos")]
fn peer(s: &UnixStream) -> io::Result<(u32, u32)> {
    let (mut pid, mut uid, mut gid): (libc::pid_t, _, _) = (0, 0, 0);
    let mut size = std::mem::size_of_val(&pid) as libc::socklen_t;
    // SAFETY: the pointers and size describe locals, which outlive the calls.
    let r = unsafe {
        let to = std::ptr::from_mut(&mut pid).cast();
        match libc::getsockopt(s.as_raw_fd(), libc::SOL_LOCAL, libc::LOCAL_PEERPID, to, &mut size) {
            0 => libc::getpeereid(s.as_raw_fd(), &mut uid, &mut gid),
            r => r,
        }
    };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((u32::try_from(pid).map_err(io::Error::other)?, uid))
}

#[cfg(target_os = "linux")]
fn program(pid: u32) -> io::Result<PathBuf> {
    let path = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    // The system still names a deleted one, with a remark behind it. Macs do not.
    if path.try_exists()? {
        Ok(path)
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// Does this process run? One that has ended but is still listed does not.
#[cfg(target_os = "linux")]
pub fn runs(pid: u32) -> bool {
    std::fs::read_link(format!("/proc/{pid}/exe")).is_ok()
}

/// Does this process run? One that has ended but is still listed does not.
#[cfg(target_os = "macos")]
pub fn runs(pid: u32) -> bool {
    // SAFETY: all zeros are a valid value of this plain data.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&info) as i32;
    let to = std::ptr::from_mut(&mut info).cast();
    // SAFETY: the pointer and size describe `info`, which outlives the call.
    i32::try_from(pid)
        .is_ok_and(|pid| unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, to, size) } == size)
}

/// Does this process run a program that has been deleted or thrown away since, as when a newer copy of the
/// app was put in its place?
pub fn uninstalled(pid: u32) -> bool {
    match program(pid) {
        Ok(at) => at.iter().any(|part| part == ".Trash"),
        Err(_) => runs(pid),
    }
}

#[cfg(target_os = "macos")]
fn program(pid: u32) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut path = vec![0_u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let pid = i32::try_from(pid).map_err(io::Error::other)?;
    // SAFETY: the pointer and size describe `path`, which outlives the call.
    let n = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    match usize::try_from(n) {
        Ok(n) if n > 0 => path.truncate(n),
        _ => return Err(io::Error::last_os_error()),
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(path));
    // The system can still give the old name of one that was deleted, and another file may have it by now.
    if runs_file(pid, &std::fs::metadata(&path)?) {
        Ok(path)
    } else {
        Err(io::ErrorKind::NotFound.into())
    }
}

/// Does this process have this very file in its memory?
#[cfg(target_os = "macos")]
fn runs_file(pid: i32, file: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    let mut at = 0;
    loop {
        // SAFETY: all zeros are a valid value of this plain data.
        let mut part: libc::proc_regionwithpathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&part) as i32;
        let to = std::ptr::from_mut(&mut part).cast();
        // SAFETY: the pointer and size describe `part`, which outlives the call.
        let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDREGIONPATHINFO, at, to, size) };
        let next = part.prp_prinfo.pri_address.saturating_add(part.prp_prinfo.pri_size);
        if got != size || next <= at {
            return false;
        }
        let found = &part.prp_vip.vip_vi.vi_stat;
        if found.vst_ino == file.ino() && u64::from(found.vst_dev) == file.dev() {
            return true;
        }
        at = next;
    }
}

/// The folder of the program that a process runs. An error if the process has ended or the program was deleted.
pub fn program_folder(pid: u32) -> io::Result<PathBuf> {
    let program = program(pid)?;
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
