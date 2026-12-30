//! The reader, evaluation, recording and close facts of skill-profiles.test.ts
//! and skill-brief.test.ts. The gate, Stop hook and brief parsing cases belong
//! to the turn engine.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use common::{FakeSessions, Fixture, write};
use marvin_settings::brief::{self, normalise_skill_name};
use marvin_settings::{profiles, skills, slash};
use profiles::{EPOCH, Evidence, State};
use serde_json::{Value, json};

fn root(f: &Fixture, config: &Value) -> PathBuf {
    let wd = f.project("p");
    write(&wd.join(".marvin/skills.json"), &config.to_string());
    wd
}

fn profile_config() -> Value {
    json!({
        "ui": { "paths": ["apps/web/src/**/*.tsx", "apps/web/src/**/*.css"], "first": ["design-system"], "before_commit": ["unslop", "ux-review"], "after_last_edit": ["frontend-design"] },
        "boundary": { "paths": ["**/security/**", ".gitlab-ci.yml"], "before_commit": ["security-audit", "pr-review"] },
    })
}

fn read(config: Value) -> profiles::ProjectProfiles {
    let f = Fixture::new();
    profiles::read_project(&root(&f, &config))
}

fn words(list: &[String]) -> Vec<&str> {
    list.iter().map(String::as_str).collect()
}

#[test]
fn reads_a_profile_and_the_close_list_normalised() {
    let r = read(json!({
        "profiles": { "ui": { "paths": ["./apps/web/", "apps/web/**/*.tsx"], "first": ["Design-System"], "before_commit": ["ponytail:unslop"], "after_last_edit": ["pr-review"] } },
        "close": ["verification-before-completion"],
    }));
    let p = &r.profiles[0];
    assert_eq!(p.name, "ui");
    assert_eq!(words(&p.paths), ["apps/web", "apps/web/**/*.tsx"]);
    assert_eq!(words(&p.first), ["design-system"]);
    assert_eq!(words(&p.before_commit), ["unslop"]);
    assert_eq!(words(&p.after_last_edit), ["pr-review"]);
    assert_eq!(words(&r.close), ["verification-before-completion"]);
}

#[test]
fn no_profiles_and_no_close_read_as_none() {
    let f = Fixture::new();
    assert_eq!(
        profiles::read_project(&f.project("empty")),
        Default::default()
    );
    for config in [
        json!({ "strict": true, "first": ["a"], "optional": ["b"], "after_last_edit": ["c"] }),
        Value::Null,
        json!("profiles"),
    ] {
        assert_eq!(read(config), Default::default());
    }
}

#[test]
fn refuses_what_is_not_a_profile() {
    assert!(
        read(json!({ "profiles": [{ "paths": ["a"], "first": ["x"] }] }))
            .profiles
            .is_empty()
    );
    assert!(read(json!({ "profiles": "ui" })).profiles.is_empty());
    let r = read(json!({ "profiles": {
        "bad name": { "paths": ["a/**"], "first": ["x"] },
        "__proto__": { "paths": ["a/**"], "first": ["x"] },
        "close": { "paths": ["a/**"], "first": ["x"] },
        "no-path": { "paths": [], "first": ["x"] },
        "path-not-array": { "paths": "a/**", "first": ["x"] },
        "no-skill": { "paths": ["a/**"] },
        "skills-not-array": { "paths": ["a/**"], "first": "x", "before_commit": { "0": "y" } },
        "not-object": "x",
        "ok": { "paths": ["a/**"], "first": ["x"] },
    } }));
    assert_eq!(
        r.profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["ok"]
    );
}

