//! A named pipe that only this person's programs can open.
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::core::{BOOL, PWSTR};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::Pipes::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::IO::*;

fn check(ok: BOOL) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Takes over a handle that a call returned, or reports why there is none.
fn own(h: HANDLE) -> io::Result<OwnedHandle> {
    if h.is_null() || h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid new handle that nothing else closes.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

/// The pipe's name comes from the folder, so separate folders have separate background processes.
fn name(home: &Path) -> Vec<u16> {
    let folder = home.to_string_lossy().to_lowercase();
    let hash = folder
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    wide(&format!(r"\\.\pipe\proven-{hash:016x}"))
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain([0]).collect()
}

/// The account a process runs as, in text form such as `S-1-5-21-…`.
fn account(process: HANDLE) -> io::Result<String> {
    // SAFETY: every pointer describes a local that outlives its call. `room` is made of u64, which is
    // aligned well enough for TOKEN_USER. The text is copied before it is freed.
    unsafe {
        let mut token = null_mut();
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        let token = own(token)?;
        let mut room = [0_u64; 32];
        let mut size = std::mem::size_of_val(&room) as u32;
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            room.as_mut_ptr().cast(),
            size,
            &mut size,
        ))?;
        let user = &*room.as_ptr().cast::<TOKEN_USER>();
        let mut text: PWSTR = null_mut();
        check(ConvertSidToStringSidW(user.User.Sid, &mut text))?;
        let long = (0..).take_while(|i| *text.add(*i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, long));
        LocalFree(text.cast());
        Ok(s)
    }
}

/// The folder of the program that a process runs. An error if the process has ended.
pub fn program_folder(pid: u32) -> io::Result<PathBuf> {
    let mut name = vec![0_u16; 32 * 1024];
    let mut size = name.len() as u32;
    // SAFETY: plain calls. `name` and `size` describe each other and outlive the call.
    unsafe {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        let process = own(OpenProcess(rights, 0, pid))?;
        // An ended process can still be opened while someone holds on to it.
        if WaitForSingleObject(process.as_raw_handle(), 0) != WAIT_TIMEOUT {
            return Err(io::Error::other("this process has ended"));
        }
        check(QueryFullProcessImageNameW(process.as_raw_handle(), 0, name.as_mut_ptr(), &mut size))?;
    }
    let program = PathBuf::from(std::ffi::OsString::from_wide(&name[..size as usize]));
    // In the same form whichever way it was started.
    let folder = program.parent().ok_or_else(|| io::Error::other("no folder"))?;
    folder.canonicalize()
}

/// Does this process run?
pub fn runs(pid: u32) -> bool {
    program_folder(pid).is_ok()
}

/// Has the program that this process runs been deleted since? Windows does not let anyone do that.
pub fn uninstalled(_: u32) -> bool {
    false
}

/// Does this process belong to the person running this program?
fn same_person(pid: u32) -> bool {
    // SAFETY: plain calls. GetCurrentProcess returns a constant that needs no closing.
    let (other, me) =
        unsafe { (OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid), GetCurrentProcess()) };
    let Ok(other) = own(other) else { return false };
    matches!((account(other.as_raw_handle()), account(me)), (Ok(a), Ok(b)) if a == b)
}

struct Pipe {
    handle: OwnedHandle,
    server: bool,
}

#[derive(Clone)]
pub struct Conn(Arc<Pipe>);

/// Runs one read, write or connect to its end. The pipe is opened for overlapped use, because on an
/// ordinary handle a waiting read would hold up every write.
fn run(h: &OwnedHandle, start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> BOOL) -> io::Result<usize> {
    // SAFETY: `o` and the caller's buffer stay in place until GetOverlappedResult has waited for the
    // operation to end.
    unsafe {
        let done = own(CreateEventW(null(), 1, 0, null()))?;
        let mut o = OVERLAPPED { hEvent: done.as_raw_handle(), ..Default::default() };
        if start(h.as_raw_handle(), &mut o) == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        let mut n = 0;
        check(GetOverlappedResult(h.as_raw_handle(), &o, &mut n, 1))?;
        Ok(n as usize)
    }
}

fn is(e: &io::Error, code: WIN32_ERROR) -> bool {
    e.raw_os_error() == Some(code as i32)
}

