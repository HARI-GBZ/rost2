//! `run`: rost2 replaces itself with the executable (exec), so nothing of rost2
//! stays in memory next to the node, and signals and the exit status are the
//! node's own.
//!
//! `ros2 run` (`ros2run/api/__init__.py: run_executable`) waits next to the node
//! instead and reports how it ended (`[ros2run]: Segmentation fault`,
//! `[ros2run]: Process exited with failure 3`). `ROST2_RUN_WAIT=1` does the same.

use std::path::Path;
use std::sync::atomic::{AtomicI32, Ordering};

const MSG_PREFIX: &str = "[ros2run]:";
pub const WAIT_ENV: &str = "ROST2_RUN_WAIT";

static CHILD: AtomicI32 = AtomicI32::new(0);

/// Report the signal and pass it on (run_executable's `signal_handler`). The
/// child gets a terminal's Ctrl-C twice, like with Python.
extern "C" fn report_and_forward(sig: libc::c_int) {
    let msg: &[u8] = if sig == libc::SIGINT { b"[ros2run]: Received signal:  Interrupt\n" } else { b"[ros2run]: Received signal:  Terminated\n" };
    unsafe { libc::write(libc::STDOUT_FILENO, msg.as_ptr().cast(), msg.len()) };
    forward(sig);
}

extern "C" fn forward(sig: libc::c_int) {
    let pid = CHILD.load(Ordering::SeqCst);
    if pid > 0 {
        unsafe { libc::kill(pid, sig) };
    }
}

fn install(sig: libc::c_int, handler: extern "C" fn(libc::c_int)) {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = handler as usize;
        sa.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(sig, &sa, std::ptr::null_mut());
    }
}

/// `shlex.split(s)` (POSIX mode, no comments).
pub fn shlex_split(s: &str) -> Result<Vec<String>, &'static str> {
    let mut out = Vec::new();
    let mut tok = String::new();
    let mut have = false;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            ' ' | '\t' | '\r' | '\n' => {
                if have {
                    out.push(std::mem::take(&mut tok));
                    have = false;
                }
            }
            '\\' => {
                have = true;
                match it.next() {
                    Some(n) => tok.push(n),
                    None => return Err("No escaped character"),
                }
            }
            '\'' => {
                have = true;
                loop {
                    match it.next() {
                        Some('\'') => break,
                        Some(n) => tok.push(n),
                        None => return Err("No closing quotation"),
                    }
                }
            }
            '"' => {
                have = true;
                loop {
                    match it.next() {
                        Some('"') => break,
                        Some('\\') => match it.next() {
                            Some(n @ ('"' | '\\')) => tok.push(n),
                            Some(n) => {
                                tok.push('\\');
                                tok.push(n);
                            }
                            None => return Err("No closing quotation"),
                        },
                        Some(n) => tok.push(n),
                        None => return Err("No closing quotation"),
                    }
                }
            }
            c => {
                have = true;
                tok.push(c);
            }
        }
    }
    if have {
        out.push(tok);
    }
    Ok(out)
}

fn strsignal(sig: i32) -> String {
    unsafe {
        let p = libc::strsignal(sig);
        if p.is_null() {
            return format!("Unknown signal {sig}");
        }
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

fn py_repr(s: &str) -> String {
    crate::argparse::parse::py_repr(s)
}

fn cannot_start(program: &str, e: &std::io::Error) -> i32 {
    let what = match e.raw_os_error().unwrap_or(0) {
        2 => "FileNotFoundError: [Errno 2] No such file or directory",
        13 => "PermissionError: [Errno 13] Permission denied",
        _ => "OSError",
    };
    eprintln!("Traceback (most recent call last):\n{what}: {}", py_repr(program));
    1
}

/// Become `prefix + [exe] + argv`. Returns only if that program cannot start, or
/// with its status when `ROST2_RUN_WAIT=1` asks to wait and report like ros2run.
pub fn run_executable(exe: &Path, argv: &[String], prefix: Option<&str>) -> i32 {
    let mut cmd: Vec<String> = Vec::new();
    if let Some(p) = prefix {
        match shlex_split(p) {
            Ok(v) => cmd.extend(v),
            Err(e) => {
                eprintln!("Traceback (most recent call last):\nValueError: {e}");
                return 1;
            }
        }
    }
    cmd.push(exe.to_string_lossy().into_owned());
    cmd.extend(argv.iter().cloned());
    let mut command = std::process::Command::new(&cmd[0]);
    command.args(&cmd[1..]);
    if std::env::var_os(WAIT_ENV).is_none_or(|v| v != "1") {
        use std::io::Write;
        use std::os::unix::process::CommandExt;
        let _ = std::io::stdout().flush();
        return cannot_start(&cmd[0], &command.exec());
    }
    for s in [libc::SIGINT, libc::SIGTERM] {
        install(s, report_and_forward);
    }
    for s in [libc::SIGHUP, libc::SIGQUIT] {
        install(s, forward);
    }
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return cannot_start(&cmd[0], &e),
    };
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    let status = loop {
        match child.wait() {
            Ok(s) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return 1,
        }
    };
    use std::os::unix::process::ExitStatusExt;
    if let Some(sig) = status.signal() {
        println!("{MSG_PREFIX} {}", strsignal(sig));
        return -sig;
    }
    let code = status.code().unwrap_or(0);
    if code != 0 {
        println!("{MSG_PREFIX} Process exited with failure {code}");
    }
    code
}

#[cfg(test)]
mod tests {
    use super::shlex_split;

    #[test]
    fn shlex_like_python() {
        assert_eq!(shlex_split("gdb -ex run --args").unwrap(), vec!["gdb", "-ex", "run", "--args"]);
        assert_eq!(shlex_split(r#"env 'A=a b' "x\"y" z\ w"#).unwrap(), vec!["env", "A=a b", "x\"y", "z w"]);
        assert_eq!(shlex_split(r#""a\b""#).unwrap(), vec!["a\\b"]);
        assert_eq!(shlex_split("a#b #c").unwrap(), vec!["a#b", "#c"]);
        assert_eq!(shlex_split("''").unwrap(), vec![""]);
        assert!(shlex_split("'x").is_err());
    }
}