#[test]
fn drops_invalid_names_and_globs_and_bounds_sizes() {
    let skills_40: Vec<String> = (0..40).map(|i| format!("skill-{i}")).collect();
    let r = read(json!({ "profiles": { "ui": {
        "paths": ["a/**", 7, "", "x".repeat(300), "nul\0byte", "a/**"],
        "first": ["good", "../evil", "has space", 3, null, "-lead", "a".repeat(200), "Good"],
        "before_commit": skills_40,
    } } }));
    let p = &r.profiles[0];
    assert_eq!(words(&p.paths), ["a/**"]);
    assert_eq!(words(&p.first), ["good"]);
    assert_eq!(p.before_commit.len(), 20);
    let many: serde_json::Map<String, Value> = (0..30)
        .map(|i| (format!("p{i}"), json!({ "paths": ["a"], "first": ["x"] })))
        .collect();
    assert_eq!(read(json!({ "profiles": many })).profiles.len(), 20);
    let close: Vec<String> = (0..30).map(|i| format!("c{i}")).collect();
    assert_eq!(read(json!({ "close": close })).close.len(), 20);
    assert!(read(json!({ "close": "x" })).close.is_empty());
}

#[test]
fn a_chain_of_globstars_is_refused_and_cannot_stall() {
    let hostile = format!("{}x", "**/*/".repeat(30));
    let r = read(
        json!({ "profiles": { "ui": { "paths": [hostile, "a/**/b/**/c/**/d/**/e/**/f", "apps/**"], "first": ["x"] } } }),
    );
    assert_eq!(words(&r.profiles[0].paths), ["apps/**"]);
    let started = std::time::Instant::now();
    let path = format!("{}y", "d/".repeat(100));
    for glob in [
        format!("{}x", "**/".repeat(20)),
        "a/**/b/**/c/**/d/**/e/**/f".into(),
    ] {
        assert!(!marvin_base::path_glob::matches_any_glob(&path, &[glob]));
    }
    assert!(started.elapsed().as_secs() < 2);
}

#[test]
fn a_malformed_file_reads_as_none() {
    let f = Fixture::new();
    let wd = f.project("p");
    write(&wd.join(".marvin/skills.json"), "{not json");
    assert_eq!(profiles::read_project(&wd), Default::default());
}

fn run(names: &[&str]) -> HashSet<String> {
    names.iter().map(|s| s.to_string()).collect()
}

fn edited(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|&(a, b)| (a.into(), b.into())).collect()
}

fn files(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn config() -> profiles::ProjectProfiles {
    read(json!({ "profiles": profile_config(), "close": ["verification-before-completion"] }))
}

#[test]
fn a_matching_file_requires_every_skill_of_the_profile() {
    let items = profiles::evaluate(
        &config(),
        false,
        &files(&["apps/web/src/a.tsx", "README.md"]),
        &Evidence::default(),
    );
    let mut names: Vec<&str> = items.iter().map(|i| i.skill.as_str()).collect();
    names.sort();
    assert_eq!(
        names,
        ["design-system", "frontend-design", "unslop", "ux-review"]
    );
    assert!(items.iter().all(|i| i.profile.as_deref() == Some("ui")
        && i.state == State::Missing
        && i.files == ["apps/web/src/a.tsx"]));
}

#[test]
fn unmatched_files_owe_nothing() {
    let list = files(&["README.md", "apps/api/src/A.java"]);
    assert!(profiles::evaluate(&config(), false, &list, &Evidence::default()).is_empty());
}

#[test]
fn the_close_stage_adds_the_close_list() {
    let items = profiles::evaluate(&config(), true, &[], &Evidence::default());
    assert_eq!(
        items
            .iter()
            .map(profiles::Item::to_json)
            .collect::<Vec<_>>(),
        [
            json!({ "skill": "verification-before-completion", "profile": null, "files": [], "state": "missing" })
        ]
    );
}

fn at(time: &str) -> String {
    format!("2026-12-21T{time}.000Z")
}

#[test]
fn another_profiles_edit_does_not_stale_it() {
    let list = files(&["apps/web/src/a.tsx", "ops/security/x.sh"]);
    let mut evidence = Evidence {
        run: run(&[
            "design-system",
            "unslop",
            "ux-review",
            "frontend-design",
            "security-audit",
            "pr-review",
        ]),
        run_at: HashMap::from([("frontend-design".into(), at("10:00:00"))]),
        edited_at: edited(&[
            ("apps/web/src/a.tsx", &at("09:00:00")),
            ("ops/security/x.sh", &at("11:00:00")),
        ]),
    };
    let items = profiles::evaluate(&config(), false, &list, &evidence);
    assert!(items.iter().all(|i| i.state == State::Ok));
    evidence.edited_at = edited(&[("apps/web/src/a.tsx", &at("10:30:00"))]);
    let items = profiles::evaluate(&config(), false, &list, &evidence);
    let stale: Vec<_> = items.iter().filter(|i| i.state == State::Stale).collect();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].skill, "frontend-design");
    assert_eq!(stale[0].stale, Some((at("10:00:00"), at("10:30:00"))));
}

