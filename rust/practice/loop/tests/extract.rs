//! What the extractors count, on invented transcripts.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_practice_loop::actions::Approve;
use marvin_practice_loop::extract::{self, Options, parse_session};
use serde_json::{Value, json};

fn found(raw: &str) -> Vec<String> {
    extract::extract_all(&parse_session("s", raw), &Options::default())
        .into_iter()
        .map(|o| o.fingerprint)
        .collect()
}

fn count(raw: &str, id: &str) -> usize {
    found(raw).iter().filter(|f| *f == id).count()
}

fn one(tools: Vec<Value>, text: &str) -> String {
    jsonl(&lines(Turn {
        tools,
        text,
        ..Turn::default()
    }))
}

fn failed(name: &str, input: Value, error: &str) -> Value {
    json!({"name": name, "input": input, "error": error})
}

fn bash(command: &str) -> Value {
    tool("Bash", json!({"command": command}))
}

/// The refusals as they reach a transcript, long ones past the 400 units that
/// are kept of a result.
#[test]
fn a_refusal_is_known_by_the_words_the_rules_use() {
    let padding = "Run ONE query before continuing. ".repeat(20);
    for (words, gate) in [
        (
            "graphify-drift: 26 previously unseen source files.",
            "graph-drift",
        ),
        (
            "plan-spine gate (ADR-0124): this tab has committed since its plan last moved — 2 seeded steps",
            "plan-spine",
        ),
        (
            "skills-first gate (ADR-0138): the brief marks `deploy`",
            "skills-first",
        ),
        (
            "ship-impact gate (ADR-0121): this commit seals 4 files",
            "ship-impact",
        ),
        ("graph-pointer (ADR-0124): whole-file Read", "graph-pointer"),
        (
            "advisor re-consult: an advisor already returned \"go\"",
            "advisor-verdict",
        ),
    ] {
        let said = format!("PreToolUse:Bash hook error: {words} {padding}");
        let tools = vec![failed("Bash", json!({"command": "make"}), &said); 3];
        let raw = one(tools, "?");
        let id = format!("hook.deny.repeated:{gate}");
        assert_eq!(found(&raw), [id.as_str()], "{words}");
    }
    // A rule of the user's is a refusal too, and no command that failed.
    let own = format!("{padding}\n\n(Practice rule rule-1, written by the user.)");
    let tools = vec![failed("Bash", json!({"command": "make"}), &own); 3];
    assert_eq!(found(&one(tools, "?")), [] as [&str; 0]);
    let tools = vec![failed("Bash", json!({"command": "make"}), "no such file"); 3];
    assert_eq!(found(&one(tools, "?")), ["command.retried"]);
}

/// The end of a long refusal says that it never lifts by trying again.
#[test]
fn a_commit_after_a_stop_without_end_is_another_commit() {
    let refusal = |end: &str| {
        let words = "Run it now. ".repeat(50);
        failed(
            "Bash",
            json!({"command": "git commit -m x"}),
            &format!(
                "ship-review gate (ADR-0104): this commit seals 9 files / 90 changed lines. {words}{end}"
            ),
        )
    };
    let raw = |end: &str| {
        one(
            vec![refusal(end), refusal(end), bash("git commit -m x")],
            "?",
        )
    };
    let always = "This rule stops every time: trying again does not lift it.";
    assert_eq!(count(&raw(always), "ship.unreviewed"), 0);
    assert_eq!(count(&raw(""), "ship.unreviewed"), 1);
}

#[test]
fn a_cache_is_loaded_again_only_after_an_hour() {
    let raw = |start: &str| {
        let mut all = lines(Turn {
            at: "2026-09-01T10:00:00Z",
            cache: 900_000,
            text: "?",
            ..Turn::default()
        });
        all.extend(lines(Turn {
            at: start,
            cache: 900_000,
            text: "?",
            ..Turn::default()
        }));
        jsonl(&all)
    };
    // The first turn of a session and long work are no loss.
    assert_eq!(count(&raw("2026-09-01T10:59:00Z"), "cache.recreated"), 0);
    assert_eq!(count(&raw("2026-09-01T11:01:00Z"), "cache.recreated"), 1);
}

#[test]
fn a_hand_over_in_a_turn_of_its_own_job_counts() {
    let edit = || tool("Edit", json!({"file_path": "/p/src/a.ts"}));
    let wait = tool("mcp__marvin-control__run_background_job", json!({}));
    let work = |message: &'static str, at: &'static str, tools: Vec<Value>, text: &'static str| {
        lines(Turn {
            at,
            message,
            tools,
            text,
            ..Turn::default()
        })
    };
    let mut first = vec![edit(); 11];
    first.push(wait);
    let woken = "[scheduled wakeup — background job done]";
    let done = "All green. **Scope met:** the parser is fixed.\n<!-- marvin:scope-met -->";
    let (at, later) = ("2026-09-01T10:00:00Z", "2026-09-01T10:20:00Z");
    let start = || work("fix it", at, first.clone(), "The tests are running.");
    let session = |text: &'static str| {
        let mut all = start();
        all.extend(work(woken, later, vec![bash("cat log")], text));
        jsonl(&all)
    };
    assert_eq!(count(&session(done), "scope.met.present"), 1);
    // A wakeup without a hand-over is not charged with a missing one.
    let open = session("Two tests still fail.");
    assert_eq!(count(&open, "scope.met.missing"), 0);
    assert_eq!(count(&open, "scope.met.present"), 0);
    // A second wakeup that repeats the line has nothing new to hand over.
    let mut all = start();
    all.extend(work(woken, later, vec![bash("cat log")], done));
    all.extend(work(woken, "2026-09-01T10:30:00Z", Vec::new(), done));
    assert_eq!(count(&jsonl(&all), "scope.met.present"), 1);
}

