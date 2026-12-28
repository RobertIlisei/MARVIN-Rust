//! Programs left running and what they started (`orphan-cli.ts`, plan 2.3).
//!
//! A process is signalled only if it was remembered as a descendant of a
//! program and still has that start time, or carries this data folder's
//! marker. macOS does not show the environment of its own binaries (`/bin/zsh`,
//! `/bin/sleep`), so the marker finds the program but not every command it
//! ran: those are remembered while their parent lives.

use marvin_base::spawn::Start as _;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::BufRead;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getuid};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::telemetry;

pub const ENGINE_CHILD_ENV: &str = "MARVIN_ENGINE_CHILD";
pub const TERM_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(250);

/// The programs this process started and still runs. Their path says nothing:
/// `claude` can be a script, and runs as its interpreter.
static RUNNING: Mutex<BTreeSet<i32>> = Mutex::new(BTreeSet::new());

pub struct Own(i32);

pub fn own(pid: u32) -> Own {
    let pid = i32::try_from(pid).unwrap_or(0);
    running().insert(pid);
    Own(pid)
}

impl Drop for Own {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

fn running() -> MutexGuard<'static, BTreeSet<i32>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This process's own programs among `rows`: those it noted as it started
/// them, and its children at one of these paths.
pub fn own_programs(rows: &[Row], paths: &[&Path]) -> HashSet<i32> {
    let me = i32::try_from(std::process::id()).unwrap_or(0);
    let noted = running();
    rows.iter()
        .filter(|r| r.ppid == me)
        .filter(|r| noted.contains(&r.pid) || paths.contains(&Path::new(&r.path)))
        .map(|r| r.pid)
        .collect()
}

pub fn marker(data: &DataDir) -> String {
    let digest = Sha256::digest(data.0.to_string_lossy().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub uid: u32,
    pub pid: i32,
    pub ppid: i32,
    pub started: String,
    pub path: String,
}

fn word(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim_start();
    let end = rest.find(char::is_whitespace)?;
    Some((&rest[..end], rest[end..].trim_start()))
}

/// One line of `ps -o uid=,pid=,ppid=,lstart=,comm=`.
fn parse_row(line: &str) -> Option<Row> {
    let (uid, rest) = word(line)?;
    let (pid, rest) = word(rest)?;
    let (ppid, rest) = word(rest)?;
    let mut path = rest;
    for _ in 0..5 {
        path = word(path)?.1;
    }
    // Kept as `ps` prints it, with its two spaces before a one-digit day.
    let started = rest[..rest.len() - path.len()].trim_end().to_string();
    let path = path.trim_end().to_string();
    (!path.is_empty()).then_some(Row {
        uid: uid.parse().ok()?,
        pid: pid.parse().ok()?,
        ppid: ppid.parse().ok()?,
        started,
        path,
    })
}

pub fn parse_rows(out: &str) -> Vec<Row> {
    out.lines().filter_map(parse_row).collect()
}

/// The environment words of a process: what `ps -E` adds after its command.
/// An argument that looks like a variable is never one.
pub fn environment_words<'a>(command: &str, with_env: &'a str) -> Option<Vec<&'a str>> {
    let arguments = command.strip_suffix('\n').unwrap_or(command);
    if arguments.is_empty() {
        return None;
    }
    let added = with_env.strip_prefix(arguments)?;
    Some(added.split_whitespace().collect())
}

fn ps(args: &[&str]) -> String {
    let out = marvin_base::spawn::command("/bin/ps", None)
        .args(args)
        .env("LC_ALL", "C")
        .start_output();
    match out {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        _ => String::new(),
    }
}

pub fn list() -> Vec<Row> {
    parse_rows(&ps(&["-axww", "-o", "uid=,pid=,ppid=,lstart=,comm="]))
}

fn by_pid(out: &str) -> impl Iterator<Item = (i32, &str)> {
    out.lines().filter_map(|line| {
        let (pid, command) = line.trim_start().split_once(' ')?;
        Some((pid.parse().ok()?, command))
    })
}

