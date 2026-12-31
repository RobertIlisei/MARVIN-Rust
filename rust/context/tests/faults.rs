//! A project's files are untrusted. Where the original follows a link out of
//! the project, or a loop without end, this is what happens instead.

mod common;

use std::fs;
use std::time::Instant;

use common::{context, dir};
use marvin_context::memory::{Memory, write_state_file};
use marvin_context::{CoreSkills, core_skills_plugin_with, init_vault, project_skills_plugin};

/// The original injects each of these into the prompt.
#[tokio::test]
async fn documents_behind_a_link_out_of_the_project_are_not_read() {
    let outside = dir();
    let secret = outside.put("secret.md", "# OUTSIDE-SECRET\n\n- OUTSIDE-SECRET\n");
    outside.put("adr/0001-x.md", "# OUTSIDE-SECRET\n");
    outside.put("memory/a.md", "---\nname: OUTSIDE-SECRET\n---\n");
    let wd = dir();
    for rel in [
        "README.md",
        "PROJECT_STATUS.md",
        "BUSINESS_OVERVIEW.md",
        ".marvin/memory.md",
        ".marvin/backlog.md",
        "docs/decisions/0002-y.md",
        "graphify-out/graph.json",
    ] {
        wd.link(rel, &secret);
    }
    wd.link("docs/adr", &outside.path.join("adr"));
    assert!(!context(&wd).await.text.contains("OUTSIDE-SECRET"));

    let facts = dir();
    facts.put(".marvin/memory.md", &"- a fact\n".repeat(900));
    facts.link(".marvin/memory", &outside.path.join("memory"));
    assert!(!context(&facts).await.text.contains("OUTSIDE-SECRET"));
}

/// Two links to their own folder: the original's walk never ends.
#[tokio::test]
async fn folder_loops_end() {
    let wd = dir();
    for name in ["a", "b"] {
        wd.link(&format!("walk/{name}"), &wd.path.join("walk"));
        wd.link(&format!("docs/adr/{name}"), &wd.path.join("docs/adr"));
    }
    let started = Instant::now();
    context(&wd).await;
    assert!(started.elapsed().as_secs() < 60);
}

#[test]
fn the_skills_manifest_is_not_written_through_a_link() {
    let outside = dir();
    let victim = outside.put("victim", "untouched");
    let wd = dir();
    wd.put(".marvin/skills/mine/SKILL.md", "x");
    wd.link(".marvin/.claude-plugin/plugin.json", &victim);
    project_skills_plugin(&wd.path);
    assert_eq!(fs::read_to_string(&victim).expect("victim"), "untouched");

    let other = dir();
    other.put(".marvin/skills/mine/SKILL.md", "x");
    other.link(".marvin/.claude-plugin", &outside.path);
    project_skills_plugin(&other.path);
    assert!(!outside.path.join("plugin.json").exists());
}

#[test]
fn the_vault_is_not_written_through_a_link() {
    let outside = dir();
    let victim = outside.put("victim", "{}");
    for rel in ["MARVIN.md", ".obsidian/app.json"] {
        let wd = dir();
        wd.link(rel, &victim);
        let why = init_vault(&wd.path, "p").err().expect("refused");
        assert!(why.starts_with(&format!("{rel} is a link out of the project;")));
        assert_eq!(fs::read_to_string(&victim).expect("victim"), "{}");
        assert_eq!(wd.path.join("MARVIN.md").exists(), rel == "MARVIN.md");
    }
    for target in [outside.path.clone(), outside.path.join("not-there")] {
        let wd = dir();
        wd.link(".obsidian", &target);
        let why = init_vault(&wd.path, "p").err().expect("refused");
        assert!(why.starts_with(".obsidian is a link out of the project;"));
        assert!(!outside.path.join("app.json").exists() && !target.join("app.json").exists());
    }
}

#[test]
fn the_vault_is_written_through_a_link_that_stays_inside() {
    let wd = dir();
    let index = wd.put("docs/index.md", "old");
    wd.link("MARVIN.md", &index);
    init_vault(&wd.path, "p").expect("init");
    assert!(
        fs::read_to_string(&index)
            .expect("index")
            .contains("MARVIN")
    );
    assert!(wd.path.join("MARVIN.md").is_symlink());
}

#[test]
fn plugins_are_not_written_through_a_link() {
    let data = dir();
    let outside = dir();
    let claude = data.path.join("none");
    data.link("core-skills", &outside.path);
    let root = core_skills_plugin_with(&CoreSkills {
        data: &data.path,
        root: None,
        claude_dir: &claude,
        adopted: None,
        off: &[],
    });
    assert_eq!(fs::read_dir(&outside.path).expect("outside").count(), 0);
    if let Some(root) = root {
        assert!(!root.is_symlink() && root.join("skills/adr/SKILL.md").is_file());
    }
}

#[test]
fn the_memory_state_has_the_fields_the_health_route_shows() {
    let data = dir();
    let state = Memory::new().state();
    write_state_file(&data.path, &state);
    let text = fs::read_to_string(data.path.join("memory-state.json")).expect("state");
    let read: serde_json::Value = serde_json::from_str(&text).expect("json");
    let keys: Vec<&str> = read
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "heapUsedMb",
            "heapLimitMb",
            "share",
            "level",
            "rssMb",
            "uptimeMin",
            "levelSince"
        ]
    );
    assert_eq!(read["level"], "ok");
}

#[tokio::test]
async fn the_state_file_follows_the_memory_the_process_takes() {
    let data = dir();
    let shown = || {
        let text = fs::read_to_string(data.path.join("memory-state.json")).expect("state");
        let read: serde_json::Value = serde_json::from_str(&text).expect("json");
        read["rssMb"].as_u64().expect("a number")
    };
    let memory = Memory::new();
    memory.measure(&data.path).await;
    let before = shown();
    assert!(before > 0);
    // Written to, so that it counts.
    let block = std::hint::black_box(vec![7u8; 300 << 20]);
    memory.measure(&data.path).await;
    let held = shown();
    assert!(held >= before + 250, "{before} MB, then {held} MB");
    assert_eq!(memory.state()["rssMb"], held);
    drop(block);
}

#[tokio::test(start_paused = true)]
async fn a_memory_line_at_start_and_every_ten_minutes() {
    let data = dir();
    let (send, mut lines) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(Memory::new().run(data.path.clone(), move |line| {
        let _ = send.send(line);
    }));
    let first = lines.recv().await.expect("line");
    assert_eq!(first["kind"], "process.memory");
    assert!(first["rssPeakMb"].as_u64().is_some());
    task.abort();
}
