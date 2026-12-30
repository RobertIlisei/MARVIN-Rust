//! `cost-tracker.ts`. The file stays the JSON the original writes. Money is `f64`,
//! summed in the order of the entries, as the original sums it. An entry or a
//! field no version of the original wrote is skipped, and said so.

use std::fs;
use std::io::{BufWriter, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::paths::DataDir;
use marvin_base::{file_lock, fsx, js};
use serde_json::{Map, Value};

use crate::transcript::Unreadable;

mod ledger;
mod record;
mod summary;

pub use ledger::{Entry, Ledger};
pub use record::rate_limit_payload;
pub use summary::{Filter, open_router_poll_due, visible_windows, window_label};

const KEY_SOURCES: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "apiKeyHelper",
    "/login managed key",
    "user",
    "project",
    "org",
    "temporary",
];
const SIGNALS: [&str; 4] = [
    "subscriptionType",
    "tokenSource",
    "apiKeySource",
    "apiProvider",
];

/// What the SDK says about the account, minus anything naming a person.
pub fn account_signals(info: &Value) -> Map<String, Value> {
    SIGNALS
        .iter()
        .filter_map(|key| {
            let v = info.get(*key)?.as_str()?;
            (!v.is_empty() && js::len(v) <= 200).then(|| ((*key).to_string(), v.into()))
        })
        .collect()
}

/// Who pays for a turn. `auth` is `(mode, provider)`.
pub fn classify_auth_mode(
    auth: Option<(&str, Option<&str>)>,
    sdk: &Map<String, Value>,
) -> &'static str {
    let signal = |key: &str| {
        sdk.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    if matches!(auth, Some(("api-key", Some("openrouter")))) {
        return "openrouter";
    }
    if let Some(provider) = signal("apiProvider")
        && provider != "firstParty"
    {
        return if provider == "gateway" {
            "gateway"
        } else {
            "cloud-provider"
        };
    }
    let key_source = signal("apiKeySource");
    if key_source.is_some_and(|k| KEY_SOURCES.contains(&k)) {
        return "anthropic-api";
    }
    let no_key = matches!(key_source, None | Some("none" | "oauth"));
    if signal("subscriptionType").is_some() || (signal("tokenSource").is_some() && no_key) {
        return "subscription";
    }
    match auth.map(|a| a.0) {
        Some("api-key") => "anthropic-api",
        Some("oauth") => "subscription",
        Some("host-credentials") if no_key => "subscription",
        _ => "other",
    }
}

fn non_neg(n: f64) -> f64 {
    if n.is_finite() && n > 0.0 { n } else { 0.0 }
}

/// This turn's share of a cumulative counter.
pub fn cumulative_delta(current: f64, baseline: Option<f64>) -> f64 {
    match baseline {
        Some(baseline) if current >= baseline => non_neg(current - baseline),
        _ => non_neg(current),
    }
}

/// `Number(value)`.
fn to_number(value: Option<&Value>) -> f64 {
    match value {
        None | Some(Value::Object(_)) => f64::NAN,
        Some(Value::Null) => 0.0,
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => js::number(s),
        Some(Value::Array(a)) => match a.as_slice() {
            [] => 0.0,
            [one @ (Value::String(_) | Value::Number(_) | Value::Null)] => to_number(Some(one)),
            _ => f64::NAN,
        },
    }
}

/// The names every JavaScript object answers to.
fn inherited(key: &str) -> bool {
    matches!(
        key,
        "__proto__"
            | "constructor"
            | "toString"
            | "toLocaleString"
            | "valueOf"
            | "hasOwnProperty"
            | "isPrototypeOf"
            | "propertyIsEnumerable"
            | "__defineGetter__"
            | "__defineSetter__"
            | "__lookupGetter__"
            | "__lookupSetter__"
    )
}

/// The `at` of an entry, when it is a date.
fn stamp(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|s| s.get(..10).is_some() && js::date_parse(s).is_some())
}

fn set_aside(path: &Path) -> Result<(), String> {
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".corrupt-{}", js::now_ms()));
    eprintln!(
        "[cost] {} cannot be read: kept as {}",
        path.display(),
        Path::new(&aside).display()
    );
    fs::rename(path, aside).map_err(|why| {
        let path = path.display();
        format!("{path} is damaged and could not be moved aside ({why}), so nothing was changed.")
    })
}

struct FileCache {
    path: PathBuf,
    mtime_ms: f64,
    size: u64,
    data: Arc<Ledger>,
}

/// The ledger of one data folder, its parse cached by `(mtime, size)`.
#[derive(Default)]
pub struct CostFile {
    cache: Mutex<Option<FileCache>>,
    parses: std::sync::atomic::AtomicU64,
}

