use std::{
    io::Read,
    path::Path,
    process::{Command, Output, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

/// Output read so far from one pipe, and whether it reached end of file.
#[derive(Default)]
struct Captured {
    bytes: Vec<u8>,
    done: bool,
}

/// Run `cmd` with stdin closed, collecting its output; kill it and return `None` if it has
/// not exited within `timeout` (a CLI waiting on a prompt, a login shell stuck in an rc file).
/// Output is collected until `timeout` at most, even after the command exits: a process
/// spawned at the same moment elsewhere can inherit the pipes (macOS sets close-on-exec
/// after creating them) and hold them open long after this command is gone.
pub fn output_with_timeout(mut cmd: Command, timeout: Duration) -> Option<Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let captured = Arc::new(Mutex::new(Captured::default()));
        let sink = captured.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            if let Some(mut p) = pipe {
                while let Ok(n @ 1..) = p.read(&mut buf) {
                    let mut c = sink.lock().unwrap_or_else(|e| e.into_inner());
                    c.bytes.extend_from_slice(&buf[..n]);
                }
            }
            sink.lock().unwrap_or_else(|e| e.into_inner()).done = true;
        });
        captured
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let done = |c: &Arc<Mutex<Captured>>| c.lock().unwrap_or_else(|e| e.into_inner()).done;
    while !(done(&stdout) && done(&stderr)) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    let take = |c: &Arc<Mutex<Captured>>| {
        std::mem::take(&mut c.lock().unwrap_or_else(|e| e.into_inner()).bytes)
    };
    Some(Output {
        status,
        stdout: take(&stdout),
        stderr: take(&stderr),
    })
}

/// The version in a `--version` line: the first word that starts with a digit, trimmed of a
/// leading `v` and trailing punctuation ("2.1.285 (Claude Code)", "codex-cli 0.153.4").
pub fn parse_version(text: &str) -> Option<String> {
    text.lines()
        .flat_map(str::split_whitespace)
        .map(|w| w.trim_start_matches('v'))
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
        .map(|w| {
            w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                .to_string()
        })
}

/// `<binary> --version`, within `timeout`.
pub fn probe_version(binary: &Path, path_var: &str, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--version").env("PATH", path_var);
    let out = output_with_timeout(cmd, timeout)?;
    if !out.status.success() {
        return None;
    }
    parse_version(&String::from_utf8_lossy(&out.stdout))
        .or_else(|| parse_version(&String::from_utf8_lossy(&out.stderr)))
}
