//! Starts `claude` so that everything it starts ends with it.
use std::io;
use std::process::{Child, Command};

pub struct Family {
    child: Child,
    done: bool,
    #[cfg(windows)]
    job: win::Job,
}

impl Family {
    pub fn spawn(cmd: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
            Ok(Self { child: cmd.spawn()?, done: false })
        }
        #[cfg(windows)]
        {
            let job = win::Job::new()?;
            let child = win::spawn_in(&job, cmd)?;
            Ok(Self { child, done: false, job })
        }
    }

    pub fn child(&mut self) -> &mut Child {
        &mut self.child
    }

    /// A wait that returns once the program itself has ended, even if something it started is still
    /// running and holding its output open. It uses no processor time.
    pub fn waiter(&self) -> io::Result<impl FnOnce() + Send + 'static> {
        #[cfg(unix)]
        {
            let pid = self.child.id();
            Ok(move || {
                // SAFETY: `info` is plain data that the call fills in. The exit is left uncollected
                // for `finish`. If it was already collected the call fails, which is also an answer.
                unsafe {
                    let mut info: libc::siginfo_t = std::mem::zeroed();
                    while libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOWAIT) != 0
                        && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
                    {
                    }
                }
            })
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::{AsHandle, AsRawHandle};
            use windows_sys::Win32::System::Threading::{WaitForSingleObject, INFINITE};
            let program = self.child.as_handle().try_clone_to_owned()?;
            Ok(move || {
                // SAFETY: `program` is our own copy of the handle and lives until this returns.
                unsafe { WaitForSingleObject(program.as_raw_handle(), INFINITE) };
            })
        }
    }

    /// Is this process the program, or something it started? "Yes" when that cannot be found out,
    /// because the answer is used to refuse things.
    pub fn owns(&self, pid: u32) -> bool {
        #[cfg(unix)]
        {
            // Something that left both the group and its parents behind is not recognised.
            let root = self.child.id();
            let mut at = pid;
            while at > 1 {
                let Some((parent, group)) = parent_and_group(at) else { return true };
                if at == root || group == root {
                    return true;
                }
                at = parent;
            }
            false
        }
        #[cfg(windows)]
        {
            // A program cannot leave its job, but it can ask a Windows service to start another
            // program for it, and that one was never in the job.
            self.job.holds(pid)
        }
    }

    /// End the program and everything it started.
    pub fn kill(&mut self) {
        if self.done {
            return;
        }
        #[cfg(unix)]
        if let Ok(id) = i32::try_from(self.child.id()) {
            // SAFETY: a plain system call. `done` is false, so the child has not been collected and
            // its group number still belongs to it.
            unsafe { libc::kill(-id, libc::SIGKILL) };
        }
        #[cfg(windows)]
        self.job.end();
    }

    /// Has the program itself ended? On Unix the exit is left uncollected, so its group number
    /// cannot be reused before `finish` has signalled the group.
    pub fn ended(&mut self) -> bool {
        #[cfg(unix)]
        {
            // SAFETY: `info` is plain data that the call fills in.
            unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let r = libc::waitid(
                    libc::P_PID,
                    self.child.id(),
                    &mut info,
                    libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
                );
                r != 0 || info.si_pid() != 0
            }
        }
        #[cfg(windows)]
        {
            !matches!(self.child.try_wait(), Ok(None))
        }
    }

    /// Has everything it started ended too? On Unix that cannot be told, so this says yes.
    pub fn empty(&self) -> bool {
        #[cfg(unix)]
        {
            true
        }
        #[cfg(windows)]
        {
            self.job.empty()
        }
    }

    /// End whatever is left and return the program's exit code.
    pub fn finish(&mut self) -> Option<i32> {
        if self.done {
            return None;
        }
        self.kill();
        self.done = true;
        self.child.wait().ok().and_then(|s| s.code())
    }
}

#[cfg(target_os = "macos")]
fn parent_and_group(pid: u32) -> Option<(u32, u32)> {
    /// `proc_bsdshortinfo` in <sys/proc_info.h>. The longer one is refused for programs of other people,
    /// and the one that starts a shell in a terminal window belongs to the system.
    #[repr(C)]
    #[derive(Default)]
    struct Short {
        pid: u32,
        parent: u32,
        group: u32,
        status: u32,
        name: [u8; 16],
        flags: u32,
        people: [u32; 6],
        unused: u32,
    }
    const PROC_PIDT_SHORTBSDINFO: i32 = 13;
    let mut info = Short::default();
    let size = i32::try_from(std::mem::size_of_val(&info)).ok()?;
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: the pointer and size describe `info`, which is plain data and outlives the call.
    let got = unsafe {
        libc::proc_pidinfo(pid, PROC_PIDT_SHORTBSDINFO, 0, std::ptr::from_mut(&mut info).cast(), size)
    };
    (got == size).then_some((info.parent, info.group))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn parent_and_group(pid: u32) -> Option<(u32, u32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name comes first, in brackets, and may itself contain brackets and spaces.
    let mut rest = stat.rsplit_once(')')?.1.split_whitespace().skip(1);
    Some((rest.next()?.parse().ok()?, rest.next()?.parse().ok()?))
}

impl Drop for Family {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(windows)]
mod win {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::{ChildExt, CommandExt};
    use std::process::{Child, Command};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// A Windows job. Windows ends every program in it when the job is closed, including when our
    /// own app crashes.
    pub struct Job(HANDLE);
    // SAFETY: a job handle can be used from any thread.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    impl Job {
        pub fn new() -> io::Result<Self> {
            // SAFETY: null arguments ask for an unnamed job with default security.
            let h = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = Self(h);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            // SAFETY: the pointer and size describe `info`, which outlives the call.
            let ok = unsafe {
                SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    std::ptr::from_ref(&info).cast(),
                    std::mem::size_of_val(&info) as u32,
                )
            };
            if ok == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(job)
            }
        }

        pub fn holds(&self, pid: u32) -> bool {
            // SAFETY: plain calls. The process handle is closed before returning.
            unsafe {
                let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                if process.is_null() {
                    return true;
                }
                let mut inside = 0;
                let ok = IsProcessInJob(process, self.0, &mut inside);
                CloseHandle(process);
                ok == 0 || inside != 0
            }
        }

        pub fn end(&self) {
            // SAFETY: the handle is valid until drop.
            unsafe { TerminateJobObject(self.0, 1) };
        }

        pub fn empty(&self) -> bool {
            let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
            // SAFETY: the pointer and size describe `info`, which outlives the call.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.0,
                    JobObjectBasicAccountingInformation,
                    std::ptr::from_mut(&mut info).cast(),
                    std::mem::size_of_val(&info) as u32,
                    std::ptr::null_mut(),
                )
            };
            ok == 0 || info.ActiveProcesses == 0
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            // SAFETY: closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub fn spawn_in(job: &Job, cmd: &mut Command) -> io::Result<Child> {
        // It starts paused, so it cannot start anything of its own before it is in the job.
        let mut child = cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED).spawn()?;
        // SAFETY: all handles are valid here.
        let running = unsafe {
            AssignProcessToJobObject(job.0, child.as_raw_handle()) != 0
                && ResumeThread(child.main_thread_handle().as_raw_handle()) != u32::MAX
        };
        if !running {
            let e = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }
}
