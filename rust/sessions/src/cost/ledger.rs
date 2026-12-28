//! The ledger in memory: each entry as the text it is written as, and beside it
//! the fields the sums read. A parsed tree of a 44 MB file is several hundred
//! megabytes; this is little more than the file.

use std::collections::HashSet;
use std::io::{self, Write};
use std::sync::Arc;

use marvin_base::json;
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::{inherited, stamp};

/// `null` is what the original wrote for a sum that was not a number, and what
/// it then adds as zero.
pub(super) fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Null) => Some(0.0),
        value => value.and_then(Value::as_f64),
    }
}

/// A string, or nothing where the original reads `?? fallback`.
pub(super) fn text(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).filter(|s| !inherited(s))
}

/// The counters of an entry, in the order the original names them.
pub(super) const SUMS: [&str; 7] = [
    "costUsd",
    "inputTokens",
    "outputTokens",
    "cacheCreationTokens",
    "cacheReadTokens",
    "cacheWrite5mTokens",
    "cacheWrite1hTokens",
];

#[derive(Debug)]
pub(super) struct ModelUse {
    pub model: Arc<str>,
    pub cost: f64,
    /// input, output, cache read, cache creation
    pub tokens: [f64; 4],
    pub unknown_basis: bool,
}

/// What the sums and the next turn's baseline read of one entry.
#[derive(Debug)]
pub(super) struct Row {
    /// As written, for the filters.
    pub project: Option<Arc<str>>,
    pub session: Option<Arc<str>>,
    pub sdk_session: Option<Box<str>>,
    pub has_cumulative: bool,
    pub v2: bool,
    pub cost: Option<f64>,
    /// The `at` when it is a date, and the instant it names.
    pub at: Option<(Box<str>, i64)>,
    pub sums: Option<[f64; 7]>,
    /// `text()` of the three: nothing for an inherited name.
    pub session_name: bool,
    pub auth_mode: Option<Arc<str>>,
    pub model: Option<Arc<str>>,
    pub cost_kind: Option<Arc<str>>,
    /// Whether the entry lists models at all, readable or not.
    pub lists_models: bool,
    pub models: Box<[ModelUse]>,
}

#[derive(Default)]
struct Names(HashSet<Arc<str>>);

impl Names {
    fn of(&mut self, s: &str) -> Arc<str> {
        if let Some(known) = self.0.get(s) {
            return known.clone();
        }
        let new: Arc<str> = s.into();
        self.0.insert(new.clone());
        new
    }
}

/// One element of `entries`.
#[derive(Debug)]
pub struct Entry {
    text: Box<str>,
    /// Nothing for an element that is not an object.
    pub(super) row: Option<Row>,
}

impl Entry {
    fn new(value: &Value, names: &mut Names) -> Self {
        let mut out = String::new();
        json::stringify_pretty_at(&mut out, value, 2);
        let row = value.is_object().then(|| {
            let mut name = |v: Option<&str>| v.map(|s| names.of(s));
            let project = name(value.get("projectId").and_then(Value::as_str));
            let session = name(value.get("marvinSessionId").and_then(Value::as_str));
            let auth_mode = name(text(value.get("authMode")));
            let model = name(text(value.get("model")));
            let cost_kind = name(value.get("costKind").and_then(Value::as_str));
            let mut sums = Some([0.0; 7]);
            for (i, key) in SUMS.iter().enumerate() {
                let read = match value.get(*key) {
                    None if i >= 5 => Some(0.0),
                    v => number(v),
                };
                match (read, sums.as_mut()) {
                    (Some(read), Some(sums)) => sums[i] = read,
                    _ => sums = None,
                }
            }
            let list = value.get("models").and_then(Value::as_array);
            let models = list
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    let model = names.of(text(m.get("model"))?);
                    let count = |key: &str| number(m.get(key)).unwrap_or_default();
                    Some(ModelUse {
                        model,
                        cost: count("costUsd"),
                        tokens: [
                            count("inputTokens"),
                            count("outputTokens"),
                            count("cacheReadTokens"),
                            count("cacheCreationTokens"),
                        ],
                        unknown_basis: m.get("costBasis").and_then(Value::as_str)
                            == Some("unknown"),
                    })
                })
                .collect();
            Row {
                project,
                sdk_session: value
                    .get("sdkSessionId")
                    .and_then(Value::as_str)
                    .map(Into::into),
                has_cumulative: json::truthy(value.get("sdkCumulative")),
                v2: value.get("v").and_then(Value::as_f64) == Some(2.0),
                cost: number(value.get("costUsd")),
                at: stamp(value.get("at"))
                    .and_then(|at| Some((at.into(), marvin_base::js::date_parse(at)?))),
                sums,
                session_name: text(value.get("marvinSessionId")).is_some(),
                session,
                auth_mode,
                model,
                cost_kind,
                lists_models: list.is_some_and(|l| !l.is_empty()),
                models,
            }
        });
        Self {
            text: out.into_boxed_str(),
            row,
        }
    }

    pub fn value(&self) -> Value {
        // INFALLIBLE: written from a `Value` above.
        json::parse(&self.text).unwrap_or_default()
    }
}

/// The whole file. Cloning it shares the entries.
#[derive(Clone)]
pub struct Ledger {
    /// The top-level object; `entries` holds only its place.
    top: Map<String, Value>,
    entries: Vec<Arc<Entry>>,
    names: Arc<std::sync::Mutex<Names>>,
}