#[test]
fn a_sealed_only_file_never_makes_a_skill_stale() {
    let evidence = Evidence {
        run: run(&["design-system", "unslop", "ux-review", "frontend-design"]),
        run_at: HashMap::from([("frontend-design".into(), at("10:00:00"))]),
        edited_at: edited(&[("apps/web/src/a.tsx", EPOCH)]),
    };
    let items = profiles::evaluate(&config(), true, &files(&["apps/web/src/a.tsx"]), &evidence);
    assert!(
        items
            .iter()
            .filter(|i| i.profile.as_deref() == Some("ui"))
            .all(|i| i.state == State::Ok)
    );
}

#[test]
fn a_run_without_a_time_is_stale_after_an_edit() {
    let evidence = Evidence {
        run: run(&["frontend-design"]),
        run_at: HashMap::new(),
        edited_at: edited(&[("apps/web/src/a.tsx", &at("10:00:00"))]),
    };
    let items = profiles::evaluate(&config(), false, &files(&["apps/web/src/a.tsx"]), &evidence);
    let item = items.iter().find(|i| i.skill == "frontend-design").unwrap();
    assert_eq!(item.state, State::Stale);
}

struct Session {
    f: Fixture,
    wd: PathBuf,
    s: FakeSessions,
}

impl Session {
    fn new(config: Value, meta: Value) -> Session {
        let f = Fixture::new();
        let wd = root(&f, &config);
        let s = FakeSessions(Default::default());
        s.set("s", meta);
        Session { f, wd, s }
    }
    fn note(&self, rels: &[&str], at: &str, only_new: bool) {
        profiles::note_edited(&self.s, "p", "s", &self.wd, &files(rels), at, only_new);
    }
    fn facts(&self) -> Option<brief::CloseFacts> {
        profiles::close_facts(&self.f.ctx(), &self.s, "p", "s", &self.wd)
    }
    fn edited_at(&self) -> serde_json::Map<String, Value> {
        self.s.get("s")["skillProfiles"]["editedAt"]
            .as_object()
            .cloned()
            .unwrap_or_default()
    }
}

#[test]
fn records_the_file_and_its_time() {
    let p = Session::new(json!({ "profiles": profile_config() }), json!({}));
    p.note(
        &[
            "apps/web/src/a.tsx",
            ".marvin/plans/p.md",
            "../elsewhere/x.tsx",
        ],
        &at("10:00:00"),
        false,
    );
    assert_eq!(
        p.edited_at().keys().collect::<Vec<_>>(),
        ["apps/web/src/a.tsx"]
    );
}

#[test]
fn a_project_without_profiles_writes_nothing() {
    let p = Session::new(json!({ "strict": true }), json!({}));
    p.note(&["apps/web/src/a.tsx"], &at("10:00:00"), false);
    assert_eq!(p.s.get("s"), json!({}));
}

