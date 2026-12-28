//! Running a Windows tool with a time limit (05 §7.3).

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::measure::Cancel;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug)]
pub(crate) enum RunError {
    Start(std::io::Error),
    /// The tool did not finish in time and was stopped.
    Timeout,
    /// Cancelled and stopped.
    Cancelled,
}

/// Runs a program without a window and returns its exit code.
pub(crate) fn run(program: &Path, args: &[&str], limit: Duration) -> Result<i32, RunError> {
    run_until(program, args, limit, None)
}

/// As `run`, and stops the tool when `cancel` is cancelled.
pub(crate) fn run_until(
    program: &Path,
    args: &[&str],
    limit: Duration,
    cancel: Option<&Cancel>,
) -> Result<i32, RunError> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(RunError::Start)?;
    let started = Instant::now();
    loop {
        if cancel.is_some_and(Cancel::is_cancelled) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RunError::Cancelled);
        }
        match child.try_wait().map_err(RunError::Start)? {
            Some(status) => return Ok(status.code().unwrap_or(-1)),
            None if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Timeout);
            }
            None => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn a_cancelled_tool_is_stopped() {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let ping = Path::new(&root).join("System32").join("ping.exe");
        let cancel = Cancel::new();
        let stopper = cancel.clone();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(100));
            stopper.cancel();
        });
        let started = Instant::now();
        let result = run_until(
            &ping,
            &["-n", "30", "127.0.0.1"],
            Duration::from_secs(30),
            Some(&cancel),
        );
        let _ = handle.join();
        assert!(matches!(result, Err(RunError::Cancelled)), "{result:?}");
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
