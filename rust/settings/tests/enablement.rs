//! skill-enablement, skills-allowlist and project-skill-registration .test.ts
#![allow(clippy::unwrap_used)]

mod common;

use common::{Fixture, write};
use marvin_settings::skills::*;
use serde_json::json;

fn skill(name: &str, blocked: bool) -> Skill {
    Skill {
        name: name.into(),
        description: String::new(),
        path: Default::default(),
        load_issue: blocked.then(|| (true, "no frontmatter".to_string())),
        source: None,
    }
}

fn index(
    user: &[&str],
    project: &[(&str, bool)],
    suggested: &[(&'static str, &'static str)],
) -> Index {
    Index {
        tags: Vec::new(),
        by_namespace: Default::default(),
        detected_at: String::new(),
        suggestions: suggested
            .iter()
            .map(|&(name, verb)| Suggestion {
                name,
                verb,
                matched_tags: Vec::new(),
                rationale: "",
            })
            .collect(),
        user_global: user.iter().map(|n| skill(n, false)).collect(),
        project_local: project.iter().map(|&(n, b)| skill(n, b)).collect(),
        skills_md: Default::default(),
        decision: None,
        decided: false,
        discovery: None,
    }
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n == name)
}

#[test]
fn activates_installed_core_and_matched_suggestions() {
    let i = index(
        &["graphify", "pr-review", "xlsx", "pptx", "claude-api"],
        &[],
        &[("claude-api", "install")],
    );
    let active = select_active(&i, None);
    for name in ["graphify", "pr-review", "claude-api"] {
        assert!(has(&active, name));
    }
    assert!(!has(&active, "xlsx") && !has(&active, "pptx"));
}

#[test]
fn only_ever_returns_installed_skills() {
    let i = index(&["graphify"], &[], &[("frontend-design", "install")]);
    assert_eq!(select_active(&i, None), ["graphify"]);
}

#[test]
fn always_includes_project_skills() {
    let i = index(&["graphify"], &[("my-project-skill", false)], &[]);
    assert!(has(&select_active(&i, None), "my-project-skill"));
}

#[test]
fn honours_the_explicit_set_intersected_with_installed() {
    let i = index(&["graphify", "xlsx", "pptx"], &[], &[]);
    let chosen = ["xlsx".to_string(), "not-installed".to_string()];
    let active = select_active(&i, Some(&chosen));
    assert!(has(&active, "xlsx"));
    assert!(!has(&active, "graphify") && !has(&active, "not-installed"));
}

#[test]
fn skills_json_round_trip() {
    let f = Fixture::new();
    let wd = f.project("p");
    assert!(read_enabled(&wd).is_none());
    let names = ["graphify", "claude-api", "graphify"].map(String::from);
    set_enabled(&wd, &names, "2026-01-02T03:04:05.006Z").unwrap();
    assert_eq!(read_enabled(&wd).unwrap(), ["claude-api", "graphify"]);
    assert_eq!(common::read_json(&skills_json_path(&wd))["source"], "user");
}

#[test]
fn core_holds_the_process_skills() {
    assert!(CORE_SKILLS.contains(&"graphify"));
    assert!(CORE_SKILLS.contains(&"systematic-debugging"));
    assert!(!CORE_SKILLS.contains(&"xlsx"));
}

#[test]
fn the_active_block_prints_names_only() {
    let f = Fixture::new();
    let wd = f.project("p");
    write(
        &wd.join(".marvin/skills/adr-gate/SKILL.md"),
        "---\nname: adr-gate\ndescription: A very distinctive description sentence that the SDK listing already carries.\n---\n\nbody\n",
    );
    let block = active_block(&f.ctx(), &wd);
    assert!(block.contains("## Active skills for this project"));
    assert!(block.contains(":adr-gate`"));
    for absent in [
        "distinctive description sentence",
        "NOT relevant",
        "Do not invoke them",
    ] {
        assert!(!block.contains(absent));
    }
    assert!(block.len() < 2500);
}

// skills-allowlist.test.ts
fn allow_project(f: &Fixture, name: &str, skills_json: Option<&str>) -> std::path::PathBuf {
    let wd = f.project(name);
    f.skill(
        &wd.join(".marvin/skills"),
        "adr-gate",
        "name: adr-gate\ndescription: d",
    );
    if let Some(text) = skills_json {
        write(&wd.join(".marvin/skills.json"), text);
    }
    wd
}

/// Installed skills the project did not choose, as a real machine has.
fn installed(f: &Fixture) {
    for name in ["frontend-design", "other-skill", "pr-review"] {
        let fm = format!("name: {name}\ndescription: d");
        f.skill(&f.home.join(".claude/skills"), name, &fm);
    }
}

