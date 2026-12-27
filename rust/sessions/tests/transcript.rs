//! `session-load-stream`, `session-summaries`, `session-tail`,
//! `transcript-surrogates` (the transcript half), `transcript-reads` (the
//! reads), `last-sdk-session-id` and `sdk-session-id-cache` `.test.ts`.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::fs;
use std::path::PathBuf;

use marvin_base::json;
use marvin_base::paths::DataDir;
use marvin_sessions::listing::{list_session_summaries, read_summary_cache, scan_session_summary};
use marvin_sessions::secrets::scrub_lone_surrogates;
use marvin_sessions::transcript::{
    Line, SDK_SESSION_ID_CACHE_MAX, SdkSessionIds, ToolCounts, append_session_turn, count_tool_use,
    for_each_line_from_end, load_session, load_session_tail, session_tool_counts,
};
use serde_json::{Value, json};

const P: &str = "proj";

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Self {
        Env {
            dir: tempfile::tempdir().unwrap(),
        }
    }
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn put(&self, id: &str, content: impl AsRef<[u8]>) -> PathBuf {
        let path = self
            .data()
            .sessions_dir(P)
            .unwrap()
            .join(format!("{id}.jsonl"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }
    fn append(&self, id: &str, turn: Value) {
        append_session_turn(&self.data(), P, id, &turn).unwrap();
    }
    fn load(&self, id: &str) -> Vec<Value> {
        load_session(&self.data(), P, id)
            .unwrap()
            .unwrap()
            .iter()
            .map(Line::value)
            .collect()
    }
}

fn values(lines: &[Line]) -> Vec<Value> {
    lines.iter().map(Line::value).collect()
}

fn user(message: &str) -> String {
    json!({"type": "turn.user", "at": "2026-01-01", "message": message}).to_string()
}

/// The whole-file loader the streaming one replaced.
fn old_load(env: &Env, id: &str) -> Vec<Value> {
    let raw = String::from_utf8_lossy(&fs::read(env.data().session_file(P, id).unwrap()).unwrap())
        .into_owned();
    raw.split('\n')
        .map(marvin_base::js::trim)
        .filter(|t| !t.is_empty())
        .filter_map(|t| json::parse(&scrub_lone_surrogates(t)))
        .collect()
}

#[test]
fn load_returns_the_same_turns_as_the_whole_file_loader() {
    let env = Env::new();
    let lines = [
        user("héllo ✓ 日本語"),
        String::new(),
        "{not json".into(),
        "   ".into(),
        json!({"type": "turn.assistant", "text": "x".repeat(3000)}).to_string(),
        format!("\u{feff}{}", user("bom")),
        user("last, no trailing newline"),
    ];
    env.put("mixed", lines.join("\n"));
    assert_eq!(env.load("mixed"), old_load(&env, "mixed"));
    assert_eq!(env.load("mixed").len(), 4);
    env.put("mixed-crlf", lines.join("\r\n") + "\n");
    assert_eq!(env.load("mixed-crlf"), old_load(&env, "mixed-crlf"));
}

#[test]
fn load_is_correct_across_chunk_boundaries() {
    let env = Env::new();
    let rows: Vec<String> = (0..6000)
        .map(|i| {
            json!({"type": "turn.user", "i": i, "message": format!("✓日{}", "é".repeat(i % 400))})
                .to_string()
        })
        .collect();
    env.put("big", rows.join("\n") + "\n");
    let got = env.load("big");
    assert_eq!(got.len(), 6000);
    assert_eq!(got, old_load(&env, "big"));
}

#[test]
fn load_of_a_missing_and_an_empty_session() {
    let env = Env::new();
    assert!(load_session(&env.data(), P, "nope").unwrap().is_none());
    env.put("empty", "");
    assert!(env.load("empty").is_empty());
}

#[test]
fn tool_counts_equal_a_count_over_the_whole_file() {
    let env = Env::new();
    let rows: Vec<String> = (0..4000)
        .map(|i| {
            let name = ["mcp__marvin-graph__graph_summary", "Read", "Bash"][i % 3];
            json!({"type": "tool", "name": name, "pad": "é".repeat(300)}).to_string()
        })
        .collect();
    let path = env.put("counts", rows.join("\n") + "\n");
    let whole = count_tool_use(&fs::read(path).unwrap());
    assert_eq!(
        session_tool_counts(&env.data(), P, "counts").unwrap(),
        whole
    );
    assert!(whole.graph_calls > 0);
}

fn transcript(env: &Env, id: &str, messages: &[String]) -> PathBuf {
    let mut lines = Vec::new();
    for message in messages {
        lines.push(user(message));
        lines.push(json!({"type": "cli.event", "event": {"type": "assistant"}}).to_string());
        lines.push(json!({"type": "turn.completed", "durationMs": 1}).to_string());
    }
    env.put(id, lines.join("\n") + "\n")
}

fn texts(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn summary_counts_user_turns_and_reads_the_first_message() {
    let env = Env::new();
    let path = transcript(
        &env,
        "s1",
        &texts(&["first question", "second question", "third"]),
    );
    let summary = scan_session_summary(&path).unwrap();
    assert_eq!(summary.turn_count.as_deref(), Some("3"));
    assert_eq!(
        summary.first_user_message.as_deref(),
        Some("\"first question\"")
    );
}

#[test]
fn summary_agrees_with_the_parsed_count() {
    let env = Env::new();
    let messages: Vec<String> = (0..25).map(|i| format!("question {i}")).collect();
    let path = transcript(&env, "s2", &messages);
    let parsed = env
        .load("s2")
        .iter()
        .filter(|t| t["type"] == "turn.user")
        .count();
    assert_eq!(
        scan_session_summary(&path).unwrap().turn_count,
        Some(parsed.to_string())
    );
}

#[test]
fn summary_truncates_the_preview_to_120() {
    let env = Env::new();
    let path = transcript(&env, "s3", &["x".repeat(500)]);
    let first = scan_session_summary(&path)
        .unwrap()
        .first_user_message
        .unwrap();
    assert_eq!(first.len(), 122);
}

#[test]
fn summary_of_an_unreadable_file_is_empty() {
    let env = Env::new();
    let summary = scan_session_summary(&env.dir.path().join("nope.jsonl")).unwrap();
    assert_eq!(summary.turn_count.as_deref(), Some("0"));
    assert_eq!(summary.first_user_message.as_deref(), Some("null"));
}

#[test]
fn summary_does_not_count_a_quoted_marker() {
    let env = Env::new();
    let quoted = json!({"type": "cli.event", "event": {"message": {"content": [{"text": "a record: {\"type\":\"turn.user\"}"}]}}});
    let path = env.put("s4", format!("{}\n{quoted}\n", user("the only real turn")));
    assert_eq!(
        scan_session_summary(&path).unwrap().turn_count.as_deref(),
        Some("1")
    );
}

fn listed(env: &Env) -> Vec<Value> {
    list_session_summaries(&env.data(), P)
        .unwrap()
        .iter()
        .map(|s| serde_json::from_str(&s.to_json()).unwrap())
        .collect()
}

#[test]
fn lists_every_session_newest_first() {
    let env = Env::new();
    transcript(&env, "old", &texts(&["older question"]));
    let new = transcript(&env, "new", &texts(&["newer question", "and another"]));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    fs::File::options()
        .append(true)
        .open(new)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let out = listed(&env);
    assert_eq!(out[0]["sessionId"], "new");
    assert_eq!(out[1]["sessionId"], "old");
    assert_eq!(out[0]["turnCount"], 2);
    assert_eq!(out[0]["firstUserMessage"], "newer question");
}

#[test]
fn writes_a_cache_and_serves_from_it() {
    let env = Env::new();
    transcript(&env, "s1", &texts(&["hello"]));
    let first = listed(&env);
    assert_eq!(read_summary_cache(&env.data(), P)["s1"]["turnCount"], 1);
    assert_eq!(listed(&env), first);
}

#[test]
fn recomputes_when_the_transcript_grows() {
    let env = Env::new();
    transcript(&env, "s1", &texts(&["one"]));
    assert_eq!(listed(&env)[0]["turnCount"], 1);
    transcript(&env, "s1", &texts(&["one", "two"]));
    assert_eq!(listed(&env)[0]["turnCount"], 2);
}

#[test]
fn drops_cache_entries_of_deleted_transcripts() {
    let env = Env::new();
    transcript(&env, "keep", &texts(&["a"]));
    let drop = transcript(&env, "drop", &texts(&["b"]));
    listed(&env);
    fs::remove_file(drop).unwrap();
    assert_eq!(listed(&env).len(), 1);
    let cache = read_summary_cache(&env.data(), P);
    assert_eq!(
        cache.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["keep"]
    );
}

#[test]
fn lists_nothing_for_a_project_with_no_sessions() {
    assert!(listed(&Env::new()).is_empty());
}

fn turn(i: u32) -> Value {
    json!({"type": "turn.user", "at": "2023-11-14T22:13:20.000Z", "message": format!("m{i}")})
}

fn seed(env: &Env, id: &str, n: u32) {
    for i in 0..n {
        env.append(id, turn(i));
    }
}

fn tail(env: &Env, id: &str, n: f64) -> marvin_sessions::transcript::Tail {
    load_session_tail(&env.data(), P, id, n).unwrap().unwrap()
}

#[test]
fn tail_is_the_whole_file_sliced() {
    let env = Env::new();
    seed(&env, "s", 500);
    let full = env.load("s");
    for n in [1, 2, 3, 199, 200, 499] {
        assert_eq!(
            values(&tail(&env, "s", f64::from(n)).turns),
            full[500 - n as usize..]
        );
    }
}

#[test]
fn tail_reports_the_total_and_whether_it_clipped() {
    let env = Env::new();
    seed(&env, "s", 40);
    for (n, truncated) in [(10.0, true), (40.0, false), (5000.0, false)] {
        let t = tail(&env, "s", n);
        assert_eq!((t.total_turns, t.truncated), (40, truncated));
    }
    assert_eq!(tail(&env, "s", 5000.0).turns.len(), 40);
}

#[test]
fn tail_of_one_turn() {
    let env = Env::new();
    seed(&env, "s", 1);
    let t = tail(&env, "s", 200.0);
    assert_eq!((t.turns.len(), t.total_turns, t.truncated), (1, 1, false));
}

#[test]
fn tail_counts_a_last_line_without_newline() {
    let env = Env::new();
    env.put("s", format!("{}\n{}", turn(1), turn(2)));
    let t = tail(&env, "s", 1.0);
    assert_eq!(t.total_turns, 2);
    assert_eq!(values(&t.turns), [turn(2)]);
}

#[test]
fn tail_skips_a_malformed_line() {
    let env = Env::new();
    env.put("s", format!("{}\nnot json at all\n{}\n", turn(1), turn(3)));
    let t = tail(&env, "s", 3.0);
    assert_eq!(values(&t.turns), env.load("s"));
    assert_eq!(t.total_turns, 3);
}

#[test]
fn tail_of_a_missing_session_is_nothing() {
    assert!(
        load_session_tail(&Env::new().data(), P, "nope", 10.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_confirm_decision_round_trips() {
    let env = Env::new();
    env.append(
        "s",
        json!({"type": "confirm.request", "payload": {"turnId": "t1", "toolUseId": "u1"}}),
    );
    env.append(
        "s",
        json!({"type": "confirm.decision", "turnId": "t1", "toolUseId": "u1", "decision": "allow"}),
    );
    let turns = env.load("s");
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[1]["decision"], "allow");
    assert_eq!(turns[1]["toolUseId"], "u1");
}

#[test]
fn a_denial_keeps_its_message() {
    let env = Env::new();
    env.append("s", json!({"type": "confirm.decision", "decision": "deny", "message": "not on the default branch"}));
    assert_eq!(env.load("s")[0]["message"], "not on the default branch");
}

fn tool_use(name: &str, input: Value) -> Value {
    json!({"type": "cli.event", "event": {"type": "assistant", "message": {"content": [{"type": "tool_use", "id": name, "name": name, "input": input}]}}})
}

#[test]
fn tool_use_counts_cover_the_whole_file() {
    let env = Env::new();
    for name in [
        "mcp__marvin-graph__graph_summary",
        "mcp__marvin-graph__graph_search",
        "Read",
        "Grep",
        "Glob",
    ] {
        env.append("s", tool_use(name, json!({})));
    }
    seed(&env, "s", 5);
    let t = tail(&env, "s", 2.0);
    assert_eq!(t.turns.len(), 2);
    let want = ToolCounts {
        graph_calls: 2,
        graph_summary_calls: 1,
        file_read_calls: 3,
    };
    assert_eq!(t.tool_counts, want);
    assert_eq!(session_tool_counts(&env.data(), P, "s").unwrap(), want);
}

#[test]
fn a_quoted_tool_name_is_not_a_call() {
    let env = Env::new();
    env.append("s", tool_use("Bash", json!({"command": "grep '\"name\":\"mcp__marvin-graph__graph_search\"'; echo '\"name\":\"Read\"'"})));
    assert_eq!(
        session_tool_counts(&env.data(), P, "s").unwrap(),
        ToolCounts::default()
    );
}

#[test]
fn scrub_replaces_lone_halves_only() {
    assert_eq!(
        scrub_lone_surrogates(r#"{"m":"a\ude4fb"}"#),
        r#"{"m":"a\ufffdb"}"#
    );
    assert_eq!(
        scrub_lone_surrogates(r#"{"m":"a\ud83eb"}"#),
        r#"{"m":"a\ufffdb"}"#
    );
    let pair = json!({"m": "\u{1fa4f}"}).to_string();
    assert_eq!(scrub_lone_surrogates(&pair), pair);
    let literal = json!({"m": "\\ude4f"}).to_string();
    assert_eq!(scrub_lone_surrogates(&literal), literal);
}

// `appendSessionTurn` of a lone surrogate: a Rust string cannot hold one, so
// the turn engine cannot hand one over. The read side is below.

#[test]
fn load_heals_a_transcript_that_carries_a_lone_surrogate() {
    let env = Env::new();
    env.put(
        "s",
        "{\"type\":\"turn.user\",\"message\":\"half \\ude4f here\"}\n",
    );
    assert_eq!(env.load("s")[0]["message"], "half \u{fffd} here");
}

fn lines_from_end(path: &std::path::Path) -> Vec<String> {
    let mut seen = Vec::new();
    for_each_line_from_end(path, |l| {
        if !l.is_empty() {
            seen.push(l.to_string());
        }
        false
    })
    .unwrap();
    seen
}

fn filler() -> String {
    json!({"type": "confirm.decision", "pad": "șț€".repeat(20_000)}).to_string()
}

#[test]
fn every_line_newest_first_across_chunks() {
    let env = Env::new();
    let mut lines = vec!["first".to_string(), format!("long {}", "ă".repeat(700_000))];
    lines.extend((0..30).map(|_| filler()));
    lines.push("last".into());
    for end in ["\n", ""] {
        let path = env.put("lines", lines.join("\n") + end);
        let mut reversed = lines.clone();
        reversed.reverse();
        assert_eq!(lines_from_end(&path), reversed);
    }
}

#[test]
fn reading_stops_when_the_reader_is_done() {
    let env = Env::new();
    let path = env.put("stop", "a\nb\nc\n");
    let mut seen = Vec::new();
    for_each_line_from_end(&path, |l| {
        if !l.is_empty() {
            seen.push(l.to_string());
        }
        l == "b"
    })
    .unwrap();
    assert_eq!(seen, ["c", "b"]);
}

fn completed(id: Value) -> String {
    json!({"type": "turn.completed", "sessionId": id}).to_string()
}

fn event(id: &str) -> String {
    json!({"type": "cli.event", "event": {"type": "system", "session_id": id}}).to_string()
}

fn last_of(env: &Env, id: &str) -> Value {
    SdkSessionIds::default().last(&env.data(), P, id).unwrap()
}

#[test]
fn the_newest_resume_id_however_far_up() {
    let env = Env::new();
    let mut lines = vec![completed("sdk-old".into()), event("sdk-new")];
    lines.extend((0..30).map(|_| filler()));
    env.put("deep", lines.join("\n") + "\n");
    assert_eq!(last_of(&env, "deep"), "sdk-new");
    env.put("none", user("hi") + "\n");
    assert_eq!(last_of(&env, "none"), Value::Null);
    assert_eq!(last_of(&env, "absent"), Value::Null);
}

#[test]
fn the_id_of_the_most_recent_completed_turn() {
    let env = Env::new();
    let lines = [
        event("sdk-old"),
        completed("sdk-old".into()),
        event("sdk-new"),
        completed("sdk-new".into()),
    ];
    env.put("s", lines.join("\n") + "\n");
    assert_eq!(last_of(&env, "s"), "sdk-new");
}

#[test]
fn the_id_of_a_turn_killed_before_it_completed() {
    let env = Env::new();
    let lines = [
        event("sdk-finished"),
        completed("sdk-finished".into()),
        user("hotfix it"),
        event("sdk-killed"),
        event("sdk-killed"),
    ];
    env.put("s", lines.join("\n") + "\n");
    assert_eq!(last_of(&env, "s"), "sdk-killed");
}

#[test]
fn a_completed_turn_with_no_id_is_passed_over() {
    let env = Env::new();
    let lines = [
        event("sdk-real"),
        completed("sdk-real".into()),
        completed(Value::Null),
    ];
    env.put("s", lines.join("\n") + "\n");
    assert_eq!(last_of(&env, "s"), "sdk-real");
}

#[test]
fn an_event_with_no_usable_id_is_ignored() {
    let env = Env::new();
    let mut lines = vec![event("sdk-real"), completed("sdk-real".into()), event("")];
    for event in [
        json!({"type": "system"}),
        json!({"session_id": 42}),
        Value::Null,
    ] {
        lines.push(json!({"type": "cli.event", "event": event}).to_string());
    }
    env.put("s", lines.join("\n") + "\n");
    assert_eq!(last_of(&env, "s"), "sdk-real");
}

#[test]
fn a_malformed_line_is_survived() {
    let env = Env::new();
    env.put("s", format!("{}\n{{ not json\n\n", event("sdk-real")));
    assert_eq!(last_of(&env, "s"), "sdk-real");
}

#[test]
fn the_id_cache_stays_within_its_cap() {
    let mut ids = SdkSessionIds::default();
    for i in 0..SDK_SESSION_ID_CACHE_MAX * 3 {
        ids.remember(P, &format!("s-{i}"), &format!("sdk-{i}"));
    }
    assert!(ids.len() <= SDK_SESSION_ID_CACHE_MAX);
}

#[test]
fn the_id_cache_evicts_the_least_recently_used() {
    let env = Env::new();
    let data = env.data();
    let mut ids = SdkSessionIds::default();
    for i in 0..SDK_SESSION_ID_CACHE_MAX {
        ids.remember(P, &format!("s-{i}"), &format!("sdk-{i}"));
    }
    assert_eq!(ids.last(&data, P, "s-0").unwrap(), "sdk-0");
    ids.remember(P, "s-new", "sdk-new");
    assert_eq!(ids.last(&data, P, "s-0").unwrap(), "sdk-0");
    assert_eq!(ids.last(&data, P, "s-1").unwrap(), Value::Null);
    assert_eq!(ids.last(&data, P, "s-new").unwrap(), "sdk-new");
}

#[test]
fn an_unknown_session_has_no_resume_id() {
    assert_eq!(last_of(&Env::new(), "nope"), Value::Null);
}

/// A turn appends while the readers run: no reader fails on the half line, and
/// a finished line is never lost.
#[test]
fn a_transcript_that_is_growing_reads_at_every_moment() {
    use std::io::Write;

    let env = Env::new();
    let path = env.put("s1", format!("{}\n", user("first")));
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
            for i in 0..200 {
                let line = format!("{}\n", user(&format!("é🚀 {i} {}", "x".repeat(i * 7))));
                for piece in line.into_bytes().chunks(97) {
                    file.write_all(piece).unwrap();
                }
            }
        });
        let mut seen = 0;
        while !writer.is_finished() {
            let turns = load_session(&env.data(), P, "s1").unwrap().unwrap().len();
            assert!(turns >= seen);
            seen = turns;
            load_session_tail(&env.data(), P, "s1", 5.0)
                .unwrap()
                .unwrap();
            let rows = list_session_summaries(&env.data(), P).unwrap();
            assert_eq!(rows.len(), 1);
        }
    });
    assert_eq!(env.load("s1").len(), 201);
    assert!(
        list_session_summaries(&env.data(), P).unwrap()[0]
            .to_json()
            .contains("\"turnCount\":201")
    );
}