impl Default for Ledger {
    /// What a missing file reads as: `{"entries": []}`.
    fn default() -> Self {
        Self {
            top: Map::from_iter([("entries".to_string(), Value::Null)]),
            entries: Vec::new(),
            names: Arc::default(),
        }
    }
}

/// Why a document is not a ledger.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Damaged;

impl Ledger {
    pub fn entries(&self) -> &[Arc<Entry>] {
        &self.entries
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.top.get(key)
    }

    pub(super) fn set(&mut self, key: &str, value: Value) {
        self.top.insert(key.into(), value);
    }

    pub(super) fn push(&mut self, entry: &Value) {
        let mut names = self
            .names
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let entry = Arc::new(Entry::new(entry, &mut names));
        drop(names);
        self.entries.push(entry);
    }

    /// The whole file as a tree, for a reader that wants one.
    pub fn to_value(&self) -> Value {
        let mut top = self.top.clone();
        let entries = self.entries.iter().map(|e| e.value()).collect();
        top.insert("entries".into(), Value::Array(entries));
        Value::Object(top)
    }

    pub(super) fn parse(raw: &str) -> Result<Self, Damaged> {
        match Self::parse_in_place(raw) {
            Some(ledger) => Ok(ledger),
            // Anything unusual is read as a whole tree.
            None => Self::from_tree(json::parse(raw).ok_or(Damaged)?),
        }
    }

    fn from_tree(tree: Value) -> Result<Self, Damaged> {
        let Value::Object(mut top) = tree else {
            return Err(Damaged);
        };
        let mut ledger = Self::default();
        match top.get_mut("entries").map(Value::take) {
            Some(Value::Array(list)) => list.iter().for_each(|e| ledger.push(e)),
            Some(Value::Null) | None => {}
            // Data where the ledger should be is never written over.
            Some(_) => return Err(Damaged),
        }
        top.insert("entries".into(), Value::Null);
        ledger.top = top;
        Ok(ledger)
    }

    /// Entry by entry, so that no tree of the whole file is ever built.
    fn parse_in_place(raw: &str) -> Option<Self> {
        let Top(fields, list) = serde_json::from_str(raw).ok()?;
        let mut top = Map::new();
        for (key, value) in fields {
            let value = match value {
                Some(raw) => json::parse(raw.get())?,
                None => Value::Null,
            };
            top.insert(key, value);
        }
        if !top.contains_key("entries") {
            top.insert("entries".into(), Value::Null);
        }
        // Reading the entries is the slow part of the first watch.
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
        let chunk = list.len().div_ceil(workers).max(1);
        let entries = std::thread::scope(|scope| {
            let parts: Vec<_> = list
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        let mut names = Names::default();
                        part.iter()
                            .map(|raw| {
                                Some(Arc::new(Entry::new(&json::parse(raw.get())?, &mut names)))
                            })
                            .collect::<Option<Vec<_>>>()
                    })
                })
                .collect();
            parts
                .into_iter()
                .map(|p| p.join().ok().flatten())
                .collect::<Option<Vec<_>>>()
        })?;
        Some(Self {
            top,
            entries: entries.into_iter().flatten().collect(),
            names: Arc::default(),
        })
    }

    /// `JSON.stringify(file, null, 2)`, a piece at a time.
    pub(super) fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(b"{")?;
        let mut piece = String::new();
        for (i, (key, value)) in json::ordered(&self.top).into_iter().enumerate() {
            piece.clear();
            if i > 0 {
                piece.push(',');
            }
            piece.push_str("\n  ");
            json::stringify_pretty_at(&mut piece, &Value::from(key.as_str()), 0);
            piece.push_str(": ");
            if key == "entries" {
                out.write_all(piece.as_bytes())?;
                out.write_all(b"[")?;
                for (n, entry) in self.entries.iter().enumerate() {
                    out.write_all(if n > 0 { b",\n    " } else { b"\n    " })?;
                    out.write_all(entry.text.as_bytes())?;
                }
                out.write_all(if self.entries.is_empty() {
                    b"]"
                } else {
                    b"\n  ]"
                })?;
            } else {
                json::stringify_pretty_at(&mut piece, value, 1);
                out.write_all(piece.as_bytes())?;
            }
        }
        out.write_all(b"\n}")
    }
}

/// The top-level fields in file order, each still as written, and the elements
/// of `entries`, whose own field holds only its place. One pass over the file.
struct Top<'a>(Vec<(String, Option<&'a RawValue>)>, Vec<&'a RawValue>);

impl<'de: 'a, 'a> Deserialize<'de> for Top<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields<'a>(std::marker::PhantomData<&'a ()>);
        impl<'de: 'a, 'a> Visitor<'de> for Fields<'a> {
            type Value = Top<'a>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let (mut fields, mut entries) = (Vec::new(), Vec::new());
                while let Some(key) = map.next_key::<String>()? {
                    let value = if key == "entries" {
                        entries = map
                            .next_value::<Option<Vec<&'a RawValue>>>()?
                            .unwrap_or_default();
                        None
                    } else {
                        Some(map.next_value::<&'a RawValue>()?)
                    };
                    fields.push((key, value));
                }
                Ok(Top(fields, entries))
            }
        }
        deserializer.deserialize_map(Fields(std::marker::PhantomData))
    }
}
