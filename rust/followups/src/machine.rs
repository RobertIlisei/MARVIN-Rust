//! The limits of the Mac itself (ADR-0152): below one of them nothing new is
//! started, whichever project asks. They are the user's, one set for the whole
//! machine; without a file there are none.
//!
//! The opener, the merge pass, the background jobs and the named commands all
//! ask [`Machine::hold`].

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_base::{fsx, json, proc, spawn};
use nix::sys::statvfs::statvfs;
use serde_json::{Value, json};

use crate::lock;

const GB: f64 = (1u64 << 30) as f64;
/// One look serves everybody who asks within this time.
const FRESH: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Memory that can be had, in percent, as macOS counts it.
    pub free_memory_pct: f64,
    pub swap_gb: f64,
    /// On the volume of MARVIN's data folder.
    pub free_disk_gb: f64,
    /// Of the last minute.
    pub load: f64,
    pub cores: f64,
}

impl Reading {
    pub fn load_per_core(&self) -> f64 {
        self.load / self.cores
    }
}

/// Each is `None` where the user set none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    pub min_free_memory_pct: Option<f64>,
    pub max_swap_gb: Option<f64>,
    pub min_free_disk_gb: Option<f64>,
    pub max_load_per_core: Option<f64>,
    /// What one program of a tab may take, with all it started.
    pub max_program_gb: Option<f64>,
    /// End such a program. Off means: only say so.
    pub stop_programs: bool,
}

/// Name, lowest and highest value.
const NUMBERS: [(&str, f64, f64); 5] = [
    ("minFreeMemoryPct", 1.0, 80.0),
    ("maxSwapGb", 0.5, 512.0),
    ("minFreeDiskGb", 1.0, 4096.0),
    ("maxLoadPerCore", 0.5, 20.0),
    ("maxProgramGb", 0.1, 512.0),
];

impl Limits {
    /// `null` or nothing is no limit.
    pub fn read(v: &Value) -> Result<Self, String> {
        let number = |n: usize| -> Result<Option<f64>, String> {
            let (key, least, most) = NUMBERS[n];
            match &v[key] {
                Value::Null => Ok(None),
                given => given
                    .as_f64()
                    .filter(|x| (least..=most).contains(x))
                    .map(Some)
                    .ok_or_else(|| format!("{key} must be a number from {least} to {most}")),
            }
        };
        let limits = Self {
            min_free_memory_pct: number(0)?,
            max_swap_gb: number(1)?,
            min_free_disk_gb: number(2)?,
            max_load_per_core: number(3)?,
            max_program_gb: number(4)?,
            stop_programs: match &v["stopPrograms"] {
                Value::Null => false,
                on => on.as_bool().ok_or("stopPrograms must be true or false")?,
            },
        };
        if limits.stop_programs && limits.max_program_gb.is_none() {
            return Err("stopPrograms needs maxProgramGb".into());
        }
        Ok(limits)
    }

    pub fn to_json(&self) -> Value {
        json!({"minFreeMemoryPct": self.min_free_memory_pct, "maxSwapGb": self.max_swap_gb,
            "minFreeDiskGb": self.min_free_disk_gb, "maxLoadPerCore": self.max_load_per_core,
            "maxProgramGb": self.max_program_gb, "stopPrograms": self.stop_programs})
    }

    fn holds_starts(&self) -> bool {
        self.min_free_memory_pct
            .or(self.max_swap_gb)
            .or(self.min_free_disk_gb)
            .or(self.max_load_per_core)
            .is_some()
    }

    /// The limits that `now` breaks. One that held before is free again only
    /// when there is some room above it, or it would come and go.
    fn broken(&self, now: &Reading, held: &[&'static str]) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let mut check = |code: &'static str, over: bool, still: bool, say: String| {
            if over || (still && held.contains(&code)) {
                out.push((code, say));
            }
        };
        if let Some(least) = self.min_free_memory_pct {
            let is = now.free_memory_pct;
            check(
                "memory",
                is < least,
                is < least + 5.0,
                format!("{is:.0} % of the memory is free, the limit is {least} %"),
            );
        }
        if let Some(most) = self.max_swap_gb {
            let is = now.swap_gb;
            check(
                "swap",
                is > most,
                is > most * 0.85,
                format!("{is:.1} GB of swap is in use, the limit is {most} GB"),
            );
        }
        if let Some(least) = self.min_free_disk_gb {
            let is = now.free_disk_gb;
            check(
                "disk",
                is < least,
                is < least + (least * 0.1).max(1.0),
                format!("{is:.1} GB of disk is free, the limit is {least} GB"),
            );
        }
        if let Some(most) = self.max_load_per_core {
            let is = now.load_per_core();
            check(
                "load",
                is > most,
                is > most * 0.8,
                format!("the load is {is:.1} for each processor, the limit is {most}"),
            );
        }
        out
    }
}

/// Why nothing starts, as it was when it began: a text that changed with each
/// look would be news each time.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    codes: Vec<&'static str>,
    why: String,
}

