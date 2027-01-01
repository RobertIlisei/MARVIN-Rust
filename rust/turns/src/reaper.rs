//! Programs left running and what they started (`orphan-cli.ts`, plan 2.3).
//!
//! A process is signalled only if it was remembered as a descendant of a
//! program and still has that start time, or carries this data folder's
//! marker. macOS does not show the environment of its own binaries (`/bin/zsh`,
//! `/bin/sleep`), so the marker finds the program but not every command it
//! ran: those are remembered while their parent lives.

use marvin_base::spawn::Start as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_base::proc;
use nix::sys::signal::{Signal, kill};
use nix::unistd::{Pid, getuid};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::telemetry;

pub const ENGINE_CHILD_ENV: &str = "MARVIN_ENGINE_CHILD";
pub const TERM_WAIT: Duration = Duration::from_secs(5);
const POLL: Duration = Duration::from_millis(250);
/// `top` answers within a second or two; a busy Mac takes longer.
const SIZES_WAIT: Duration = Duration::from_secs(10);
const MAX_SIZES_BYTES: u64 = 1 << 20;

/// The programs this process started and still runs. Their path says nothing:
/// `claude` can be a script, and runs as its interpreter.
static RUNNING: Mutex<BTreeMap<i32, Tab>> = Mutex::new(BTreeMap::new());

/// Whose turn a program runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub project: String,
    pub session: String,
}

pub struct Own(i32);

pub fn own(pid: u32, tab: Tab) -> Own {
    let pid = i32::try_from(pid).unwrap_or(0);
    running().insert(pid, tab);
    Own(pid)
}

