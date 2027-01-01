//! Where the time of one tool call goes. A step is a program that was started,
//! a wait or a piece of work; its name is one of this source, so that a line in
//! the log names no path, no symbol and no project.

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_base::tz;
use tokio::task::JoinError;

use crate::lock;

/// A call that takes longer than this leaves a line in the log.
pub const SLOW: Duration = Duration::from_secs(10);

/// A line of the engine's log with the time on the wall.
pub(crate) fn stamped(tag: &str, line: &str) -> String {
    format!("[{tag}] {} {line}", tz::now_iso_local())
}

tokio::task_local! {
    static CALL: Arc<Steps>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Held {
    /// Name, milliseconds together, how often.
    times: Vec<(&'static str, u128, usize)>,
    counts: Vec<(&'static str, usize)>,
}

#[derive(Debug, Default)]
pub struct Steps(Mutex<Held>);

impl Steps {
    /// `total=812ms git-grep=640ms/2 read=90ms files=2`: the longest first.
    /// Steps run beside each other, so they add up to more than the total.
    pub fn line(&self, total: Duration) -> String {
        let mut held = lock(&self.0).clone();
        held.times.sort_by_key(|(_, ms, _)| std::cmp::Reverse(*ms));
        let mut out = format!("total={}ms", total.as_millis());
        for (name, ms, times) in &held.times {
            out.push_str(&format!(" {name}={ms}ms"));
            if *times > 1 {
                out.push_str(&format!("/{times}"));
            }
        }
        for (name, n) in &held.counts {
            out.push_str(&format!(" {name}={n}"));
        }
        out
    }
}

/// Runs one call and keeps its steps.
pub async fn of<T>(call: impl Future<Output = T>) -> (T, Arc<Steps>) {
    let steps = Arc::new(Steps::default());
    (CALL.scope(steps.clone(), call).await, steps)
}

/// `spawn_blocking` that still belongs to the call.
pub async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, JoinError> {
    let call = CALL.try_with(Arc::clone).ok();
    tokio::task::spawn_blocking(move || match call {
        Some(steps) => CALL.sync_scope(steps, work),
        None => work(),
    })
    .await
}

/// Runs until it is dropped.
pub struct Timer(Option<(Arc<Steps>, &'static str, Instant)>);

pub fn time(name: &'static str) -> Timer {
    let call = CALL.try_with(Arc::clone).ok();
    Timer(call.map(|steps| (steps, name, Instant::now())))
}

impl Drop for Timer {
    fn drop(&mut self) {
        let Some((steps, name, from)) = self.0.take() else {
            return;
        };
        let ms = from.elapsed().as_millis();
        let mut held = lock(&steps.0);
        match held.times.iter_mut().find(|(n, ..)| *n == name) {
            Some(step) => (step.1, step.2) = (step.1 + ms, step.2 + 1),
            None => held.times.push((name, ms, 1)),
        }
    }
}

/// How much a step had to do; the last number given for a name counts.
pub fn count(name: &'static str, n: usize) {
    let _ = CALL.try_with(|steps| {
        let mut held = lock(&steps.0);
        held.counts.retain(|(of, _)| *of != name);
        held.counts.push((name, n));
    });
}

/// The name of a program that is started, by its subcommand when it is one of
/// those known here.
pub(crate) fn program(program: &str, args: &[String]) -> &'static str {
    const GIT: &[(&str, &str)] = &[
        ("grep", "git-grep"),
        ("diff", "git-diff"),
        ("ls-files", "git-ls-files"),
        ("merge-base", "git-merge-base"),
        ("rev-list", "git-rev-list"),
        ("rev-parse", "git-rev-parse"),
        ("worktree", "git-worktree"),
        ("cat-file", "git-cat-file"),
    ];
    match program.rsplit('/').next().unwrap_or(program) {
        "git" => {
            let mut words = args.iter();
            while let Some(word) = words.next() {
                if word == "-c" || word == "-C" {
                    words.next();
                } else if !word.starts_with('-') {
                    let known = GIT.iter().find(|(name, _)| name == word);
                    return known.map_or("git", |(_, step)| step);
                }
            }
            "git"
        }
        "graphify" => "graphify",
        name if name.starts_with("python") => "python",
        _ => "program",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_call_knows_its_steps_also_those_on_another_thread() {
        let (n, steps) = of(async {
            count("files", 2);
            drop(time("read"));
            let done = aside(|| {
                drop(time("read"));
                std::thread::sleep(Duration::from_millis(5));
                count("files", 3);
                1
            });
            done.await.expect("ended")
        })
        .await;
        assert_eq!(n, 1);
        let line = steps.line(Duration::from_millis(12));
        assert_eq!(line, "total=12ms read=0ms/2 files=3");
        // Outside a call nothing is kept and nothing fails.
        drop(time("read"));
        count("files", 1);
        assert_eq!(aside(|| 4).await.expect("ended"), 4);
    }

    #[test]
    fn a_line_of_the_log_has_a_time_with_its_offset() {
        let line = stamped("graph-refresh", "started");
        let time = line
            .strip_prefix("[graph-refresh] ")
            .and_then(|l| l.strip_suffix(" started"))
            .expect("both ends");
        assert_eq!(time.len(), "2027-01-05T09:30:00.120+02:00".len(), "{time}");
        assert!(time.starts_with("20") && time.as_bytes()[10] == b'T');
        assert!(matches!(time.as_bytes()[23], b'+' | b'-'), "{time}");
    }

    #[test]
    fn a_program_is_named_without_its_arguments() {
        let named = |program_: &str, args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            program(program_, &args)
        };
        assert_eq!(named("git", &["-c", "a=b", "grep", "secret"]), "git-grep");
        assert_eq!(named("git", &["-C", "/x/y", "secret"]), "git");
        assert_eq!(named("/a/b/graphify", &["query", "secret"]), "graphify");
        assert_eq!(named("/a/secret", &[]), "program");
    }
}
