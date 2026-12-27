//! A short program run to its end, with Node's `timeout` and `maxBuffer`.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::spawn::Start as _;

/// Its standard output when it ends well within `timeout` and `max_bytes`;
/// otherwise one line saying why not.
pub fn output(mut command: Command, timeout: Duration, max_bytes: u64) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let args: Vec<String> = command
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let failed = format!("Command failed: {program} {}", args.join(" "));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .start()
        .map_err(|e| format!("spawn {program}: {e}"))?;
    let Some(stdout) = child.stdout.take() else {
        return Err(failed);
    };
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.take(max_bytes + 1).read_to_end(&mut out);
        let _ = send.send(out);
    });
    let out = receive.recv_timeout(timeout);
    let out = match out {
        Ok(out) if out.len() as u64 <= max_bytes => out,
        // Our own child, not yet reaped, so the id is still its.
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed);
        }
    };
    match child.wait() {
        Ok(status) if status.success() => Ok(String::from_utf8_lossy(&out).into_owned()),
        _ => Err(failed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_failure_and_timeout() {
        let second = Duration::from_secs(1);
        let mut echo = Command::new("/bin/sh");
        echo.args(["-c", "echo hi"]);
        assert_eq!(output(echo, second, 100), Ok("hi\n".into()));
        let mut bad = Command::new("/bin/sh");
        bad.args(["-c", "exit 3"]);
        assert_eq!(
            output(bad, second, 100),
            Err("Command failed: /bin/sh -c exit 3".into())
        );
        let mut slow = Command::new("/bin/sleep");
        slow.arg("5");
        assert!(output(slow, Duration::from_millis(100), 100).is_err());
    }
}