impl Conn {
    pub fn connect(home: &Path) -> io::Result<Self> {
        let name = name(home);
        let until = Instant::now() + Duration::from_secs(2);
        let handle = loop {
            // SAFETY: `name` ends with a zero and outlives the call. The last flags keep whoever
            // answers from acting as this person.
            let h = own(unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    null_mut(),
                )
            });
            match h {
                // Another window took the free place. A new one appears at once.
                Err(e) if is(&e, ERROR_PIPE_BUSY) && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                h => break h?,
            }
        };
        let conn = Self(Arc::new(Pipe { handle, server: false }));
        // Someone else could have taken the name first.
        conn.peer()?;
        Ok(conn)
    }

    /// The process at the other end. An error if it belongs to another person.
    pub fn peer(&self) -> io::Result<u32> {
        let mut pid = 0;
        let h = self.0.handle.as_raw_handle();
        // SAFETY: the handle is a pipe and `pid` outlives the call.
        check(unsafe {
            if self.0.server {
                GetNamedPipeClientProcessId(h, &mut pid)
            } else {
                GetNamedPipeServerProcessId(h, &mut pid)
            }
        })?;
        if same_person(pid) {
            Ok(pid)
        } else {
            Err(io::Error::other("the other end belongs to someone else"))
        }
    }

    /// Ends the connection, also for a thread that is waiting on it. Only for the background process.
    pub fn hang_up(&self) {
        // SAFETY: the handle is valid.
        unsafe { DisconnectNamedPipe(self.0.handle.as_raw_handle()) };
    }
}

impl Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let size = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `run` waits for the read to end, so `buf` outlives it.
        match run(&self.0.handle, |h, o| unsafe { ReadFile(h, buf.as_mut_ptr(), size, null_mut(), o) }) {
            Err(e) if is(&e, ERROR_BROKEN_PIPE) || is(&e, ERROR_PIPE_NOT_CONNECTED) => Ok(0),
            r => r,
        }
    }
}

impl Write for &Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let size = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        // SAFETY: `run` waits for the write to end, so `buf` outlives it.
        run(&self.0.handle, |h, o| unsafe { WriteFile(h, buf.as_ptr(), size, null_mut(), o) })
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct Listener {
    name: Vec<u16>,
    /// Full access for this person and nobody else.
    rights: Vec<u16>,
    /// The free place that the next window will take.
    free: OwnedHandle,
}

impl Listener {
    pub fn new(home: &Path) -> io::Result<Self> {
        // SAFETY: returns a constant that needs no closing.
        let me = account(unsafe { GetCurrentProcess() })?;
        let (name, rights) = (name(home), wide(&format!("D:P(A;;GA;;;{me})")));
        // Fails if anyone already has a pipe of this name.
        let free = place(&name, &rights, FILE_FLAG_FIRST_PIPE_INSTANCE)?;
        Ok(Self { name, rights, free })
    }

    pub fn accept(&mut self) -> io::Result<Conn> {
        // SAFETY: a plain call on a valid pipe. `run` keeps `o` in place.
        let joined = run(&self.free, |h, o| unsafe { ConnectNamedPipe(h, o) });
        // The next place must exist before this one is used, so that a window never finds nothing.
        let taken = std::mem::replace(&mut self.free, place(&self.name, &self.rights, 0)?);
        match joined {
            // It connected before we started waiting.
            Err(e) if !is(&e, ERROR_PIPE_CONNECTED) => Err(e),
            _ => Ok(Conn(Arc::new(Pipe { handle: taken, server: true }))),
        }
    }
}

fn place(name: &[u16], rights: &[u16], first: FILE_FLAGS_AND_ATTRIBUTES) -> io::Result<OwnedHandle> {
    // SAFETY: both texts end with a zero. `descriptor` is freed after its last use.
    unsafe {
        let mut descriptor = null_mut();
        check(ConvertStringSecurityDescriptorToSecurityDescriptorW(
            rights.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ))?;
        let security = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let pipe = own(CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | first,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            1 << 16,
            1 << 16,
            0,
            &security,
        ));
        LocalFree(descriptor);
        pipe
    }
}

pub fn spawn_apart(cmd: &mut Command) -> io::Result<Child> {
    // A new process receives every handle marked as inheritable. Ours to the console or to a log
    // would stay open for as long as the background process runs.
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: plain calls. A missing handle makes the second one fail, which is fine.
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
    // If whatever started this window ends its programs together, leave that group. Where that is
    // not permitted, start inside it: the sessions then end with it, but everything else works.
    match cmd.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB).spawn() {
        Err(e) if is(&e, ERROR_ACCESS_DENIED) => cmd.creation_flags(flags).spawn(),
        r => r,
    }
}