type Reader = Box<dyn Fn() -> Option<Reading> + Send + Sync>;

pub struct Machine {
    data: DataDir,
    read: Mutex<Reader>,
    held: Mutex<Option<Held>>,
    file: Mutex<()>,
}

/// `sysctl -n kern.memorystatus_level vm.swapusage vm.loadavg hw.ncpu`.
fn parse(out: &str, free_disk_gb: f64) -> Option<Reading> {
    let mut lines = out.lines();
    let free_memory_pct = lines.next()?.trim().parse().ok()?;
    let used = lines.next()?.split_once("used = ")?.1;
    let used = used.split_whitespace().next()?;
    let (number, unit) = used.split_at(used.len().checked_sub(1)?);
    let unit = match unit {
        "K" => 1.0 / 1024.0 / 1024.0,
        "M" => 1.0 / 1024.0,
        "G" => 1.0,
        _ => return None,
    };
    let load: f64 = lines
        .next()?
        .trim_start_matches(['{', ' '])
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let cores: f64 = lines.next()?.trim().parse().ok()?;
    (cores > 0.0).then_some(Reading {
        free_memory_pct,
        swap_gb: number.parse::<f64>().ok()? * unit,
        free_disk_gb,
        load,
        cores,
    })
}

fn look(data: &DataDir) -> Option<Reading> {
    let volume = statvfs(&data.0).ok()?;
    let free = volume.blocks_available() as f64 * volume.fragment_size() as f64 / GB;
    let mut command = spawn::command("/usr/sbin/sysctl", None);
    command
        .args(["-n", "kern.memorystatus_level", "vm.swapusage"])
        .args(["vm.loadavg", "hw.ncpu"])
        .env("LC_ALL", "C");
    parse(
        &proc::output(command, Duration::from_secs(3), 4096).ok()?,
        free,
    )
}

impl Machine {
    pub fn new(data: DataDir) -> Arc<Self> {
        let (at, last) = (data.clone(), Mutex::new(None::<(Instant, Reading)>));
        let read = move || {
            let mut last = lock(&last);
            if let Some((when, reading)) = *last
                && when.elapsed() < FRESH
            {
                return Some(reading);
            }
            *last = look(&at).map(|reading| (Instant::now(), reading));
            last.map(|(_, reading)| reading)
        };
        Arc::new(Self {
            data,
            read: Mutex::new(Box::new(read)),
            held: Mutex::default(),
            file: Mutex::default(),
        })
    }

    /// Another way to look (tests).
    pub fn set_reader(&self, read: impl Fn() -> Option<Reading> + Send + Sync + 'static) {
        *lock(&self.read) = Box::new(read);
    }

    pub fn reading(&self) -> Option<Reading> {
        lock(&self.read)()
    }

    fn path(&self) -> PathBuf {
        self.data.0.join("machine.json")
    }

