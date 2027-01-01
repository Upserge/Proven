//! Downloads through Windows itself, so that the proxy and the certificates of the computer count.
use crate::System;
use std::ffi::c_void;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::*;
use windows_sys::Win32::System::Threading::CreateMutexW;

/// This computer.
pub struct This;

impl System for This {
    fn get(&self, url: &str, most: u64, to: &mut dyn Write) -> Result<(), String> {
        let host = url.split('/').nth(2).unwrap_or(url);
        get(url, most, to).map_err(|e| format!("{host}: {e}"))
    }

    fn run(&self, setup: &Path, programs: &Path) -> Result<(), String> {
        let with = |name: &str, path: &Path| {
            let mut s = std::ffi::OsString::from(name);
            s.push(path);
            s
        };
        let done = Command::new(setup)
            .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .arg(with("/DIR=", programs))
            .arg(with("/LOG=", &setup.with_file_name("setup.log")))
            .status()
            .map_err(|e| format!("The installer could not be started: {e}"))?;
        if done.success() {
            Ok(())
        } else {
            Err(format!("The installer stopped with code {}.", done.code().unwrap_or(-1)))
        }
    }
}

/// While this process runs, the uninstaller asks the person to close the window first.
pub fn mark_open() {
    let name = wide("ProvenWindow");
    // SAFETY: `name` ends with a zero and outlives the call. The handle stays open until the process ends.
    unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
}

struct Handle(*mut c_void);

impl Handle {
    fn new(h: *mut c_void) -> io::Result<Self> {
        if h.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a valid handle that nothing else closes.
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Windows follows a forwarding address, but never from https to http.
fn get(url: &str, most: u64, to: &mut dyn Write) -> io::Result<()> {
    let wrong = || io::Error::other("not a web address");
    let (scheme, rest) = url.split_once("://").ok_or_else(wrong)?;
    let (host, path) = rest.split_once('/').ok_or_else(wrong)?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => return Err(wrong()),
    };
    let (host, port) = match host.split_once(':') {
        Some((host, port)) => (host, port.parse().map_err(|_| wrong())?),
        None => (host, if secure { 443 } else { 80 }),
    };
    let (agent, host, path, verb) = (wide("Proven"), wide(host), wide(&format!("/{path}")), wide("GET"));
    // SAFETY: every text ends with a zero, and every pointer describes a local that outlives its call. The
    // handles close in the opposite order. `n` is never more than the size of `room`.
    unsafe {
        let session =
            Handle::new(WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        check(WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000))?;
        let server = Handle::new(WinHttpConnect(session.0, host.as_ptr(), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            verb.as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            null(),
            if secure { WINHTTP_FLAG_SECURE } else { 0 },
        ))?;
        check(WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0))?;
        check(WinHttpReceiveResponse(request.0, null_mut()))?;
        let (mut status, mut size) = (0_u32, 4_u32);
        check(WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&raw mut status).cast(),
            &mut size,
            null_mut(),
        ))?;
        if status != 200 {
            return Err(io::Error::other(format!("the server answered with code {status}")));
        }
        let (mut room, mut total) = (vec![0_u8; 1 << 16], 0_u64);
        loop {
            let mut n = 0;
            check(WinHttpReadData(request.0, room.as_mut_ptr().cast(), room.len() as u32, &mut n))?;
            if n == 0 {
                return Ok(());
            }
            total += u64::from(n);
            if total > most {
                return Err(io::Error::other("the answer is too long"));
            }
            to.write_all(&room[..n as usize])?;
        }
    }
}