/// Which of `pids` carry this marker, with the tab each one says it is.
fn marked(pids: &HashSet<i32>, marker: &str) -> HashMap<i32, Option<String>> {
    if pids.is_empty() {
        return HashMap::new();
    }
    let wanted = pids.iter().map(i32::to_string).collect::<Vec<_>>();
    let wanted = wanted.join(",");
    // Side by side and for these processes only: a `ps` of everything costs
    // tens of milliseconds, and the start waits for it.
    let (plain, full) = std::thread::scope(|scope| {
        let plain = scope.spawn(|| ps(&["-ww", "-o", "pid=,command=", "-p", &wanted]));
        let full = ps(&["-Eww", "-o", "pid=,command=", "-p", &wanted]);
        (plain.join().unwrap_or_default(), full)
    });
    let commands: HashMap<i32, &str> = by_pid(&plain).collect();
    let want = format!("{ENGINE_CHILD_ENV}={marker}");
    by_pid(&full)
        .filter(|(pid, _)| pids.contains(pid))
        .filter_map(|(pid, with_env)| {
            let words = environment_words(commands.get(&pid)?, with_env)?;
            words.contains(&want.as_str()).then(|| {
                let session = words
                    .iter()
                    .filter_map(|w| w.strip_prefix("MARVIN_SESSION_ID="))
                    .find(|v| {
                        !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                    });
                (pid, session.map(str::to_string))
            })
        })
        .collect()
}

/// This process and those above it, which are never signalled.
fn own_line(rows: &[Row]) -> HashSet<i32> {
    let parents: HashMap<i32, i32> = rows.iter().map(|r| (r.pid, r.ppid)).collect();
    let mut line = HashSet::new();
    let mut at = i32::try_from(std::process::id()).unwrap_or(0);
    while at > 1 && line.insert(at) {
        at = parents.get(&at).copied().unwrap_or(0);
    }
    line
}