    /// A file that cannot be read is not a file without limits.
    pub fn limits(&self) -> Result<Limits, String> {
        let text = match fsx::read_text(&self.path()) {
            Ok(text) => text,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Limits::default()),
            Err(why) => return Err(format!("the limits of the Mac cannot be read: {why}")),
        };
        json::parse(&text)
            .filter(Value::is_object)
            .ok_or_else(|| "the file is damaged".to_string())
            .and_then(|v| Limits::read(&v))
            .map_err(|why| format!("the limits of the Mac cannot be read: {why}"))
    }

    pub fn set_limits(&self, limits: &Limits) -> Result<(), String> {
        let _one = lock(&self.file);
        let saved = fsx::keep_unreadable(&self.path(), Value::is_object);
        saved.map_err(|why| format!("the limits were not saved: {why}"))?;
        fsx::write_atomic(
            &self.path(),
            format!("{}\n", json::stringify_pretty(&limits.to_json())),
        )
        .map_err(|why| format!("the limits were not saved: {why}"))
    }

    /// Why nothing new may start now. The one question for all that start
    /// something.
    pub fn hold(&self) -> Option<String> {
        let limits = match self.limits() {
            Ok(limits) => limits,
            Err(why) => return Some(why),
        };
        if !limits.holds_starts() {
            *lock(&self.held) = None;
            return None;
        }
        let Some(now) = self.reading() else {
            return Some("the state of the Mac cannot be read, and you set limits for it".into());
        };
        let mut held = lock(&self.held);
        let before = held.as_ref().map_or(Vec::new(), |h| h.codes.clone());
        let broken = limits.broken(&now, &before);
        let codes: Vec<_> = broken.iter().map(|(code, _)| *code).collect();
        if codes.is_empty() {
            *held = None;
        } else if codes != before {
            let all: Vec<String> = broken.into_iter().map(|(_, say)| say).collect();
            *held = Some(Held {
                codes,
                why: format!("the Mac is at its limit: {}", all.join("; ")),
            });
        }
        held.as_ref().map(|h| h.why.clone())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const CALM: Reading = Reading {
        free_memory_pct: 70.0,
        swap_gb: 0.5,
        free_disk_gb: 100.0,
        load: 3.0,
        cores: 10.0,
    };

    fn machine() -> (tempfile::TempDir, Arc<Machine>, Arc<Mutex<Option<Reading>>>) {
        let dir = tempfile::tempdir().unwrap();
        let m = Machine::new(DataDir(dir.path().into()));
        let now = Arc::new(Mutex::new(Some(CALM)));
        let read = now.clone();
        m.set_reader(move || *lock(&read));
        (dir, m, now)
    }

    #[test]
    fn what_sysctl_says_is_read_whole_or_not_at_all() {
        let out = "69\ntotal = 6144.00M  used = 4711.00M  free = 1433.00M  (encrypted)\n{ 19.33 20.23 24.13 }\n18\n";
        let r = parse(out, 7.0).unwrap();
        assert_eq!((r.free_memory_pct, r.free_disk_gb), (69.0, 7.0));
        assert!((r.swap_gb - 4.6).abs() < 0.01 && (r.load_per_core() - 1.07).abs() < 0.01);
        for bad in [
            "",
            "69\n",
            &out.replace("used", "gone"),
            &out.replace("18", "0"),
        ] {
            assert_eq!(parse(bad, 7.0), None, "{bad}");
        }
        // The real one, on this Mac.
        assert!(look(&DataDir(std::env::temp_dir())).is_some());
    }

    #[test]
    fn without_limits_nothing_is_held_and_nothing_is_read() {
        let (_dir, m, now) = machine();
        *lock(&now) = None;
        assert_eq!(m.hold(), None);
        // A limit on one tab's program holds no start.
        let only = Limits::read(&json!({"maxProgramGb": 4})).unwrap();
        m.set_limits(&only).unwrap();
        assert_eq!(m.hold(), None);
    }

    #[test]
    fn each_limit_holds_and_lets_go_only_with_room_to_spare() {
        type Set = fn(&mut Reading, f64);
        let cases: [(&str, f64, Set, [f64; 4]); 4] = [
            (
                "minFreeMemoryPct",
                20.0,
                |r, x| r.free_memory_pct = x,
                [21.0, 19.0, 23.0, 26.0],
            ),
            (
                "maxSwapGb",
                10.0,
                |r, x| r.swap_gb = x,
                [9.9, 10.1, 9.0, 8.0],
            ),
            (
                "minFreeDiskGb",
                20.0,
                |r, x| r.free_disk_gb = x,
                [20.5, 19.0, 21.0, 23.0],
            ),
            (
                "maxLoadPerCore",
                2.0,
                |r, x| r.load = x * 10.0,
                [1.9, 2.1, 1.7, 1.5],
            ),
        ];
        for (key, limit, set, [near, over, back, free]) in cases {
            let (_dir, m, now) = machine();
            m.set_limits(&Limits::read(&json!({key: limit})).unwrap())
                .unwrap();
            let at = |x: f64| {
                set(lock(&now).as_mut().unwrap(), x);
                m.hold()
            };
            assert_eq!(at(near), None, "{key}: not yet");
            let why = at(over).unwrap();
            assert!(why.contains(&format!("the limit is {limit}")), "{why}");
            assert_eq!(at(back), Some(why), "{key}: held, and with the same words");
            assert_eq!(at(free), None, "{key}");
            assert_eq!(at(back), None, "{key}: free until the limit itself is met");
        }
    }

    #[test]
    fn what_cannot_be_read_holds() {
        let (dir, m, now) = machine();
        let set = json!({"minFreeMemoryPct": 20, "maxLoadPerCore": 2});
        m.set_limits(&Limits::read(&set).unwrap()).unwrap();
        assert_eq!(m.hold(), None);
        *lock(&now) = None;
        assert!(m.hold().is_some());
        *lock(&now) = Some(CALM);
        let file = dir.path().join("machine.json");
        for bad in [
            "",
            "[]",
            "{\"minFreeMemoryPct\": \"20\"}",
            "{\"maxSwapGb\": -1}",
        ] {
            std::fs::write(&file, bad).unwrap();
            assert!(m.hold().unwrap().contains("cannot be read"), "{bad}");
        }
        for bad in [
            json!({"minFreeMemoryPct": 99}),
            json!({"stopPrograms": true}),
            json!({"stopPrograms": "yes", "maxProgramGb": 4}),
        ] {
            assert!(Limits::read(&bad).is_err(), "{bad}");
        }
    }
}
