//! The session functions against what the SDK answered for the same files
//! (`tools/session-diff.mjs --golden` wrote `fixtures/session-answers.json`).
//! Ids and times that are new in a fork are replaced on both sides.

mod common;

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use marvin_claude::{ForkOptions, ListOptions, SessionPlace, fork_session, get_session_messages};
use serde_json::{Value, json};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn place(config: &Path) -> SessionPlace {
    SessionPlace {
        config_dir: Some(config.to_owned()),
        dir: None,
    }
}

fn rows(path: &Path) -> Vec<Value> {
    common::json_lines(path)
}

fn replace(v: &mut Value, old: &HashMap<String, String>) {
    match v {
        Value::String(s) => {
            if let Some(new) = old.get(s.as_str()) {
                s.clone_from(new);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| replace(x, old)),
        Value::Object(o) => o.values_mut().for_each(|x| replace(x, old)),
        _ => {}
    }
}

/// The same replacements `session-diff.mjs` makes.
fn normal(mut rows: Vec<Value>, session: &str) -> Vec<Value> {
    let mut old = HashMap::from([(session.to_owned(), "NEW".to_owned())]);
    for r in &rows {
        if let (Some(uuid), Some(from)) =
            (r["uuid"].as_str(), r["forkedFrom"]["messageUuid"].as_str())
        {
            old.insert(uuid.to_owned(), format!("new:{from}"));
        }
    }
    let last = rows.iter().rposition(|r| r.get("forkedFrom").is_some());
    for (i, r) in rows.iter_mut().enumerate() {
        let copied = r.get("forkedFrom").is_some();
        if !copied && r.get("uuid").is_some() {
            r["uuid"] = "ID".into();
        }
        if r.get("timestamp").is_some() && (!copied || Some(i) == last) {
            r["timestamp"] = "NOW".into();
        }
        replace(r, &old);
    }
    rows
}

#[test]
fn lists_and_forks_like_the_sdk() {
    let tmp = common::TempDir::new("sessions");
    let folder = tmp.path().join("projects/-tmp-x");
    std::fs::create_dir_all(&folder).expect("folder");
    for file in std::fs::read_dir(fixtures().join("session-files")).expect("cases") {
        let file = file.expect("case").path();
        std::fs::copy(&file, folder.join(file.file_name().expect("name"))).expect("copy");
    }
    let answers: Value = serde_json::from_slice(
        &std::fs::read(fixtures().join("session-answers.json")).expect("answers"),
    )
    .expect("JSON");
    let (mut lists, mut forks) = (0, 0);
    for (session, expected) in answers.as_object().expect("by session") {
        for case in expected["list"].as_array().expect("lists") {
            let o = &case["options"];
            let options = ListOptions {
                place: place(tmp.path()),
                limit: o["limit"].as_u64().and_then(|n| n.try_into().ok()),
                offset: o["offset"]
                    .as_u64()
                    .unwrap_or(0)
                    .try_into()
                    .expect("offset"),
                include_system_messages: o["includeSystemMessages"] == true,
            };
            let got = Value::from(get_session_messages(session, &options));
            assert_eq!(got, case["result"], "list {session} {o}");
            lists += 1;
        }
        for case in expected["fork"].as_array().expect("forks") {
            let o = &case["options"];
            let options = ForkOptions {
                place: place(tmp.path()),
                up_to_message_id: o["upToMessageId"].as_str().map(str::to_owned),
                title: o["title"].as_str().map(str::to_owned),
            };
            let got = match fork_session(session, &options) {
                Err(e) => json!({"error": e.to_string()}),
                Ok(id) => {
                    let path = folder.join(format!("{id}.jsonl"));
                    let mode = path.metadata().expect("file").permissions().mode();
                    assert_eq!(mode & 0o777, 0o600);
                    let mut written = normal(rows(&path), &id);
                    std::fs::remove_file(path).expect("remove");
                    if o.get("title").is_some() {
                        written.drain(..written.len() - 1);
                    }
                    json!({"rows": written})
                }
            };
            assert_eq!(got, case["result"], "fork {session} {o}");
            forks += 1;
        }
    }
    assert!(lists >= 150 && forks >= 400, "{lists} {forks}");
}

#[test]
fn a_session_over_50_mb_and_the_folder_of_a_working_directory() {
    let tmp = common::TempDir::new("big");
    let work = tmp.path().join("work.dir");
    std::fs::create_dir_all(&work).expect("work");
    let name: String = std::fs::canonicalize(&work)
        .expect("real path")
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let folder = tmp.path().join("projects").join(name);
    std::fs::create_dir_all(&folder).expect("folder");
    let session = "11111111-1111-4111-8111-000000000015";
    let uuid = |n: usize| format!("00000000-0000-4000-8000-{n:012}");
    let pad = "y".repeat(200_000);
    let mut file = std::io::BufWriter::new(
        std::fs::File::create(folder.join(format!("{session}.jsonl"))).expect("file"),
    );
    for n in 1..=281 {
        let kind = if n % 2 == 0 { "assistant" } else { "user" };
        let parent = (n > 1).then(|| uuid(n - 1));
        let row = json!({"type": kind, "uuid": uuid(n), "parentUuid": parent, "sessionId": session,
                         "message": {"role": kind, "content": [{"type": "text", "text": pad}]}});
        writeln!(file, "{row}").expect("row");
    }
    file.flush().expect("flush");
    drop(file);

    let place = SessionPlace {
        config_dir: Some(tmp.path().to_owned()),
        dir: Some(work),
    };
    let listed = get_session_messages(
        session,
        &ListOptions {
            place: place.clone(),
            ..ListOptions::default()
        },
    );
    assert_eq!(listed.len(), 281);
    let fork = fork_session(
        session,
        &ForkOptions {
            place: place.clone(),
            up_to_message_id: Some(uuid(3)),
            ..ForkOptions::default()
        },
    )
    .expect("fork");
    let written = rows(&folder.join(format!("{fork}.jsonl")));
    assert_eq!(
        written
            .iter()
            .filter(|r| r.get("forkedFrom").is_some())
            .count(),
        3
    );
    let elsewhere = SessionPlace {
        dir: Some(tmp.path().to_owned()),
        ..place
    };
    assert_eq!(
        fork_session(
            session,
            &ForkOptions {
                place: elsewhere,
                ..ForkOptions::default()
            }
        )
        .map_err(|e| e.to_string()),
        Err(format!("Session {session} not found"))
    );
}
