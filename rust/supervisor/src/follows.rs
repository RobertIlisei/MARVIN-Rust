//! `supervisor-follows.ts`: the tabs the supervisor reports on because the
//! user asked. A follow adds no authority and no wakes.

use marvin_base::{js, json};
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::util::{append_line, lock, str_of};

pub const FOLLOW_UNTIL: [&str; 2] = ["scope-met", "merge-ready"];
const FOLLOW_ENDS: [&str; 7] = [
    "scope-met",
    "merge-settled",
    "merge-dismissed",
    "closed",
    "unfollow",
    "user",
    "external",
];
pub const MAX_OPEN_FOLLOWS: usize = 5;
pub const REQUEST_WINDOW_MS: i64 = 24 * 60 * 60_000;
const MAX_LINE_CHARS: usize = 4_096;

fn id_shaped(text: &str, extra: &str, max: usize) -> bool {
    let b = text.as_bytes();
    (1..=max).contains(&b.len())
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || extra.as_bytes().contains(c))
}

/// A line of the file, or nothing when any part of it is not as written.
pub fn parse_follow_line(line: &str) -> Option<Value> {
    if js::len(line) > MAX_LINE_CHARS {
        return None;
    }
    let raw = json::parse(line)?;
    let f = raw.get("follow")?.as_object()?;
    let text = |key: &str| f.get(key).and_then(Value::as_str);
    let time =
        |key: &str| text(key).is_some_and(|t| js::len(t) <= 40 && js::date_parse(t).is_some());
    let ok_id = |key: &str| text(key).is_some_and(|v| id_shaped(v, "._-", 100));
    if !ok_id("id") || !ok_id("requestId") {
        return None;
    }
    if !text("sessionId").is_some_and(|v| id_shaped(v, "._:-", 200)) {
        return None;
    }
    if !text("until").is_some_and(|u| FOLLOW_UNTIL.contains(&u)) {
        return None;
    }
    let ended = match text("state")? {
        "open" => false,
        "ended" => true,
        _ => return None,
    };
    let revision = f.get("revision").and_then(Value::as_f64)?;
    if revision.fract() != 0.0 || revision < 1.0 || !time("createdAt") {
        return None;
    }
    let null = |key: &str| f.get(key) == Some(&Value::Null);
    let as_written = if ended {
        time("endedAt") && text("endedBy").is_some_and(|e| FOLLOW_ENDS.contains(&e))
    } else {
        null("endedAt") && null("endedBy")
    };
    if !as_written {
        return None;
    }
    let mut out = Map::new();
    for key in [
        "id",
        "revision",
        "createdAt",
        "sessionId",
        "until",
        "requestId",
        "state",
        "endedAt",
        "endedBy",
    ] {
        out.insert(key.into(), f.get(key)?.clone());
    }
    Some(Value::Object(out))
}

/// What `open_follow` did.
pub enum Opened {
    Follow {
        follow: Value,
        created: bool,
    },
    /// The project has all it may; these are they.
    Cap(Vec<Value>),
}

impl Supervisor {
    fn read_follows(&self, project: &str) -> Vec<Value> {
        let Some(path) = self.dir(project).map(|d| d.join("follows.jsonl")) else {
            return Vec::new();
        };
        let mut all: Map<String, Value> = Map::new();
        for line in marvin_base::fsx::read_text(&path)
            .unwrap_or_default()
            .split('\n')
            .filter(|l| !js::trim(l).is_empty())
        {
            if let Some(f) = parse_follow_line(line) {
                all.insert(str_of(&f, "id").to_string(), f);
            }
        }
        all.into_iter().map(|(_, f)| f).collect()
    }

    pub fn list_follows(
        &self,
        project: &str,
        state: Option<&str>,
        session: Option<&str>,
    ) -> Vec<Value> {
        let mut all: Vec<Value> = self
            .read_follows(project)
            .into_iter()
            .filter(|f| state.is_none_or(|s| f["state"] == s))
            .filter(|f| session.is_none_or(|s| f["sessionId"] == s))
            .collect();
        all.sort_by(|a, b| {
            js::locale_compare(str_of(a, "createdAt"), str_of(b, "createdAt"))
                .then_with(|| js::locale_compare(str_of(a, "id"), str_of(b, "id")))
        });
        all
    }

    pub fn get_follow(&self, project: &str, id: &str) -> Option<Value> {
        self.read_follows(project)
            .into_iter()
            .find(|f| f["id"] == id)
    }

    fn write_follow(&self, project: &str, record: Value) -> Result<Value, String> {
        let dir = self.ensure_dir(project)?;
        append_line(
            &dir.join("follows.jsonl"),
            &json!({"at": self.now_iso(), "follow": record}),
        )?;
        self.announce(
            "supervisor.follow",
            json!({"projectId": project, "id": record["id"],
                   "sessionId": record["sessionId"], "state": record["state"]}),
        );
        Ok(record)
    }

    pub fn open_follow(
        &self,
        project: &str,
        session: &str,
        until: &str,
        request: &str,
    ) -> Result<Opened, String> {
        let _held = lock(&self.follow_file);
        let open = self.list_follows(project, Some("open"), None);
        if let Some(mut same) = open.iter().find(|f| f["sessionId"] == session).cloned() {
            if same["until"] != until || same["requestId"] != request {
                same["until"] = until.into();
                same["requestId"] = request.into();
                same["revision"] = (same["revision"].as_u64().unwrap_or(0) + 1).into();
                same = self.write_follow(project, same)?;
            }
            return Ok(Opened::Follow {
                follow: same,
                created: false,
            });
        }
        if open.len() >= MAX_OPEN_FOLLOWS {
            return Ok(Opened::Cap(open));
        }
        let record = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "revision": 1,
            "createdAt": self.now_iso(),
            "sessionId": session,
            "until": until,
            "requestId": request,
            "state": "open",
            "endedAt": null,
            "endedBy": null,
        });
        Ok(Opened::Follow {
            follow: self.write_follow(project, record)?,
            created: true,
        })
    }

    pub fn end_follow(&self, project: &str, id: &str, ended_by: &str) -> Option<Value> {
        let _held = lock(&self.follow_file);
        let mut f = self
            .get_follow(project, id)
            .filter(|f| f["state"] == "open")?;
        f["state"] = "ended".into();
        f["endedAt"] = self.now_iso().into();
        f["endedBy"] = ended_by.into();
        f["revision"] = (f["revision"].as_u64().unwrap_or(0) + 1).into();
        self.write_follow(project, f).ok()
    }

    pub fn end_follows(
        &self,
        project: &str,
        pick: impl Fn(&Value) -> bool,
        ended_by: &str,
    ) -> usize {
        self.list_follows(project, Some("open"), None)
            .iter()
            .filter(|f| pick(f))
            .filter_map(|f| self.end_follow(project, str_of(f, "id"), ended_by))
            .count()
    }
}
