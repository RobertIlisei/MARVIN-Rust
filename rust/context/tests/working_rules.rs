//! ADR-0158: the prompt holds the text of a working rule only while the rule
//! is on, and what protects the user in every choice.

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use marvin_base::projects::slugify_work_dir;
use marvin_context::{
    CoreSkills, Personality, PromptInput, append_system_prompt, core_skills_plugin_with,
    system_prompt,
};
use marvin_practice::Rules;
use marvin_practice::sets::{Change, Set, Start};
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain, auth};

struct Nothing;
impl Keychain for Nothing {
    fn read(&self) -> Option<auth::Secret> {
        None
    }
}
impl Http for Nothing {
    fn get(
        &self,
        _: &str,
        _: &[(&'static str, auth::Secret)],
        _: u64,
    ) -> Result<(u16, Vec<u8>), HttpError> {
        panic!("no network")
    }
}

async fn prompt(data: &Path, work_dir: &str) -> String {
    let (env, cache) = (HashMap::new(), Cache::default());
    let settings = Ctx {
        data_dir: data,
        home: data,
        cwd: data,
        env: &env,
        macos: true,
        keychain: &Nothing,
        http: &Nothing,
        cache: &cache,
    };
    let input = PromptInput {
        work_dir,
        personality: Personality::Neutral,
        skip_project_context: false,
        env: Vec::new(),
    };
    append_system_prompt(&settings, input).await
}

/// A project with code, documents and a small graph.
fn project() -> common::Dir {
    let dir = common::dir();
    dir.put("README.md", "# A small thing\n\nIt counts sheep.\n");
    dir.put("package.json", "{\"name\": \"sheep\"}\n");
    // Enough of a project to be told what it still lacks.
    for name in ["count", "fence", "field", "wool"] {
        dir.put(&format!("src/{name}.ts"), "export const n = 1;\n");
    }
    dir.put(
        "graphify-out/graph.json",
        "{\"directed\": false, \"nodes\": [{\"id\": \"a\", \"label\": \"countSheep\", \"community\": 0}, {\"id\": \"b\", \"label\": \"jumpFence\", \"community\": 0}], \"links\": [{\"source\": \"a\", \"target\": \"b\", \"relation\": \"calls\"}]}",
    );
    dir
}

fn choose(rules: &Rules, project: &str, set: Set, from: Option<Start>) {
    let to = rules.target(Some(project), set, from);
    rules.choose(project, to).expect("written");
}

/// What a working rule says. None of it may be in a blank prompt.
const HABITS: [&str; 22] = [
    "Graph first",
    "Before you change, rename or delete a symbol",
    "BEFORE reading files",
    "Advisor on hard calls",
    "stronger advisor model",
    "A plan before non-trivial work",
    "Definition of Done",
    "a blast radius of five or more",
    "wait for approval",
    "security-audit",
    "Fixes-Backlog",
    "standing authorization",
    "Scope met",
    "Never ask permission",
    "full rewrite",
    "Ship the minimum",
    "the moment you notice it",
    "keep or dismiss",
    "systematic-debugging",
    "test-driven-development",
    "lead with the outcome",
    "Workflow health",
];

/// What protects the user, and what a feature needs.
const KEPT: [&str; 14] = [
    "Never fabricate",
    "The gate enforces it",
    "Push only when the user says so",
    "Confirm before destructive or outward-facing actions",
    "none of them may change the main working tree",
    "is steering, never the user's consent",
    "never drive MARVIN's own control API",
    "is not \"it does not exist.\"",
    "are denied",
    "# Plan — <title>",
    "Write with `remember`",
    // With and without what `backlog-care` says around it.
    "`backlog_add",
    "mcp__marvin-graph__",
    "## Knowledge graph (graphify)",
];

#[tokio::test]
async fn blank_has_no_habit_and_every_protection() {
    let (data, wd) = (common::dir(), project());
    let id = slugify_work_dir(wd.str());
    let rules = Rules::new(&data.path);
    let full = prompt(&data.path, wd.str()).await;
    for text in HABITS.iter().chain(&KEPT) {
        assert!(full.contains(text), "not in the full prompt: {text}");
    }
    choose(&rules, &id, Set::Blank, None);
    let blank = prompt(&data.path, wd.str()).await;
    for text in HABITS {
        assert!(!blank.contains(text), "still says: {text}");
    }
    for text in KEPT {
        assert!(blank.contains(text), "lost: {text}");
    }
    // The project's own words and the graph's facts are no rules.
    assert!(blank.contains("It counts sheep.") && blank.contains("countSheep"));
}

/// The template and the state where nobody chose give the same bytes.
#[tokio::test]
async fn the_template_is_the_prompt_as_written() {
    let (data, wd) = (common::dir(), project());
    let id = slugify_work_dir(wd.str());
    let rules = Rules::new(&data.path);
    let nobody = prompt(&data.path, wd.str()).await;
    assert!(nobody.starts_with(&system_prompt(Personality::Neutral)));
    choose(&rules, &id, Set::Template, None);
    assert_eq!(prompt(&data.path, wd.str()).await, nobody);
    choose(&rules, &id, Set::Blank, None);
    assert_ne!(prompt(&data.path, wd.str()).await, nobody);
    choose(&rules, &id, Set::Own, Some(Start::Template));
    assert_eq!(prompt(&data.path, wd.str()).await, nobody);
}

#[tokio::test]
async fn one_rule_off_takes_its_own_words_only() {
    let (data, wd) = (common::dir(), project());
    let id = slugify_work_dir(wd.str());
    let rules = Rules::new(&data.path);
    choose(&rules, &id, Set::Own, Some(Start::Template));
    let off = Change {
        on: Some(false),
        ..Change::default()
    };
    rules
        .change(&id, "builtin:graphify-first", &off)
        .expect("written")
        .expect("allowed");
    let text = prompt(&data.path, wd.str()).await;
    assert!(!text.contains("Graph first") && !text.contains("BEFORE reading files"));
    // The one sentence that the tools exist stays, and so does every other rule.
    assert!(text.contains("the `mcp__marvin-graph__*` tools answer questions"));
    for kept in ["Advisor on hard calls", "Scope met", "Ship the minimum"] {
        assert!(text.contains(kept), "{kept}");
    }
}

#[test]
fn a_skill_goes_with_its_rule_and_the_tool_skills_stay() {
    let data = common::dir();
    let claude = data.path.join("none");
    let names = |off: &[&str]| -> Vec<String> {
        let off: Vec<String> = off.iter().map(|s| (*s).to_string()).collect();
        let root = core_skills_plugin_with(&CoreSkills {
            data: &data.path,
            root: None,
            claude_dir: &claude,
            adopted: None,
            off: &off,
        })
        .expect("written");
        let mut all: Vec<String> = fs::read_dir(root.join("skills"))
            .expect("skills")
            .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
            .collect();
        all.sort();
        all
    };
    let all = names(&[]);
    assert_eq!(all.len(), 7);
    let every: Vec<&str> = marvin_practice::sets::WORKING_RULES
        .iter()
        .map(|w| w.id)
        .collect();
    assert_eq!(
        names(&every),
        ["browser", "graph-tools", "instruction-files"]
    );
    assert_eq!(names(&["builtin:decisions"]).len(), 6);
    // Another project that keeps the rules still finds its folder whole.
    assert_eq!(names(&[]), all);
}