impl Drop for Own {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

fn running() -> MutexGuard<'static, BTreeMap<i32, Tab>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// This process's own programs among `rows`: those it noted as it started
/// them, and its children at one of these paths.
pub fn own_programs(rows: &[Row], paths: &[PathBuf]) -> HashSet<i32> {
    let me = i32::try_from(std::process::id()).unwrap_or(0);
    let noted = running();
    rows.iter()
        .filter(|r| r.ppid == me)
        .filter(|r| noted.contains_key(&r.pid) || paths.iter().any(|p| p == Path::new(&r.path)))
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
    carrying(pids, &format!("{ENGINE_CHILD_ENV}={marker}"))
}

/// Which of `pids` have this word in their environment, with the tab each one
/// says it is.
fn carrying(pids: &HashSet<i32>, want: &str) -> HashMap<i32, Option<String>> {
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
    by_pid(&full)
        .filter(|(pid, _)| pids.contains(pid))
        .filter_map(|(pid, with_env)| {
            let words = environment_words(commands.get(&pid)?, with_env)?;
            words.contains(&want).then(|| {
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

/// Processes that belong to a run and are not in its group.
#[derive(Debug, Default)]
#[must_use]
pub struct Strays(Vec<Row>);

/// What runs below `leader` in another group, and every orphan that carries
/// `word` in its environment.
pub fn strays(leader: i32, word: &str) -> Strays {
    let rows = list();
    let uid = getuid().as_raw();
    let mine = own_line(&rows);
    let usable = |r: &&Row| r.uid == uid && r.pid > 1 && !mine.contains(&r.pid);
    let orphans = rows.iter().filter(usable).filter(|r| r.ppid == 1);
    let mut roots: HashSet<i32> = carrying(&orphans.map(|r| r.pid).collect(), word)
        .into_keys()
        .collect();
    let marked = roots.clone();
    if leader > 1 {
        roots.insert(leader);
    }
    let below: HashSet<i32> = descendants(&rows, &roots).iter().map(|r| r.pid).collect();
    let away = |r: &&Row| {
        let group = nix::unistd::getpgid(Some(Pid::from_raw(r.pid)));
        group.is_ok_and(|g| g.as_raw() != leader)
    };
    Strays(
        rows.iter()
            .filter(usable)
            .filter(|r| marked.contains(&r.pid) || below.contains(&r.pid))
            .filter(away)
            .cloned()
            .collect(),
    )
}

impl Strays {
    /// Asks each to end, and kills what is left after `wait`.
    pub fn end(self, wait: Duration) {
        let told = self
            .0
            .into_iter()
            .filter(|r| signal_if_same(r, Signal::SIGTERM))
            .collect();
        Signalled(told).finish(wait);
    }
}

/// Something a tab started, with all that runs below it.
#[derive(Debug, Clone)]
pub struct Program {
    pub tab: Tab,
    /// Memory of all of it. Pages that two of them share count twice.
    pub bytes: u64,
    root: Row,
}

/// Memory by process id, with what the system has compressed or swapped out.
/// `ps` shows only what is resident, and on a Mac short of memory a large
/// program that idles looks small there.
fn sizes() -> Result<HashMap<i32, u64>, String> {
    let mut top = marvin_base::spawn::command("/usr/bin/top", None);
    top.args(["-l", "1", "-stats", "pid,mem"])
        .env("LC_ALL", "C");
    sizes_from(top, SIZES_WAIT)
}

fn sizes_from(top: Command, limit: Duration) -> Result<HashMap<i32, u64>, String> {
    let read = footprints(&proc::output(top, limit, MAX_SIZES_BYTES)?);
    if read.is_empty() {
        return Err("the list of processes shows no memory".into());
    }
    Ok(read)
}

/// The table below the line `PID MEM`: `96921  8576K`.
fn footprints(out: &str) -> HashMap<i32, u64> {
    let mut lines = out.lines();
    let _ = lines.find(|l| l.split_whitespace().eq(["PID", "MEM"]));
    by_pid(&lines.collect::<Vec<_>>().join("\n"))
        .filter_map(|(pid, size)| Some((pid, bytes_of(size.trim())?)))
        .collect()
}

fn bytes_of(size: &str) -> Option<u64> {
    let size = size.trim_end_matches(['+', '-']);
    let (number, unit) = size.split_at(size.len().checked_sub(1)?);
    let shift = match unit {
        "B" => 0,
        "K" => 10,
        "M" => 20,
        "G" => 30,
        "T" => 40,
        _ => return None,
    };
    Some(number.parse::<u64>().ok()? << shift)
}

/// What the tabs of this process run now: the children of their `claude`
/// programs, which are not among them, and `jobs`, the leaders this process
/// started for a tab. Each is proven by the chain of parents up to this
/// process; one that left its chain is not in the list.
///
/// An error says why nobody knows what they take.
pub fn tab_programs(jobs: &[(i32, Tab)]) -> Result<Vec<Program>, String> {
    let claudes = running().clone();
    if claudes.is_empty() && jobs.is_empty() {
        return Ok(Vec::new());
    }
    let (rows, sizes) = (list(), sizes()?);
    let me = i32::try_from(std::process::id()).unwrap_or(0);
    let mine = own_line(&rows);
    let uid = getuid().as_raw();
    let ours = |pid: i32| rows.iter().any(|r| r.pid == pid && r.ppid == me);
    let tab_of = |r: &Row| {
        let below = claudes.get(&r.ppid).filter(|_| ours(r.ppid));
        let job = jobs.iter().find(|(pid, _)| *pid == r.pid && r.ppid == me);
        below.or(job.map(|(_, tab)| tab)).cloned()
    };
    let found = rows
        .iter()
        .filter(|r| r.uid == uid && r.pid > 1 && !mine.contains(&r.pid))
        .filter_map(|r| {
            let tab = tab_of(r)?;
            let below = descendants(&rows, &HashSet::from([r.pid]));
            let all = std::iter::once(r).chain(below);
            Some(Program {
                tab,
                bytes: all.filter_map(|r| sizes.get(&r.pid)).sum(),
                root: r.clone(),
            })
        });
    Ok(found.collect())
}

impl Program {
    pub fn pid(&self) -> i32 {
        self.root.pid
    }

    /// The last part of its path.
    pub fn name(&self) -> &str {
        self.root.path.rsplit('/').next().unwrap_or_default()
    }

    /// Tells it from another process that gets the same id later.
    pub fn key(&self) -> String {
        format!("{}@{}", self.root.pid, self.root.started)
    }

    /// Ends it with all that runs below it now, if it is still the same one
    /// under the same parent. False when nothing was signalled.
    pub fn stop(&self, wait: Duration) -> bool {
        let rows = list();
        let same = |r: &&Row| is_same(r, &self.root) && r.ppid == self.root.ppid;
        let Some(root) = rows.iter().find(same) else {
            return false;
        };
        let mine = own_line(&rows);
        let told: Vec<Row> = std::iter::once(root)
            .chain(descendants(&rows, &HashSet::from([root.pid])))
            .filter(|r| r.uid == root.uid && r.pid > 1 && !mine.contains(&r.pid))
            .filter(|r| signal_if_same(r, Signal::SIGTERM))
            .cloned()
            .collect();
        let any = !told.is_empty();
        Signalled(told).finish(wait);
        any
    }
}

/// The engine's shutdown: this process's own programs and what runs below
/// them. Once a program is gone its children are no longer
/// known as its own.
pub fn stop_own(programs: &[PathBuf]) -> Signalled {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_memory_table_is_read_with_its_units() {
        let out = "Processes: 3 total \nPhysMem: 35G used (4952M wired), 314M unused.\n\n\
            PID    MEM  \n96921  8576K\n412    295M+\n7      3G   \n8      0B\n9      N/A\n";
        let read = footprints(out);
        let of = |pid| read.get(&pid).copied();
        assert_eq!(of(96921), Some(8576 << 10));
        assert_eq!(
            (of(412), of(7), of(8)),
            (Some(295 << 20), Some(3 << 30), Some(0))
        );
        assert_eq!(of(9), None);
        assert_eq!(read.len(), 4);
        assert!(footprints("no table").is_empty());
    }

    #[test]
    fn a_list_that_hangs_or_fails_is_an_error_in_time() {
        let of = |program: &str, args: &[&str]| {
            let mut c = Command::new(program);
            c.args(args);
            let began = Instant::now();
            let read = sizes_from(c, Duration::from_millis(200));
            assert!(began.elapsed() < Duration::from_secs(5), "{program}");
            read
        };
        assert!(of("/bin/sleep", &["30"]).is_err());
        assert!(of("/usr/bin/false", &[]).is_err());
        assert!(of("/bin/echo", &["no table"]).is_err());
        let table = of("/bin/echo", &["PID MEM\n12 3M"]);
        assert!(table.is_ok_and(|t| t.get(&12) == Some(&(3 << 20))));
    }
}