/// The processes below `roots`, the roots not among them.
pub fn descendants<'a>(rows: &'a [Row], roots: &HashSet<i32>) -> Vec<&'a Row> {
    let mut seen = roots.clone();
    let mut found = Vec::new();
    loop {
        let before = found.len();
        for row in rows {
            if seen.contains(&row.ppid) && seen.insert(row.pid) {
                found.push(row);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

/// What programs were seen to start, by process id and start time: the two
/// that survive the death of the parent.
#[derive(Debug, Default)]
pub struct Remembered(HashSet<(i32, String)>);

impl Remembered {
    /// Notes the descendants of `programs`. The new ones come back as the
    /// lines the watchdog reads.
    pub fn note(&mut self, rows: &[Row], programs: &HashSet<i32>) -> Vec<String> {
        descendants(rows, programs)
            .into_iter()
            .filter(|r| self.0.insert((r.pid, r.started.clone())))
            .map(|r| format!("{}\t{}\n", r.pid, r.started))
            .collect()
    }

    pub fn read_line(&mut self, line: &str) {
        if let Some((pid, started)) = line.trim_end().split_once('\t')
            && let Ok(pid) = pid.parse()
        {
            self.0.insert((pid, started.to_string()));
        }
    }

    fn holds(&self, row: &Row) -> bool {
        self.0.contains(&(row.pid, row.started.clone()))
    }
}

fn is_same(a: &Row, b: &Row) -> bool {
    (a.uid, a.pid, &a.started) == (b.uid, b.pid, &b.started)
}

/// Signals a process only if it is still the one that was chosen.
fn signal_if_same(row: &Row, signal: Signal) -> bool {
    let pid = row.pid.to_string();
    let now = parse_rows(&ps(&[
        "-ww",
        "-o",
        "uid=,pid=,ppid=,lstart=,comm=",
        "-p",
        &pid,
    ]));
    now.first().is_some_and(|now| is_same(row, now)) && kill(Pid::from_raw(row.pid), signal).is_ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub pid: i32,
    pub session: Option<String>,
}

/// Signalled processes that may still need killing.
#[derive(Debug, Default)]
#[must_use]
pub struct Signalled(Vec<Row>);

impl Signalled {
    /// Waits for them to go, and kills those that did not.
    pub fn finish(self, wait: Duration) {
        let end = Instant::now() + wait;
        let mut left = self.0;
        while !left.is_empty() && Instant::now() < end {
            std::thread::sleep(POLL);
            let running = list();
            left.retain(|row| running.iter().any(|now| is_same(row, now)));
        }
        for row in left {
            if signal_if_same(&row, Signal::SIGKILL) {
                telemetry::log(json!({"kind": "orphan_cli.killed", "pid": row.pid}));
            }
        }
    }
}

/// Stops what is left of earlier engines over this data folder: the orphaned
/// processes that carry the marker, what runs below them, and what was
/// remembered.
pub fn stop_leftovers(marker: &str, remembered: &Remembered) -> (Vec<Stopped>, Signalled) {
    stop_leftovers_telling(marker, remembered, |_| {})
}

/// [`stop_leftovers`], which first tells `before` whose programs are about to
/// be signalled.
pub fn stop_leftovers_telling(
    marker: &str,
    remembered: &Remembered,
    before: impl FnOnce(HashSet<String>),
) -> (Vec<Stopped>, Signalled) {
    let rows = list();
    let mine = own_line(&rows);
    let uid = getuid().as_raw();
    let usable = |r: &&Row| r.uid == uid && r.pid > 1 && !mine.contains(&r.pid);

    let orphans: HashSet<i32> = rows
        .iter()
        .filter(usable)
        .filter(|r| r.ppid == 1)
        .map(|r| r.pid)
        .collect();
    let marked = marked(&orphans, marker);
    let mut roots: HashSet<i32> = marked.keys().copied().collect();
    roots.extend(rows.iter().filter(|r| remembered.holds(r)).map(|r| r.pid));
    let below: HashSet<i32> = descendants(&rows, &roots).iter().map(|r| r.pid).collect();
    before(marked.values().flatten().cloned().collect());

    let mut stopped = Vec::new();
    let mut signalled = Vec::new();
    for row in rows.iter().filter(usable) {
        if !(roots.contains(&row.pid) || below.contains(&row.pid)) {
            continue;
        }
        if !signal_if_same(row, Signal::SIGTERM) {
            continue;
        }
        let session = marked.get(&row.pid).cloned().flatten();
        telemetry::log(json!({"kind": "orphan_cli.stopped", "pid": row.pid,
                              "marvinSessionId": session, "startedAt": row.started}));
        stopped.push(Stopped {
            pid: row.pid,
            session,
        });
        signalled.push(row.clone());
    }
    (stopped, Signalled(signalled))
}

/// The engine's shutdown: this process's own programs and what runs below
/// them. Once a program is gone its children are no longer
/// known as its own.
pub fn stop_own(programs: &[&Path]) -> Signalled {
    let uid = getuid().as_raw();
    let rows = list();
    let own = own_programs(&rows, programs);
    let below = descendants(&rows, &own);
    let signalled = rows
        .iter()
        .filter(|r| own.contains(&r.pid))
        .chain(below)
        .filter(|r| r.uid == uid && r.pid > 1)
        .filter(|r| signal_if_same(r, Signal::SIGTERM))
        .cloned()
        .collect();
    Signalled(signalled)
}

/// The sessions whose program the watchdog stopped, for the next start to
/// name in their transcripts.
const STOPPED_NOTE: &str = "stopped-programs.json";

fn note_stopped(data: &DataDir, stopped: HashSet<String>) {
    let mut sessions: HashSet<String> = take_stopped_note(data);
    sessions.extend(stopped);
    if !sessions.is_empty() {
        let _ = std::fs::write(data.0.join(STOPPED_NOTE), json!(sessions).to_string());
    }
}

/// The note of [`watch`], read once.
pub fn take_stopped_note(data: &DataDir) -> HashSet<String> {
    let path = data.0.join(STOPPED_NOTE);
    let noted = std::fs::read(&path).ok();
    let _ = std::fs::remove_file(&path);
    noted
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The watchdog: reads what the engine remembers until the engine is gone,
/// however it went, then stops what is left.
pub fn watch(input: impl BufRead, data: &DataDir) {
    let mut remembered = Remembered::default();
    for line in input.lines() {
        let Ok(line) = line else { break };
        remembered.read_line(&line);
    }
    let (_, signalled) = stop_leftovers_telling(&marker(data), &remembered, |sessions| {
        note_stopped(data, sessions);
    });
    signalled.finish(TERM_WAIT);
}
