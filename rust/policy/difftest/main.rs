//! Differential driver: one JSON request per line on stdin, one answer per line.
//! A request that takes longer than `POLICY_LIMIT_MS` is answered
//! `{"timeout":true}` and left behind.

mod dispatch;

use std::io::{BufRead, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn worker() -> std::io::Result<(Sender<Value>, Receiver<Value>)> {
    let (requests, inbox) = channel::<Value>();
    let (outbox, answers) = channel();
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            for request in inbox {
                if outbox.send(dispatch::dispatch(&request)).is_err() {
                    return;
                }
            }
        })?;
    Ok((requests, answers))
}

fn main() -> std::io::Result<()> {
    let limit = std::env::var("POLICY_LIMIT_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_secs(10), Duration::from_millis);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let (mut requests, mut answers) = worker()?;
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?).unwrap_or_default();
        let timed = request["time"].as_bool() == Some(true);
        let started = Instant::now();
        let answered = requests
            .send(request)
            .map_err(|_| RecvTimeoutError::Disconnected)
            .and_then(|()| answers.recv_timeout(limit));
        let mut answer = match answered {
            Ok(answer) => answer,
            Err(why) => {
                (requests, answers) = worker()?;
                match why {
                    RecvTimeoutError::Timeout => json!({ "timeout": true }),
                    RecvTimeoutError::Disconnected => json!({ "panic": true }),
                }
            }
        };
        if timed {
            answer["ms"] = json!(started.elapsed().as_secs_f64() * 1000.0);
        }
        writeln!(out, "{answer}")?;
    }
    out.flush()
}
