//! `skill-brief.test.ts` and `skills-first-line-and-fresh.test.ts`: reading a
//! brief's skills, recording them at a tab's first turn, and the reminder. The
//! readers and close facts not here are in `marvin-settings`, the gates and the
//! edit clock in `marvin-hooks`.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::paths::DataDir;
use marvin_runner::Surroundings;
use marvin_runner::brief::{self, SkillsBrief};
use marvin_runner::design::Design;
use marvin_runner::parts::{Hooks, TurnStart};
use marvin_sessions::meta::read_session_meta;
use marvin_sessions::transcript::append_session_turn;
use marvin_settings::{Cache, Ctx, NoHttp, SystemKeychain, slash};
use serde_json::{Value, json};
use tempfile::TempDir;

struct Around {
    data: PathBuf,
    home: PathBuf,
}

impl Surroundings for Around {
    fn with(&self, work: &mut dyn FnMut(&Ctx<'_>)) {
        let keychain = SystemKeychain {
            search_path: String::new(),
        };
        let (cache, env) = (Cache::default(), HashMap::new());
        work(&Ctx {
            data_dir: &self.data,
            home: &self.home,
            cwd: &self.home,
            env: &env,
            macos: false,
            keychain: &keychain,
            http: &NoHttp,
            cache: &cache,
        });
    }
}

struct World {
    _temp: TempDir,
    around: Arc<Around>,
    data: DataDir,
    work: PathBuf,
}

impl World {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let (data, home, work) = (root.join("data"), root.join("home"), root.join("work"));
        for dir in [&data, &home, &work.join(".marvin")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        Self {
            around: Arc::new(Around {
                data: data.clone(),
                home,
            }),
            data: DataDir(data),
            work,
            _temp: temp,
        }
    }

    fn settings(&self, text: &str) {
        std::fs::write(self.work.join(".marvin/skills.json"), text).unwrap();
    }

    fn meta_file(&self, session: &str) -> PathBuf {
        let file = self.data.session_file("p", session).unwrap();
        file.with_extension("meta.json")
    }

    fn session(&self, session: &str, extra: Value) {
        let mut meta = json!({"version": 1, "projectId": "p", "marvinSessionId": session,
            "workDir": self.work, "tree": {"mode": "shared"}, "posture": {}});
        for (k, v) in extra.as_object().unwrap() {
            meta[k] = v.clone();
        }
        let file = self.meta_file(session);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, meta.to_string()).unwrap();
    }

    fn said(&self, session: &str, message: &str) {
        let turn = json!({"type": "turn.user", "message": message});
        append_session_turn(&self.data, "p", session, &turn).unwrap();
    }

    fn meta(&self, session: &str) -> Value {
        Value::Object(
            read_session_meta(&self.data, "p", session)
                .unwrap()
                .unwrap(),
        )
    }

    /// The start of a turn with `message`, as the runner starts it.
    fn turn(&self, session: &str, message: &str) -> Arc<dyn marvin_runner::parts::TurnRules> {
        let work = self.work.display().to_string();
        Design::new(self.data.clone(), self.around.clone()).turn(&TurnStart {
            project: "p".into(),
            session: session.into(),
            turn: "t".into(),
            message: message.into(),
            cwd: work.clone(),
            work_dir: work,
            mode: "agent".into(),
            model: "claude-opus-5".into(),
            advisor_model: String::new(),
            resume: None,
            oriented_earlier: false,
        })
    }

    /// A tab whose first message is `message`; what was recorded.
    fn seeded(&self, session: &str, message: &str) -> Value {
        self.session(session, json!({}));
        self.said(session, message);
        self.turn(session, message);
        self.meta(session)["skills"].clone()
    }

    fn facts(&self, session: &str) -> Option<brief_facts::CloseFacts> {
        let mut out = None;
        self.around.with(&mut |ctx| {
            let metas = Metas(&self.data);
            out = brief_facts::close_facts(ctx, &metas, "p", session, &self.work);
        });
        out
    }
}

use marvin_settings::brief as brief_facts;

struct Metas<'a>(&'a DataDir);

impl brief_facts::Sessions for Metas<'_> {
    fn read_meta(&self, project: &str, session: &str) -> Option<Value> {
        read_session_meta(self.0, project, session)
            .ok()
            .flatten()
            .map(Value::Object)
    }

    fn update_meta(&self, _: &str, _: &str, _: Value) -> bool {
        false
    }
}

