//! Starts a shell that has a terminal of its own.
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(unix)]
pub use unix::{open, Shell};
#[cfg(windows)]
pub use win::{open, Shell};

pub struct Pty {
    /// What programs write, and what the person types.
    pub output: File,
    pub input: File,
    pub shell: Shell,
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command};
    use std::sync::{Mutex, PoisonError};

    pub struct Shell {
        screen: OwnedFd,
        id: i32,
        /// Until its end has been collected, nothing else gets its number.
        child: Mutex<Option<Child>>,
    }

    fn check(r: i32) -> io::Result<()> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn open(folder: &Path, (rows, cols): (u16, u16)) -> io::Result<Pty> {
        let mut size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        let (mut ours, mut theirs) = (-1, -1);
        let (none, no) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: plain calls. All pointers are to locals or null, and both new files are owned from here on.
        let (ours, theirs) = unsafe {
            check(libc::openpty(&mut ours, &mut theirs, none, no, std::ptr::from_mut(&mut size)))?;
            (OwnedFd::from_raw_fd(ours), OwnedFd::from_raw_fd(theirs))
        };
        for f in [&ours, &theirs] {
            // SAFETY: a plain call. Other programs that this app starts do not get them.
            unsafe { check(libc::fcntl(f.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC))? };
        }
        let shell = std::env::var_os("SHELL").filter(|s| Path::new(s).is_absolute());
        let mut c = Command::new(shell.map_or_else(|| "/bin/sh".into(), PathBuf::from));
        #[cfg(target_os = "macos")]
        {
            // As every terminal on a Mac does: what sets up the search path is only read by a login shell.
            c.arg("-l");
            // Apps are not told what kind of text the person uses, and without it programs write only ASCII.
            if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|k| std::env::var_os(k).is_none()) {
                c.env("LC_CTYPE", "UTF-8");
            }
        }
        c.current_dir(folder).env("TERM", "xterm-256color").env("COLORTERM", "truecolor");
        c.stdin(theirs.try_clone()?).stdout(theirs.try_clone()?).stderr(theirs);
        // SAFETY: only calls that are allowed between fork and exec. The terminal is already its input.
        unsafe {
            c.pre_exec(|| {
                check(libc::setsid())?;
                check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))
            });
        }
        let child = c.spawn()?;
        // Our own copies of their side go away with it, so that the end of the last program is noticed.
        drop(c);
        let id = i32::try_from(child.id()).map_err(io::Error::other)?;
        Ok(Pty {
            output: ours.try_clone()?.into(),
            input: ours.try_clone()?.into(),
            shell: Shell { screen: ours, id, child: Mutex::new(Some(child)) },
        })
    }

    impl Shell {
        pub fn resize(&self, (rows, cols): (u16, u16)) {
            let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
            // SAFETY: `size` outlives the call.
            unsafe { libc::ioctl(self.screen.as_raw_fd(), libc::TIOCSWINSZ as _, &size) };
        }

        /// Returns once the shell has ended.
        pub fn wait(&self) {
            // SAFETY: `info` is plain data that the call fills in. The exit is left uncollected.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let id = self.id.unsigned_abs();
                while libc::waitid(libc::P_PID, id, &mut info, libc::WEXITED | libc::WNOWAIT) != 0
                    && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
                {}
            }
            if let Some(mut c) = self.child.lock().unwrap_or_else(PoisonError::into_inner).take() {
                let _ = c.wait();
            }
        }

        /// Tells the shell and what runs in front that their terminal is gone, as closing any terminal does.
        pub fn end(&self) {
            let child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            if child.is_some() {
                // SAFETY: plain calls. The shell has not been collected, so its number is still its own.
                unsafe {
                    let front = libc::tcgetpgrp(self.screen.as_raw_fd());
                    if front > 1 {
                        libc::kill(-front, libc::SIGHUP);
                    }
                    libc::kill(-self.id, libc::SIGHUP);
                }
            }
        }
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::{null, null_mut};
    use std::sync::{Mutex, PoisonError};
    use windows_sys::Win32::Foundation::{HANDLE, S_OK};
    use windows_sys::Win32::System::Console::*;
    use windows_sys::Win32::System::Pipes::CreatePipe;
    use windows_sys::Win32::System::Threading::*;

    pub struct Shell {
        process: OwnedHandle,
        console: Mutex<Option<HPCON>>,
    }

    fn check(ok: i32) -> io::Result<()> {
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// The end to read from, and the end to write to.
    fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
        let (mut read, mut write): (HANDLE, HANDLE) = (null_mut(), null_mut());
        // SAFETY: both are filled in by the call, and owned from here on.
        unsafe {
            check(CreatePipe(&mut read, &mut write, null(), 0))?;
            Ok((OwnedHandle::from_raw_handle(read), OwnedHandle::from_raw_handle(write)))
        }
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain([0]).collect()
    }

    fn coord((rows, cols): (u16, u16)) -> COORD {
        COORD { X: cols as i16, Y: rows as i16 }
    }

    /// The newer PowerShell if it is installed where it usually is, or else the one that Windows has.
    fn program() -> PathBuf {
        let of = |name, usual: &str| std::env::var_os(name).map_or_else(|| usual.into(), PathBuf::from);
        let new = of("ProgramFiles", r"C:\Program Files").join(r"PowerShell\7\pwsh.exe");
        if new.is_file() {
            return new;
        }
        of("SystemRoot", r"C:\Windows").join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
    }

    pub fn open(folder: &Path, size: (u16, u16)) -> io::Result<Pty> {
        let (their_input, input) = pipe()?;
        let (output, their_output) = pipe()?;
        let mut console: HPCON = 0;
        // SAFETY: the pipes are open, and `console` is filled in by the call.
        let made = unsafe {
            let (i, o) = (their_input.as_raw_handle(), their_output.as_raw_handle());
            CreatePseudoConsole(coord(size), i, o, 0, &mut console)
        };
        if made != S_OK {
            return Err(io::Error::from_raw_os_error(made));
        }
        // It has its own copies. Without ours, the end of the console is noticed.
        drop((their_input, their_output));
        match start(folder, console) {
            Ok(process) => {
                let shell = Shell { process, console: Mutex::new(Some(console)) };
                Ok(Pty { output: output.into(), input: input.into(), shell })
            }
            Err(e) => {
                drop((output, input));
                // SAFETY: closed exactly once.
                unsafe { ClosePseudoConsole(console) };
                Err(e)
            }
        }
    }

    fn start(folder: &Path, console: HPCON) -> io::Result<OwnedHandle> {
        let program = program();
        let app = wide(program.as_os_str());
        let mut line = wide(std::ffi::OsStr::new(&format!("\"{}\" -NoLogo", program.display())));
        let folder = wide(folder.as_os_str());
        let mut size = 0;
        // SAFETY: the first call only says how much room the list needs. `room` is made of usize, so it is
        // aligned, and it outlives the list. Every other pointer is to a local that outlives its call, and
        // `line` may be changed by it.
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            let mut room = vec![0_usize; size.div_ceil(size_of::<usize>())];
            let list: LPPROC_THREAD_ATTRIBUTE_LIST = room.as_mut_ptr().cast();
            check(InitializeProcThreadAttributeList(list, 1, 0, &mut size))?;
            let set = check(UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                console as *const _,
                size_of::<HPCON>(),
                null_mut(),
                null(),
            ));
            let mut about: STARTUPINFOEXW = std::mem::zeroed();
            about.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            // It uses the console, and not whatever this app itself was started with.
            about.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            about.lpAttributeList = list;
            let mut made: PROCESS_INFORMATION = std::mem::zeroed();
            let started = set.and_then(|()| {
                check(CreateProcessW(
                    app.as_ptr(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    EXTENDED_STARTUPINFO_PRESENT,
                    null(),
                    folder.as_ptr(),
                    &about.StartupInfo,
                    &mut made,
                ))
            });
            DeleteProcThreadAttributeList(list);
            started?;
            drop(OwnedHandle::from_raw_handle(made.hThread));
            Ok(OwnedHandle::from_raw_handle(made.hProcess))
        }
    }

    impl Shell {
        pub fn resize(&self, size: (u16, u16)) {
            if let Some(c) = *self.console.lock().unwrap_or_else(PoisonError::into_inner) {
                // SAFETY: it is closed only after it was taken out of here.
                unsafe { ResizePseudoConsole(c, coord(size)) };
            }
        }

        /// Returns once the shell has ended.
        pub fn wait(&self) {
            // SAFETY: the handle is ours for as long as `self` is there.
            unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
            self.end();
        }

        /// Ends the programs that use this console, as closing any terminal does. Programs with a window of
        /// their own go on.
        pub fn end(&self) {
            let console = self.console.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(c) = console {
                // Older versions of Windows wait here until everything that was written has been read.
                // SAFETY: closed exactly once, because it was taken out.
                std::thread::spawn(move || unsafe { ClosePseudoConsole(c) });
            }
        }
    }
}
