//! `obsidian-vault.test.ts`.

mod common;

use std::fs;

use common::{Dir, dir};
use marvin_context::{VaultStatus, init_vault, render_index_note, vault_status};
use serde_json::Value;

fn app_json(wd: &Dir) -> Value {
    let text = fs::read_to_string(wd.path.join(".obsidian/app.json")).expect("app.json");
    serde_json::from_str(&text).expect("json")
}

fn filters(wd: &Dir) -> Vec<String> {
    app_json(wd)["userIgnoreFilters"]
        .as_array()
        .expect("list")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect()
}

fn seed(wd: &Dir, family: &str, n: usize) {
    for i in 0..n {
        wd.put(
            &format!(".marvin/{family}/note-{i}.md"),
            "---\nname: x\n---\n\nbody\n",
        );
    }
}

fn status() -> VaultStatus {
    VaultStatus {
        is_vault: true,
        memory: 1,
        backlog: 1,
        plans: 0,
        graph_notes: false,
        graph_canvas: false,
        hidden_folder_plugin: true,
        dataview_plugin: false,
    }
}

#[test]
fn status_is_what_is_there() {
    let wd = dir();
    let s = vault_status(&wd.path);
    assert!(!s.is_vault && !s.graph_notes);
    assert_eq!((s.memory, s.backlog, s.plans), (0, 0, 0));
    for (family, n) in [("memory", 3), ("backlog", 5), ("plans", 2)] {
        seed(&wd, family, n);
    }
    let s = vault_status(&wd.path);
    assert_eq!((s.memory, s.backlog, s.plans), (3, 5, 2));
}

#[test]
fn init_creates_a_vault_once() {
    let wd = dir();
    wd.put("My Note.md", "mine");
    let first = init_vault(&wd.path, "my-project").expect("init");
    assert!(first.created);
    assert_eq!(first.filters_added.len(), 11);
    assert!(wd.path.join("MARVIN.md").is_file());
    assert!(filters(&wd).contains(&"node_modules/".to_string()));
    assert!(filters(&wd).contains(&".git/".to_string()));
    let second = init_vault(&wd.path, "my-project").expect("init");
    assert!(!second.created && second.filters_added.is_empty());
    assert_eq!(
        filters(&wd)
            .iter()
            .filter(|f| *f == "node_modules/")
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(wd.path.join("My Note.md")).expect("note"),
        "mine"
    );
}

#[test]
fn the_users_settings_are_kept() {
    let wd = dir();
    wd.put(
        ".obsidian/app.json",
        r#"{"theme":"obsidian","promptDelete":false,"userIgnoreFilters":["private/"]}"#,
    );
    assert!(!init_vault(&wd.path, "p").expect("init").created);
    let config = app_json(&wd);
    assert_eq!(config["theme"], "obsidian");
    assert_eq!(config["promptDelete"], false);
    assert!(filters(&wd).contains(&"private/".to_string()));
    assert!(filters(&wd).contains(&"node_modules/".to_string()));

    let broken = dir();
    broken.put(".obsidian/app.json", "{ this is not json");
    assert!(
        init_vault(&broken.path, "p")
            .expect("init")
            .filters_added
            .is_empty()
    );
    let kept = fs::read_to_string(broken.path.join(".obsidian/app.json")).expect("app.json");
    assert_eq!(kept, "{ this is not json");
}

#[test]
fn the_note_says_what_is_there() {
    let wd = dir();
    seed(&wd, "memory", 1);
    seed(&wd, "backlog", 3);
    let note = render_index_note(&vault_status(&wd.path), "proj");
    assert!(note.contains("# proj — MARVIN"));
    assert!(note.contains("1 durable fact") && !note.contains("1 durable facts"));
    assert!(note.contains("3 parked items"));

    let note = render_index_note(&status(), "p");
    assert!(note.contains("[[memory]]") && note.contains("[[backlog]]"));
    assert!(!note.contains("Code graph"));
    assert!(note.contains("does **not** edit notes you\ncreate"));
    assert!(note.contains("never deletes a note"));
    let graph = VaultStatus {
        graph_notes: true,
        graph_canvas: true,
        ..status()
    };
    assert!(render_index_note(&graph, "p").contains("Code graph"));
}

#[test]
fn dot_folders_need_a_plugin() {
    let wd = dir();
    seed(&wd, "memory", 5);
    let note = render_index_note(&vault_status(&wd.path), "p");
    assert!(note.contains("[!warning]") && note.contains("Hidden Folders Access"));
    assert!(note.contains("does not index folders whose name starts with a dot"));
    for (list, enabled) in [
        (r#"["dataview","templater-obsidian"]"#, false),
        ("not json", false),
        (r#"["hidden-folders-access"]"#, true),
    ] {
        wd.put(".obsidian/community-plugins.json", list);
        let s = vault_status(&wd.path);
        assert_eq!(s.hidden_folder_plugin, enabled, "{list}");
        assert_eq!(render_index_note(&s, "p").contains("[!warning]"), !enabled);
    }
}

#[test]
fn live_views_only_with_dataview() {
    let with = VaultStatus {
        dataview_plugin: true,
        ..status()
    };
    let note = render_index_note(&with, "proj");
    for needle in [
        "```dataview",
        "FROM \".marvin/backlog\"",
        "WHERE status != \"resolved\"",
        "FROM \".marvin/memory\"",
    ] {
        assert!(note.contains(needle), "{needle}");
    }
    let note = render_index_note(&status(), "proj");
    assert!(!note.contains("```dataview"));
    assert!(note.contains("Dataview") && note.contains("re-run `obsidian_init`"));
}