#[test]
fn a_commit_adds_only_unedited_files_with_the_epoch() {
    let p = Session::new(json!({ "profiles": profile_config() }), json!({}));
    p.note(&["apps/web/src/a.tsx"], &at("10:00:00"), false);
    p.note(
        &["apps/web/src/a.tsx", "apps/web/src/b.tsx"],
        &at("11:00:00"),
        true,
    );
    assert_eq!(p.edited_at()["apps/web/src/b.tsx"], EPOCH);
    assert_eq!(p.edited_at()["apps/web/src/a.tsx"], at("10:00:00").as_str());
}

#[test]
fn keeps_the_newest_100_files() {
    let p = Session::new(json!({ "profiles": profile_config() }), json!({}));
    for i in 0..120 {
        let time = format!("08:{:02}:{:02}", i / 60, i % 60);
        p.note(&[&format!("apps/web/src/f{i}.tsx")], &at(&time), false);
    }
    let keys = p.edited_at();
    assert_eq!(keys.len(), 100);
    assert!(keys.contains_key("apps/web/src/f119.tsx"));
    assert!(!keys.contains_key("apps/web/src/f0.tsx"));
}

#[test]
fn without_profiles_the_facts_are_the_briefs() {
    let p = Session::new(json!({ "strict": true }), json!({}));
    assert_eq!(p.facts(), None);
    assert_eq!(brief::close_facts(&p.f.ctx(), &p.s, "p", "s", &p.wd), None);
}

fn edited_session(config: Value, rels: &[&str], meta: Value) -> Session {
    let p = Session::new(config, meta);
    p.note(rels, &at("10:00:00"), false);
    p
}

#[test]
fn a_tab_without_a_skills_line_owes_profile_and_close_skills() {
    let config =
        json!({ "profiles": profile_config(), "close": ["verification-before-completion"] });
    let p = edited_session(config, &["apps/web/src/a.tsx"], json!({}));
    let facts = p.facts().unwrap();
    let mut required = facts.required.clone();
    required.sort();
    assert_eq!(
        required,
        [
            "design-system",
            "frontend-design",
            "unslop",
            "ux-review",
            "verification-before-completion"
        ]
    );
    assert!(facts.used.is_empty());
    let mut locked = facts.locked.clone().unwrap();
    locked.sort();
    assert_eq!(locked, required);
    let via = facts.via.unwrap();
    let of = |n: &str| via.iter().find(|(k, _)| k == n).unwrap().1.clone();
    assert!(of("unslop").contains("profile `ui`"));
    assert_eq!(
        of("verification-before-completion"),
        "the project's `close` list"
    );
}

#[test]
fn no_matching_edit_owes_only_the_close_list() {
    let config =
        json!({ "profiles": profile_config(), "close": ["verification-before-completion"] });
    let p = edited_session(config, &["README.md"], json!({}));
    assert_eq!(
        words(&p.facts().unwrap().required),
        ["verification-before-completion"]
    );
}

#[test]
fn brief_and_profile_skills_join() {
    let config =
        json!({ "profiles": { "ui": { "paths": ["apps/web/**"], "before_commit": ["unslop"] } } });
    let p = edited_session(
        config,
        &["apps/web/src/a.tsx"],
        json!({ "skills": { "required": ["ponytail"] } }),
    );
    assert_eq!(words(&p.facts().unwrap().required), ["ponytail", "unslop"]);
    let mut meta = p.s.get("s");
    meta["skillsRun"] = json!(["unslop"]);
    p.s.set("s", meta);
    assert_eq!(words(&p.facts().unwrap().used), ["unslop"]);
}

