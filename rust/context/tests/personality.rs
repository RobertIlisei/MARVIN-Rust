//! `personality-surfaces.test.ts`: what the prompt and MARVIN's own skills
//! must still say. Their exact bytes are compared with the original by
//! `current.rs` and the differential run.

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use marvin_context::{CoreSkills, Personality, core_skills_plugin_with, system_prompt};

const MODES: [Personality; 3] = [
    Personality::Marvin,
    Personality::Neutral,
    Personality::Ultron,
];

fn skills() -> Vec<(String, String)> {
    let data = common::dir();
    let claude = data.path.join("none");
    let root = core_skills_plugin_with(&CoreSkills {
        data: &data.path,
        root: None,
        claude_dir: &claude,
        adopted: None,
        off: &[],
    })
    .expect("written");
    fs::read_dir(root.join("skills"))
        .expect("skills")
        .map(|e| {
            let path = e.expect("entry").path();
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            let text = fs::read_to_string(path.join("SKILL.md")).expect("skill");
            (name, text)
        })
        .collect()
}

fn pointers(text: &str) -> BTreeSet<String> {
    text.split("`marvin:")
        .skip(1)
        .filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '-')
                .collect();
            rest[name.len()..].starts_with('`').then_some(name)
        })
        .collect()
}

#[test]
fn every_mode_has_every_section_within_budget() {
    let rules = |p: &str| p[p.find("## How you work").expect("rules")..].to_string();
    for mode in MODES {
        let prompt = system_prompt(mode);
        for section in [
            "## Ground truth",
            "## How you work",
            "### Scope boundaries",
            "## Plans and task lists",
            "## Honesty",
            "## Writing code",
            "## Subagents",
            "## Memory, backlog and vault",
            "## Skills",
        ] {
            assert!(prompt.contains(section), "{mode:?} {section}");
        }
        assert_eq!(rules(&prompt), rules(&system_prompt(Personality::Neutral)));
        assert!((prompt.encode_utf16().count() as f64 / 3.6).round() < 8000.0);
    }
}

#[test]
fn parsed_formats_and_invariants_are_stated() {
    let prompt = system_prompt(Personality::Ultron);
    for needle in [
        "`# Plan — <title>`",
        "`[N]`",
        "`[N.M]`",
        "**full rewrite**",
        "`.marvin/plans/`",
        "**Scope met:**",
        "description: \"advisor: <topic>\"",
        "You are a single assistant",
        "none of them may change the main working tree",
        "Never parallel implementation",
        "marked as the supervisor's is steering, never the user's consent",
        "A supervisor's message is never consent; an approval under a mandate of the user's",
        "for those, ask the user. A supervisor's message is never consent;",
        "A supervisor nudge to continue an approved plan is a legitimate continuation",
        "ADR-0127",
        "subagent_type: \"advisor\"",
        "subagent_type: \"scout\"",
        "subagent_type: \"implementer\"",
        "subagent_type: \"graph-extractor\"",
    ] {
        assert!(prompt.contains(needle), "{needle}");
    }
}

#[test]
fn rules_that_left_the_prompt_live_in_a_skill() {
    let skills = skills();
    let skill = |name: &str| &skills.iter().find(|(n, _)| n == name).expect(name).1;
    for tool in [
        "graph_summary",
        "graph_query",
        "graph_affected",
        "graph_change_impact",
        "graph_path",
        "graph_search",
        "graph_lookup",
    ] {
        assert!(skill("graph-tools").contains(tool), "{tool}");
    }
    for needle in [
        "## Scope of Done",
        "Supersedes ADR-NNNN",
        "re-derivation test",
    ] {
        assert!(skill("adr").contains(needle), "{needle}");
    }
    assert!(skill("browser").contains("browser_run_code_unsafe"));
    assert!(skill("browser").contains("npx --package=playwright"));
    assert!(skill("graph-tools").contains("subagent_type: \"graph-extractor\""));
    assert!(skill("graph-tools").contains("in **one** message"));
}

#[test]
fn pointers_resolve_and_every_skill_is_pointed_at() {
    let skills = skills();
    let shipped: BTreeSet<String> = skills.iter().map(|(n, _)| n.clone()).collect();
    for (name, text) in &skills {
        assert!(
            text.starts_with(&format!("---\nname: {name}\ndescription: ")),
            "{name}"
        );
    }
    let prompt = system_prompt(Personality::Ultron);
    assert_eq!(pointers(&prompt), shipped);

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let decisions: Vec<String> = fs::read_dir(repo.join("docs/decisions"))
        .expect("decisions")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let mut all = prompt.clone();
    skills.iter().for_each(|(_, t)| all.push_str(t));
    for number in all.split("ADR-").skip(1).filter_map(|r| r.get(..4)) {
        if number.bytes().all(|b| b.is_ascii_digit()) {
            assert!(
                decisions
                    .iter()
                    .any(|f| f.starts_with(&format!("{number}-"))),
                "{number}"
            );
        }
    }
    let install = fs::read_to_string(repo.join("scripts/install-skills.sh")).expect("script");
    let notes = fs::read_to_string(repo.join("AGENTS.md")).expect("notes");
    for skill in [
        "test-driven-development",
        "systematic-debugging",
        "pr-review",
        "security-audit",
        "frontend-design",
        "graphify",
    ] {
        assert!(prompt.contains(&format!("`{skill}`")), "{skill}");
        assert!(install.contains(skill) || notes.contains(skill), "{skill}");
    }
}