pub fn cost_path(data: &DataDir) -> PathBuf {
    data.0.join("cost-tracker.json")
}

fn thrown(error: &std::io::Error, syscall: &str, path: &Path) -> Unreadable {
    Unreadable::Thrown(fsx::node_error(error, syscall, path))
}

impl CostFile {
    /// How often the file has been parsed.
    pub fn parses(&self) -> u64 {
        self.parses.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<FileCache>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A file that cannot be read shows nothing spent.
    pub fn read(&self, data: &DataDir) -> Result<Arc<Ledger>, Unreadable> {
        Ok(self.held(data).unwrap_or_default())
    }

    /// What a change starts from: a file that is there and cannot be read is
    /// an error, for its history would be written over. A damaged one is moved
    /// aside, so the history survives the next write.
    fn held(&self, data: &DataDir) -> Result<Arc<Ledger>, String> {
        let path = cost_path(data);
        let mut slot = self.slot();
        let stat = match fs::metadata(&path) {
            Ok(stat) => stat,
            Err(why) => {
                *slot = None;
                return if why.kind() == std::io::ErrorKind::NotFound {
                    Ok(Arc::default())
                } else {
                    Err(fsx::cannot_be_read(&path, &why))
                };
            }
        };
        let (mtime_ms, size) = (fsx::mtime_ms(&stat), stat.len());
        if let Some(hit) = slot.as_ref()
            && hit.path == path
            && hit.mtime_ms == mtime_ms
            && hit.size == size
        {
            return Ok(hit.data.clone());
        }
        let raw = fsx::read_text(&path).map_err(|why| fsx::cannot_be_read(&path, &why))?;
        self.parses
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Ok(parsed) = Ledger::parse(&raw) else {
            *slot = None;
            set_aside(&path)?;
            return Ok(Arc::default());
        };
        let parsed = Arc::new(parsed);
        *slot = Some(FileCache {
            path,
            mtime_ms,
            size,
            data: parsed.clone(),
        });
        Ok(parsed)
    }

    /// Temp file and rename, so a crash mid-write cannot truncate the ledger.
    fn write(
        slot: &mut Option<FileCache>,
        data: &DataDir,
        file: Arc<Ledger>,
    ) -> Result<(), Unreadable> {
        let path = cost_path(data);
        *slot = None;
        if !data.0.exists() {
            fs::create_dir_all(&data.0).map_err(|e| thrown(&e, "mkdir", &data.0))?;
            let _ = fs::set_permissions(&data.0, fs::Permissions::from_mode(0o700));
        }
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = PathBuf::from(tmp);
        fs::File::create(&tmp)
            .and_then(|created| {
                let mut out = BufWriter::with_capacity(1 << 16, created);
                file.write_to(&mut out)?;
                out.flush()
            })
            .map_err(|e| thrown(&e, "open", &tmp))?;
        fs::rename(&tmp, &path).map_err(|e| thrown(&e, "rename", &tmp))?;
        if let Ok(stat) = fs::metadata(&path) {
            *slot = Some(FileCache {
                path,
                mtime_ms: fsx::mtime_ms(&stat),
                size: stat.len(),
                data: file,
            });
        }
        Ok(())
    }
    /// Read, change, write, one writer of this process at a time. `change`
    /// answers whether there is something to write. `cost-tracker.json.lock`,
    /// which the original takes too, keeps other processes out.
    fn change<T>(
        &self,
        data: &DataDir,
        change: impl FnOnce(&mut Ledger) -> Result<(bool, T), Unreadable>,
    ) -> Result<T, Unreadable> {
        let path = cost_path(data);
        marvin_base::keyed_lock::with_keyed_lock(&format!("cost:{}", path.display()), || {
            let _held = file_lock::hold(&path).map_err(|e| thrown(&e, "open", &path))?;
            let mut file = self.held(data).map_err(Unreadable::Thrown)?;
            // Changed where it lies, as the original does: the cache gives up
            // its hold, and readers wait for the change and its write.
            let mut slot = self.slot();
            let kept = slot.take().filter(|hit| Arc::ptr_eq(&hit.data, &file));
            let kept = kept.map(|hit| (hit.path, hit.mtime_ms, hit.size));
            let (write, out) = change(Arc::make_mut(&mut file))?;
            if write {
                Self::write(&mut slot, data, file)?;
            } else if let Some((path, mtime_ms, size)) = kept {
                *slot = Some(FileCache {
                    path,
                    mtime_ms,
                    size,
                    data: file,
                });
            }
            Ok(out)
        })
    }
}