#[test]
fn a_waiver_request_is_recorded_and_watched() {
    let config = json!({ "strict": true, "optional": ["unslop"], "profiles": { "ui": { "paths": ["apps/web/**"], "before_commit": ["unslop"] } } });
    let p = edited_session(config, &["apps/web/src/a.tsx"], json!({}));
    let ask = [("unslop".to_string(), "copy-only change".to_string())];
    profiles::note_waivers(&p.s, "p", "s", &ask, &at("10:00:00"));
    let meta = p.s.get("s");
    assert_eq!(
        meta["skillProfiles"]["waiverRequests"][0]["skill"],
        "unslop"
    );
    assert_eq!(
        meta["skillProfiles"]["waiverRequests"][0]["reason"],
        "copy-only change"
    );
    let watch = profiles::watch(&meta, &p.wd).unwrap();
    assert_eq!(watch["waiverRequests"][0]["skill"], "unslop");
}

#[test]
fn the_watch_row_lists_what_each_profile_still_needs() {
    let config =
        json!({ "profiles": profile_config(), "close": ["verification-before-completion"] });
    let p = edited_session(
        config,
        &["apps/web/src/a.tsx"],
        json!({ "skillsRun": ["design-system", "unslop"] }),
    );
    let w = profiles::watch(&p.s.get("s"), &p.wd).unwrap();
    assert_eq!(
        w["profiles"],
        json!([
            { "name": "ui", "missing": ["ux-review", "frontend-design"] },
            { "name": "close", "missing": ["verification-before-completion"] },
        ])
    );
    assert_eq!(w["waiverRequests"], json!([]));
}

#[test]
fn a_project_without_profiles_has_no_watch_row() {
    let p = Session::new(json!({ "strict": true }), json!({}));
    assert_eq!(profiles::watch(&p.s.get("s"), &p.wd), None);
}

// skill-brief.test.ts
#[test]
fn names_compare_on_the_last_segment() {
    for (raw, want) in [
        ("ponytail:ponytail", "ponytail"),
        ("marvin-project-local:Ponytail-Review", "ponytail-review"),
        ("ux-review-toolkit:ux-review", "ux-review"),
        ("/pr-review", "pr-review"),
        ("  Test-Driven-Development ", "test-driven-development"),
    ] {
        assert_eq!(normalise_skill_name(raw), want);
    }
}

#[test]
fn unavailable_only_once_a_catalog_was_captured() {
    let p = Session::new(
        json!({}),
        json!({ "skills": { "required": ["ponytail", "zzz-not-installed-anywhere"] } }),
    );
    let facts = || brief::close_facts(&p.f.ctx(), &p.s, "p", "s", &p.wd).unwrap();
    assert!(facts().unavailable.is_empty());
    let captured = json!([{ "name": "ponytail:ponytail", "description": "", "argumentHint": "" }]);
    slash::save(&p.f.ctx(), "p", &captured, "2026-01-02T03:04:05.006Z");
    assert_eq!(words(&facts().unavailable), ["zzz-not-installed-anywhere"]);
}

/// A brief means a skill by its last name. Before a commit only an own review
/// counts.
#[test]
fn another_plugins_review_is_there_for_a_brief_and_not_for_a_commit() {
    let p = Session::new(json!({}), json!({}));
    let ctx = p.f.ctx();
    let captured = json!([
        { "name": "toolbox:pr-review", "description": "", "argumentHint": "" },
        { "name": "marvin:security-audit", "description": "", "argumentHint": "" },
    ]);
    slash::save(&ctx, "p", &captured, "2026-01-02T03:04:05.006Z");
    let names = ["pr-review", "security-audit"].map(String::from);
    assert!(brief::unavailable(&ctx, "p", &p.wd, &names).is_empty());
    let gone = brief::reviews_unavailable(&ctx, "p", &p.wd, &names);
    assert_eq!(words(&gone), ["pr-review"]);
}

#[test]
fn no_seeded_list_no_close_facts() {
    let p = Session::new(json!({}), json!({}));
    let ctx = p.f.ctx();
    for session in ["s", "no-such-session"] {
        assert_eq!(brief::close_facts(&ctx, &p.s, "p", session, &p.wd), None);
    }
}