#[test]
fn what_is_no_reading_of_a_skill() {
    let read = |path: &str| tool("Read", json!({"file_path": path}));
    for call in [
        read("/h/.claude/skills/../settings.json"),
        read("/h/.claude/skills/skill-name/SKILL.md"),
        read("/h/.claude/skills/README.md"),
        bash("grep -rn deploy .claude/skills/deploy"),
        bash("find .claude/skills/deploy -type f"),
        bash("git add .claude/skills/deploy/SKILL.md"),
    ] {
        assert_eq!(
            found(&one(vec![call.clone()], "?")),
            [] as [&str; 0],
            "{call}"
        );
    }
    for call in [
        read("/h/.claude/skills/deploy/SKILL.md"),
        bash("cat .claude/skills/deploy/SKILL.md"),
    ] {
        assert_eq!(found(&one(vec![call], "?")), ["skill.bypassed:deploy"]);
    }
}

#[test]
fn a_skill_that_could_not_start_did_not_run() {
    let start = |name: &str| failed("Skill", json!({"skill": name}), "Unknown skill");
    let by_hand = tool(
        "Read",
        json!({"file_path": "/h/.claude/skills/deploy/SKILL.md"}),
    );
    // Reading it by hand is all that is left then.
    let raw = one(vec![start("deploy"), by_hand], "?");
    assert_eq!(found(&raw), [] as [&str; 0]);
    let commit = bash("git add .gitlab-ci.yml && git commit -m ci");
    let raw = one(vec![start("security-audit"), commit], "[Critical] a token");
    assert_eq!(found(&raw), ["ship.unreviewed"]);
}

#[test]
fn a_restart_of_marvin_is_no_error_of_a_turn() {
    for error in [
        "turn interrupted by a MARVIN restart",
        "turn interrupted by a MARVIN restart; its process was still running, so MARVIN stopped it and any command it was running",
        marvin_sessions::recovery::INTERRUPTED_BY_SHUTDOWN_MESSAGE,
    ] {
        let turn = || {
            lines(Turn {
                error: Some(error),
                ..Turn::default()
            })
        };
        let raw = jsonl(&[turn(), turn()].concat());
        assert_eq!(count(&raw, "error.repeated"), 0, "{error}");
    }
}

/// The rule from a finding about one skill is about that skill, in both ways
/// the finding was counted, and it is met once the skill ran.
#[test]
fn a_rule_about_a_skill_names_it() {
    let w = World::new();
    let by_hand = || bash("cat .claude/skills/data.load/SKILL.md");
    let raws = [
        one(vec![by_hand()], "?"),
        one(
            vec![tool(
                "Read",
                json!({"file_path": "/h/.claude/skills/data.load/SKILL.md"}),
            )],
            "?",
        ),
        one(vec![by_hand()], "?"),
    ];
    for (n, raw) in (1..).zip(&raws) {
        w.put(&format!("s{n}"), raw, w.day(n));
    }
    // Neither a skill that ran first nor another skill.
    let ran = tool("Skill", json!({"skill": "data.load"}));
    w.put("ran", &one(vec![ran, by_hand()], "?"), w.day(3));
    let others = [
        "cat .claude/skills/dataxload/SKILL.md",
        "ls .claude/skills/data.load/",
    ];
    w.put("other", &one(others.map(bash).to_vec(), "?"), w.day(3));
    w.run(w.day(3) + 1);
    let id = "skill.bypassed:data.load";
    let shown = w.store.view(P).unwrap();
    let f = shown["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
        .unwrap()
        .clone();
    assert!(f["ruleText"].as_str().unwrap().contains("`data.load`"));
    assert_eq!(
        f["ruleSay"],
        "The assistant runs the skill “data.load” instead of reading its files."
    );
    assert_eq!(f["places"], json!(["prompt", "nudge", "deny", "file"]));

    let rule = w.store.rule_of_finding(P, id).unwrap();
    let now = w.t0 + 20 * DAY;
    let tried = w.store.try_rule(P, &rule, now, &|| true).unwrap();
    assert_eq!(
        (&tried["fired"], &tried["sessions"]),
        (&json!(3), &json!(3))
    );

    let options = Approve {
        rule_text: Some(&f["ruleText"]),
        ..Approve::default()
    };
    let accepted = w.store.approve(P, id, &options).unwrap();
    assert_eq!(accepted["trigger"], rule["trigger"]);
    assert_eq!(
        accepted["title"],
        "Run the skill data.load instead of reading its files"
    );
}