#[test]
fn the_allowlist_is_off_unless_literally_true() {
    let f = Fixture::new();
    installed(&f);
    let cases = [
        None,
        Some("{}"),
        Some(r#"{"allowlist":"true"}"#),
        Some(r#"{"allowlist":1}"#),
        Some(r#"{"allowlist":false}"#),
        Some("{not json"),
    ];
    for (i, case) in cases.into_iter().enumerate() {
        let wd = allow_project(&f, &format!("p{i}"), case);
        assert!(!allowlist_enabled(&wd));
        assert!(keep_set(&f.ctx(), &wd, &[]).unwrap().is_none());
        assert!(overrides_for(&f.ctx(), &wd, &[]).is_none());
    }
}

#[test]
fn an_unchosen_skill_leaves_the_listing_but_stays_typable() {
    let f = Fixture::new();
    installed(&f);
    let wd = allow_project(
        &f,
        "p",
        Some(r#"{"allowlist":true,"enabled":["frontend-design"]}"#),
    );
    let o = overrides_for(&f.ctx(), &wd, &[]).unwrap();
    assert_eq!(o["other-skill"], "user-invocable-only");
}

#[test]
fn chosen_ship_review_and_project_skills_are_never_keyed() {
    let f = Fixture::new();
    installed(&f);
    let wd = allow_project(
        &f,
        "p",
        Some(r#"{"allowlist":true,"enabled":["frontend-design"]}"#),
    );
    let o = overrides_for(&f.ctx(), &wd, &[]).unwrap();
    for name in ["frontend-design", "pr-review", "security-audit", "adr-gate"] {
        assert!(o.get(name).is_none(), "{name}");
    }
    let keep = keep_set(&f.ctx(), &wd, &[]).unwrap().unwrap();
    assert!(has(&keep, "adr-gate"));
}

#[test]
fn the_project_lists_stay_callable() {
    let f = Fixture::new();
    installed(&f);
    let j = json!({
        "allowlist": true,
        "enabled": [],
        "first": ["ponytail"],
        "after_last_edit": ["verification-before-completion"],
        "strict": true,
        "optional": ["apple-design"],
        "close": ["ux-review"],
        "profiles": { "ui": { "paths": ["apps/web/**"], "first": ["sample-design-system"], "before_commit": ["impeccable"] } },
    });
    let wd = allow_project(&f, "p", Some(&j.to_string()));
    let keep = keep_set(&f.ctx(), &wd, &[]).unwrap().unwrap();
    let o = overrides_for(&f.ctx(), &wd, &[]).unwrap();
    for name in [
        "ponytail",
        "verification-before-completion",
        "apple-design",
        "ux-review",
        "sample-design-system",
        "impeccable",
    ] {
        assert!(has(&keep, name), "{name}");
        assert!(o.get(name).is_none(), "{name}");
    }
}

#[test]
fn skills_the_brief_named_stay_callable() {
    let f = Fixture::new();
    let wd = allow_project(&f, "p", Some(r#"{"allowlist":true,"enabled":[]}"#));
    // `skills.required` and `skills.first` of the session, read by its owner.
    let session = ["unslop".to_string(), "tenant-rbac-capability".to_string()];
    let keep = keep_set(&f.ctx(), &wd, &session).unwrap().unwrap();
    assert!(has(&keep, "unslop") && has(&keep, "tenant-rbac-capability"));
    let o = overrides_for(&f.ctx(), &wd, &session).unwrap();
    assert!(o.get("unslop").is_none());
}

#[test]
fn a_malicious_name_from_the_repository_is_rejected() {
    let f = Fixture::new();
    let wd = allow_project(
        &f,
        "p",
        Some(r#"{"allowlist":true,"enabled":[],"first":["../../etc/passwd","ok-skill",7,"a b"]}"#),
    );
    let keep = keep_set(&f.ctx(), &wd, &[]).unwrap().unwrap();
    assert!(has(&keep, "ok-skill"));
    assert!(!keep.iter().any(|n| n.contains("..") || n.contains(' ')));
}

// project-skill-registration.test.ts
fn registered(files: &[(&str, &str)]) -> (Fixture, Vec<Skill>) {
    let f = Fixture::new();
    let wd = f.project("p");
    for (name, body) in files {
        write(&wd.join(".marvin/skills").join(name), body);
    }
    let skills = list_project(&wd);
    (f, skills)
}

fn issue(files: &[(&str, &str)]) -> (bool, String) {
    registered(files).1.remove(0).load_issue.unwrap()
}

#[test]
fn blocks_a_file_without_frontmatter() {
    let (blocked, reason) = issue(&[("server-ssh/SKILL.md", "# Skill: server-ssh\n\nssh prod\n")]);
    assert!(blocked && reason.contains("no YAML frontmatter"));
}

#[test]
fn blocks_frontmatter_without_a_description() {
    let (blocked, reason) = issue(&[("no-desc/SKILL.md", "---\nname: no-desc\n---\n\nbody\n")]);
    assert!(blocked && reason.contains("description"));
}

#[test]
fn the_name_is_optional() {
    let (_f, skills) = registered(&[(
        "no-name/SKILL.md",
        "---\ndescription: \"Does a thing.\"\n---\n\nbody\n",
    )]);
    assert!(skills[0].load_issue.is_none());
    assert_eq!(skills[0].description, "Does a thing.");
}

#[test]
fn names_a_skill_after_its_folder() {
    let (_f, skills) = registered(&[(
        "real-dir/SKILL.md",
        "---\nname: something-else\ndescription: \"d\"\n---\n\nbody\n",
    )]);
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].name, "real-dir");
    let (blocked, reason) = skills[0].load_issue.clone().unwrap();
    assert!(!blocked && reason.contains("real-dir"));
}

#[test]
fn ignores_folders_without_a_skill_file() {
    let (_f, skills) = registered(&[
        (
            "good/SKILL.md",
            "---\nname: good\ndescription: \"d\"\n---\n\nbody\n",
        ),
        ("good-workspace/iteration-1/benchmark.json", "{}"),
    ]);
    assert_eq!(skills.iter().map(|s| &s.name).collect::<Vec<_>>(), ["good"]);
}

#[test]
fn drops_a_blocked_skill_from_the_active_set() {
    let i = index(&[], &[("adr-gate", false), ("server-ssh", true)], &[]);
    assert_eq!(select_active(&i, None), ["adr-gate"]);
}

#[test]
fn an_explicit_choice_does_not_resurrect_a_blocked_skill() {
    let i = index(&[], &[("server-ssh", true)], &[]);
    let chosen = ["server-ssh".to_string()];
    assert!(select_active(&i, Some(&chosen)).is_empty());
}