#[test]
fn the_first_setting_is_validated() {
    let f = Fixture::new();
    let wd = f.project("p");
    let file = wd.join(".marvin/skills.json");
    assert!(brief::read_project_first(&wd).is_empty());
    for text in ["{not json", r#"{"first":"ponytail"}"#] {
        write(&file, text);
        assert!(brief::read_project_first(&wd).is_empty());
    }
    let mut hostile = vec![
        json!("Ponytail:Ponytail"),
        json!(7),
        Value::Null,
        json!(""),
        json!("a b"),
        json!("x".repeat(200)),
        json!("../../etc"),
        json!("`rm`"),
    ];
    hostile.extend((0..40).map(|i| json!(format!("s{i}"))));
    write(&file, &json!({ "first": hostile }).to_string());
    let got = brief::read_project_first(&wd);
    assert_eq!(got[0], "ponytail");
    assert!(got.len() <= 20);
    assert!(
        got.iter()
            .all(|n| brief::is_skill_name(n) && !n.contains(".."))
    );
}

#[test]
fn strict_needs_a_literal_true() {
    let f = Fixture::new();
    let wd = f.project("p");
    let put = |v: Value| write(&wd.join(".marvin/skills.json"), &v.to_string());
    let off = (false, Vec::<String>::new());
    assert_eq!(brief::read_project_strict(&wd), off);
    write(&wd.join(".marvin/skills.json"), "{not json");
    assert_eq!(brief::read_project_strict(&wd), off);
    for bad in [
        json!("true"),
        json!(1),
        json!("yes"),
        Value::Null,
        json!([]),
        json!({}),
    ] {
        put(json!({ "strict": bad, "optional": ["pr-review"] }));
        assert_eq!(brief::read_project_strict(&wd), off);
    }
    for v in [
        json!({ "strict": true }),
        json!({ "strict": true, "optional": "pr-review" }),
    ] {
        put(v);
        assert_eq!(brief::read_project_strict(&wd), (true, Vec::new()));
    }
    let mut list = vec![
        json!("Pr-Review"),
        json!(7),
        Value::Null,
        json!("a b"),
        json!("../../x"),
        json!("pr-review"),
    ];
    list.extend((0..40).map(|i| json!(format!("s{i}"))));
    put(json!({ "strict": true, "optional": list }));
    let got = brief::read_project_strict(&wd).1;
    assert_eq!(got[0], "pr-review");
    assert_eq!(got.iter().filter(|n| *n == "pr-review").count(), 1);
    assert!(got.len() <= 20 && !got.iter().any(|n| n == "a b"));
}

fn pane_write(config: Value) -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let wd = root(&f, &config);
    skills::set_enabled(&wd, &files(&["a", "b"]), "2026-01-02T03:04:05.006Z").unwrap();
    (f, wd)
}

fn stored(wd: &Path) -> Value {
    common::read_json(&wd.join(".marvin/skills.json"))
}

#[test]
fn the_pane_write_keeps_strict_and_optional() {
    let (_f, wd) =
        pane_write(json!({ "enabled": ["a"], "strict": true, "optional": ["pr-review"] }));
    assert_eq!(
        brief::read_project_strict(&wd),
        (true, vec!["pr-review".to_string()])
    );
}

#[test]
fn the_pane_write_keeps_profiles_and_close() {
    let profiles = json!({ "ui": { "paths": ["apps/web/**"], "first": ["a"] } });
    let (_f, wd) = pane_write(json!({ "enabled": ["a"], "profiles": profiles, "close": ["b"] }));
    assert_eq!(stored(&wd)["profiles"], profiles);
    assert_eq!(stored(&wd)["close"], json!(["b"]));
}

#[test]
fn the_pane_write_keeps_first() {
    let (_f, wd) = pane_write(json!({ "enabled": ["a"], "first": ["ponytail"] }));
    assert_eq!(brief::read_project_first(&wd), ["ponytail"]);
}
