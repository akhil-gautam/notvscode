//! What runs in a terminal, from the PTY: the foreground process group's name (VS Code's
//! `${process}` tab title) and its working directory (a split's inherited cwd).
use std::{fs::File, os::fd::AsRawFd, path::PathBuf};

/// The foreground process group leader of the terminal whose PTY master is `master`.
fn foreground_pid(master: &File) -> Option<libc::pid_t> {
    // SAFETY: `tcgetpgrp` only reads the descriptor, which `master` keeps open.
    let pid = unsafe { libc::tcgetpgrp(master.as_raw_fd()) };
    (pid > 0).then_some(pid)
}

/// The short name of the foreground process (`zsh`, `vim`).
pub(crate) fn foreground_name(master: &File) -> Option<String> {
    let pid = foreground_pid(master)?;
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for `buf.len()` bytes; `proc_name` writes at most that.
    let n = unsafe { libc::proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if n <= 0 {
        return None;
    }
    let name = String::from_utf8_lossy(&buf[..n as usize]).into_owned();
    (!name.is_empty()).then_some(name)
}

/// The working directory of the foreground process.
pub(crate) fn foreground_cwd(master: &File) -> Option<PathBuf> {
    let pid = foreground_pid(master)?;
    // SAFETY: `proc_vnodepathinfo` is plain old data; zeroed is a valid value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    // SAFETY: `info` is valid for `size` bytes, which is what `proc_pidinfo` may write.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&mut info as *mut libc::proc_vnodepathinfo).cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    let raw = &info.pvi_cdir.vip_path;
    // SAFETY: `vip_path` is a fixed array of `c_char`, viewed as the same number of bytes.
    let bytes: &[u8] =
        unsafe { std::slice::from_raw_parts(raw.as_ptr().cast(), raw.len() * raw[0].len()) };
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let path = std::str::from_utf8(&bytes[..end]).ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The user's login shell from the password database.
pub(crate) fn login_shell() -> Option<String> {
    // SAFETY: `passwd` is plain old data; zeroed is a valid value.
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: every pointer is valid for the sizes given; `getpwuid_r` fills `pwd` from `buf`.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pwd,
            buf.as_mut_ptr(),
            buf.len(),
            &mut result,
        )
    };
    if rc != 0 || result.is_null() || pwd.pw_shell.is_null() {
        return None;
    }
    // SAFETY: on success `pw_shell` points at a NUL-terminated string inside `buf`.
    let shell = unsafe { std::ffi::CStr::from_ptr(pwd.pw_shell) };
    let shell = shell.to_str().ok()?.to_string();
    (!shell.is_empty()).then_some(shell)
}
