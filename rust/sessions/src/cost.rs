//! `cost-tracker.ts`. The file is kept as the JSON it is. Money is `f64`,
//! summed in the order of the entries, as the original sums it. A value of a
//! type the original would coerce (a cost that is a string) is `Unsupported`:
//! only the original answers it faithfully.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::paths::DataDir;
use marvin_base::{file_lock, fsx, js, json};
use serde_json::{Map, Value, json};

use crate::jsonx;
use crate::transcript::Unreadable;

mod record;
mod summary;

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

/// `toISOString` output, the one form both sides read alike.
fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 24
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'.',
            23 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

fn stamp(value: Option<&Value>) -> Result<&str, Unreadable> {
    value
        .and_then(Value::as_str)
        .filter(|s| is_stamp(s) && js::date_parse(s).is_some())
        .ok_or(Unreadable::Unsupported)
}

struct FileCache {
    path: PathBuf,
    mtime_ms: f64,
    size: u64,
    data: Arc<Value>,
}

/// The ledger of one data folder, its parse cached by `(mtime, size)`.
#[derive(Default)]
pub struct CostFile {
    cache: Mutex<Option<FileCache>>,
    parses: std::sync::atomic::AtomicU64,
}

fn empty_file() -> Value {
    json!({"entries": []})
}

pub fn cost_path(data: &DataDir) -> PathBuf {
    data.0.join("cost-tracker.json")
}

fn entries(file: &Value) -> &[Value] {
    file.get("entries")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn object_mut(value: &mut Value) -> &mut Map<String, Value> {
    if !value.is_object() {
        *value = Value::Object(json::spread(value));
    }
    match value {
        Value::Object(map) => map,
        // INFALLIBLE: made an object just above.
        _ => unreachable!(),
    }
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

    /// A damaged file is moved aside, so the history survives the next write.
    pub fn read(&self, data: &DataDir) -> Result<Arc<Value>, Unreadable> {
        let path = cost_path(data);
        let mut slot = self.slot();
        let Ok(stat) = fs::metadata(&path) else {
            *slot = None;
            return Ok(Arc::new(empty_file()));
        };
        let (mtime_ms, size) = (fsx::mtime_ms(&stat), stat.len());
        if let Some(hit) = slot.as_ref()
            && hit.path == path
            && hit.mtime_ms == mtime_ms
            && hit.size == size
        {
            return Ok(hit.data.clone());
        }
        let Ok(raw) = fsx::read_text(&path) else {
            return Ok(Arc::new(empty_file()));
        };
        self.parses
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match json::parse(&raw) {
            Some(mut parsed @ (Value::Object(_) | Value::Array(_))) => {
                if parsed.is_array() {
                    // A list has no `entries` either, and writes back as a list.
                    return Err(Unreadable::Unsupported);
                }
                if !parsed.get("entries").is_some_and(Value::is_array) {
                    object_mut(&mut parsed).insert("entries".into(), json!([]));
                }
                let parsed = Arc::new(parsed);
                *slot = Some(FileCache {
                    path,
                    mtime_ms,
                    size,
                    data: parsed.clone(),
                });
                Ok(parsed)
            }
            None if jsonx::js_accepts(&raw) => Err(Unreadable::Unsupported),
            _ => {
                *slot = None;
                let mut aside = path.clone().into_os_string();
                aside.push(format!(".corrupt-{}", js::now_ms()));
                let _ = fs::rename(&path, aside);
                Ok(Arc::new(empty_file()))
            }
        }
    }

    /// Temp file and rename, so a crash mid-write cannot truncate the ledger.
    fn write(&self, data: &DataDir, file: Value) -> Result<(), Unreadable> {
        let path = cost_path(data);
        let mut slot = self.slot();
        *slot = None;
        if !data.0.exists() {
            fs::create_dir_all(&data.0).map_err(|e| thrown(&e, "mkdir", &data.0))?;
            let _ = fs::set_permissions(&data.0, fs::Permissions::from_mode(0o700));
        }
        let mut tmp = path.clone().into_os_string();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, json::stringify_pretty(&file)).map_err(|e| thrown(&e, "open", &tmp))?;
        fs::rename(&tmp, &path).map_err(|e| thrown(&e, "rename", &tmp))?;
        if let Ok(stat) = fs::metadata(&path) {
            *slot = Some(FileCache {
                path,
                mtime_ms: fsx::mtime_ms(&stat),
                size: stat.len(),
                data: Arc::new(file),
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
        change: impl FnOnce(&mut Value) -> Result<(bool, T), Unreadable>,
    ) -> Result<T, Unreadable> {
        let path = cost_path(data);
        marvin_base::keyed_lock::with_keyed_lock(&format!("cost:{}", path.display()), || {
            let _held = file_lock::hold(&path).map_err(|e| thrown(&e, "open", &path))?;
            let mut file = Value::clone(&*self.read(data)?);
            let (write, out) = change(&mut file)?;
            if write {
                self.write(data, file)?;
            }
            Ok(out)
        })
    }
}