fn read(message: &str) -> Option<SkillsBrief> {
    brief::parse(message)
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

fn required(message: &str) -> Option<Vec<String>> {
    read(message).map(|b| b.required)
}

fn first(message: &str) -> Vec<String> {
    read(message).unwrap().first
}

fn many(note: &str) -> String {
    let all: Vec<String> = (0..60).map(|i| format!("`s{i}`{note}")).collect();
    format!("Skills: {}", all.join(", "))
}

#[test]
fn a_real_brief_line_without_its_notes_and_full_stop() {
    let message = "Do the thing.\n\nSkills: `security-audit` (the complete workflow), `pr-review`, `ponytail` (full), `ponytail-review`.\n\nDone when: x";
    assert_eq!(
        required(message).unwrap(),
        names(&["security-audit", "pr-review", "ponytail", "ponytail-review"])
    );
}

#[test]
fn the_bold_label_a_list_marker_and_a_heading_with_a_list() {
    assert_eq!(
        required("**Skills:** `test-driven-development`, `webapp-testing` (audit only)").unwrap(),
        names(&["test-driven-development", "webapp-testing"])
    );
    assert_eq!(
        required("- **Skills**: `a-skill`").unwrap(),
        names(&["a-skill"])
    );
    let message = "Brief\n\n## Skills\n\n- `ponytail` (full)\n- `ux-review-toolkit:ux-review`\n* `systematic-debugging`\n\n## Steps\n1. a\n";
    assert_eq!(
        required(message).unwrap(),
        names(&["ponytail", "ux-review", "systematic-debugging"])
    );
}

#[test]
fn a_note_is_ignored_and_names_are_counted_once_and_bounded() {
    assert_eq!(
        required("Skills: `Ponytail` (full, see `docs/x.md`), `ponytail:ponytail`").unwrap(),
        names(&["ponytail"])
    );
    assert_eq!(required(&many("")).unwrap().len(), 20);
    assert_eq!(
        required(&format!("Skills: `{}`, `ok`", "x".repeat(200))).unwrap(),
        names(&["ok"])
    );
}

#[test]
fn no_list_is_no_brief() {
    for message in [
        "just a task",
        "Skills: none",
        "Skills: whatever is needed",
        "## Skills\n\nUse your judgement.\n\n## Steps\n- `x`",
        "I have skills: `not-a-label` in the middle of a sentence",
        "Skills first: none",
    ] {
        assert_eq!(read(message), None, "{message}");
    }
}

#[test]
fn a_waiver_is_a_line_with_a_reason() {
    let text = "done.\n\nSkill not used: ponytail — the change is a one-line config edit\n- Skill not used: `webapp-testing` - no UI changed\n**Skill not used:** pr-review: docs only\nSkill not used: nothing";
    let waived: HashMap<String, String> = marvin_hooks::parse_skill_waivers(text)
        .into_iter()
        .collect();
    let mut who: Vec<&str> = waived.keys().map(String::as_str).collect();
    who.sort_unstable();
    assert_eq!(who, ["ponytail", "pr-review", "webapp-testing"]);
    assert_eq!(waived["ponytail"], "the change is a one-line config edit");
    for bare in ["Skill not used: ponytail —", "Skill not used: ponytail"] {
        assert!(marvin_hooks::parse_skill_waivers(bare).is_empty(), "{bare}");
    }
}

#[test]
fn only_the_skill_marked_first_is_a_start_skill() {
    let message = "Skills: `ponytail` (full, first), `ponytail-review`, `pr-review`, `test-driven-development`.";
    assert_eq!(first(message), names(&["ponytail"]));
    assert_eq!(
        required(message).unwrap(),
        names(&[
            "ponytail",
            "ponytail-review",
            "pr-review",
            "test-driven-development"
        ])
    );
    assert_eq!(
        first("Skills: `a` (first), `b` (first, full), `c` (full, first), `d` (full)"),
        names(&["a", "b", "c"])
    );
    let listed = read("## Skills\n\n- `a` (full, first)\n- `b`\n").unwrap();
    assert_eq!(
        (listed.required, listed.first),
        (names(&["a", "b"]), names(&["a"]))
    );
}

#[test]
fn first_inside_another_word_or_on_another_skill_does_not_mark() {
    assert_eq!(
        first("Skills: `a` (firstly), `b` (first), `d`"),
        names(&["b"])
    );
    assert_eq!(first("Skills: `a` (see `c` first), `d`"), names(&["a"]));
    assert_eq!(first("Skills: `a`, `b`"), names(&[]));
}

#[test]
fn a_skills_first_line_names_them_too() {
    let both = read("Skills first: `x`, `y`\nSkills: `y`, `z`").unwrap();
    assert_eq!(
        (both.required, both.first),
        (names(&["x", "y", "z"]), names(&["x", "y"]))
    );
    assert_eq!(first("**Skills first:** `x` (full)"), names(&["x"]));
    assert_eq!(first("- **Skills first**: `q`"), names(&["q"]));
    let once = read("Skills: `Ponytail:ponytail` (first), `ponytail` (first)").unwrap();
    assert_eq!(
        (once.required, once.first),
        (names(&["ponytail"]), names(&["ponytail"]))
    );
    let bounded = read(&many(" (first)")).unwrap();
    assert_eq!((bounded.required.len(), bounded.first.len()), (20, 20));
}

const BARE: &str = "Do the screen.\n\nSkills: `ponytail`, `sample-design-system`, `impeccable`, `unslop`, `ux-review`, `ux-laws-auditor`, `apple-design`, `frontend-design`, `pr-review`\nSkills first: ponytail, sample-design-system, impeccable, unslop, ux-review, ux-laws-auditor, apple-design, frontend-design\n(27.11 owner: every UI tab runs these before the first edit.)\n\nSteps: ...";
const BARE_FIRST: [&str; 8] = [
    "ponytail",
    "sample-design-system",
    "impeccable",
    "unslop",
    "ux-review",
    "ux-laws-auditor",
    "apple-design",
    "frontend-design",
];

#[test]
fn bare_names_on_a_skills_first_line() {
    assert_eq!(first(BARE), names(&BARE_FIRST));
    assert!(required(BARE).unwrap().contains(&"pr-review".to_string()));
    let other = read("Skills: `ponytail`\nSkills first: ponytail, stranger\n").unwrap();
    assert_eq!(
        (other.required, other.first),
        (names(&["ponytail"]), names(&["ponytail"]))
    );
    assert_eq!(
        first("Skills: `ponytail`\nSkills first: whatever is needed, then the rest\n"),
        names(&[])
    );
}

#[test]
fn the_first_turn_records_the_list_once() {
    let w = World::new();
    let message = "Skills: `ponytail`, `pr-review`\n\nDo it.";
    let skills = w.seeded("s1", message);
    assert_eq!(skills["required"], json!(["ponytail", "pr-review"]));
    assert!(skills["seededAt"].is_string());
    // A later brief changes nothing.
    w.said("s1", "Skills: `other`");
    w.turn("s1", "Skills: `other`");
    assert_eq!(w.meta("s1")["skills"], skills);
    // Nor does a message that is not the first.
    w.session("s2", json!({}));
    w.said("s2", "hello");
    w.said("s2", message);
    w.turn("s2", message);
    assert_eq!(w.meta("s2")["skills"], Value::Null);
}

#[test]
fn a_message_no_one_wrote_records_nothing() {
    let w = World::new();
    for (session, lead) in [
        ("s3", "[scheduled wakeup] "),
        ("s4", "[queued while busy] "),
        ("s5", "[Message from the MARVIN supervisor] "),
    ] {
        let message = format!("{lead}Skills: `ponytail`");
        assert_eq!(w.seeded(session, &message), Value::Null, "{lead}");
    }
}

#[test]
fn the_start_list_unites_the_brief_and_the_projects_setting() {
    let w = World::new();
    w.settings(r#"{"first": ["ponytail", "pr-review", "not-in-brief"]}"#);
    let mut want = names(&BARE_FIRST);
    want.push("pr-review".into());
    assert_eq!(w.seeded("union", BARE)["first"], json!(want));
    // The setting marks a skill only when the brief names it.
    w.settings(r#"{"first": ["pr-review", "Not-Named-In-Brief"]}"#);
    let skills = w.seeded("a2", "Skills: `ponytail`, `pr-review`");
    assert_eq!(skills["required"], json!(["ponytail", "pr-review"]));
    assert_eq!(skills["first"], json!(["pr-review"]));
    assert_eq!(w.seeded("a3", "Skills: `ponytail`")["first"], json!([]));
    let plain = World::new();
    assert_eq!(plain.seeded("bare", BARE)["first"], json!(BARE_FIRST));
}

#[test]
fn the_reminder_names_what_has_not_run() {
    let w = World::new();
    let skills = w.seeded("r1", "Skills: `ponytail` (first), `pr-review`, `tdd`");
    let reminder = |run: Value| {
        w.session("r1", json!({"skills": skills, "skillsRun": run}));
        w.turn("r1", "go on").skills_reminder()
    };
    let all = reminder(json!([])).unwrap();
    for part in ["not yet used", "`ponytail`", "`pr-review`", "`tdd`"] {
        assert!(all.contains(part), "{all}");
    }
    assert!(
        all.contains("before your first change: `ponytail`"),
        "{all}"
    );
    assert!(all.len() < 260, "{all}");
    let rest = reminder(json!(["ponytail"])).unwrap();
    assert!(
        !rest.contains("`ponytail`") && rest.contains("`pr-review`"),
        "{rest}"
    );
    assert!(!rest.contains("before your first change"), "{rest}");
    assert_eq!(reminder(json!(["ponytail", "pr-review", "tdd"])), None);
}

#[test]
fn an_old_record_and_a_skill_the_project_cannot_invoke() {
    let w = World::new();
    // A record from before `first`, and a tab without any.
    w.session(
        "old",
        json!({"skills": {"required": ["ponytail", "pr-review"], "seededAt": "2026-11-24T08:00:00.000Z"}}),
    );
    let old = w.turn("old", "go on").skills_reminder().unwrap();
    assert!(
        old.contains("`ponytail`") && !old.contains("before your first change"),
        "{old}"
    );
    assert_eq!(w.facts("old").unwrap().blocks, 0.0);
    w.session("none", json!({}));
    assert_eq!(w.turn("none", "go on").skills_reminder(), None);
    assert_eq!(w.turn("nope", "go on").skills_reminder(), None);
    w.seeded("r2", "Skills: `zzz-gone` (first), `pr-review`");
    w.around.with(&mut |ctx| {
        let captured = json!([{"name": "pr-review", "description": "", "argumentHint": ""}]);
        slash::save(ctx, "p", &captured, "2026-01-02T03:04:05.006Z");
    });
    let left = w.turn("r2", "go on").skills_reminder().unwrap();
    assert!(
        !left.contains("zzz-gone") && left.contains("`pr-review`"),
        "{left}"
    );
    assert!(!left.contains("before your first change"), "{left}");
}

#[test]
fn after_last_edit_is_read_as_a_clean_name_list() {
    let w = World::new();
    let read = || brief_facts::read_project_after_last_edit(&w.work);
    assert!(read().is_empty());
    w.settings("{not json");
    assert!(read().is_empty());
    for bad in ["\"pr-review\"", "1", "null", "true", "{}"] {
        w.settings(&format!("{{\"after_last_edit\": {bad}}}"));
        assert!(read().is_empty(), "{bad}");
    }
    let mut hostile = vec![
        json!("PR-Review"),
        json!(7),
        Value::Null,
        json!("a b"),
        json!("../../x"),
        json!("pr-review"),
    ];
    hostile.extend((0..40).map(|i| json!(format!("s{i}"))));
    w.settings(&json!({"after_last_edit": hostile}).to_string());
    let got = read();
    assert_eq!(got[0], "pr-review");
    assert_eq!(got.iter().filter(|n| *n == "pr-review").count(), 1);
    assert!(
        got.len() <= 20 && !got.contains(&"a b".to_string()),
        "{got:?}"
    );
}

#[test]
fn a_run_with_no_recorded_time_is_not_fresh_once_there_is_an_edit() {
    let w = World::new();
    w.settings(r#"{"after_last_edit": ["pr-review"]}"#);
    let skills = json!({"required": ["ponytail", "pr-review"], "seededAt": "x"});
    w.session("f", json!({"skills": skills, "skillsRun": ["pr-review"]}));
    assert!(w.facts("f").unwrap().stale.is_empty());
    w.session(
        "f",
        json!({"skills": skills, "skillsRun": ["pr-review"], "lastEditAt": "2026-11-28T11:00:00.000Z"}),
    );
    let stale: Vec<String> = w
        .facts("f")
        .unwrap()
        .stale
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(stale, ["pr-review"]);
}

#[tokio::test]
async fn a_turns_design_hooks_are_judged_in_the_order_they_were_asked() {
    let world = World::new();
    world.session("session-000O", json!({}));
    let rules = world.turn("session-000O", "x");
    let design = rules.design();
    let call = || {
        let input = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                           "tool_input": {"command": "true"}, "tool_use_id": "t"});
        design(input, None)
    };
    let (first, mut second, third) = (call(), call(), call());
    let early = tokio::time::timeout(Duration::from_millis(300), &mut second).await;
    assert!(
        early.is_err(),
        "judged before the one asked first: {early:?}"
    );
    // One given up, while it waits or before, holds up nobody behind it.
    drop(first);
    drop(second);
    tokio::time::timeout(Duration::from_secs(20), third)
        .await
        .expect("still waiting for a call that was given up")
        .unwrap();
}
