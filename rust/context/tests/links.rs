//! `links-out.test.ts`: what goes into the prompt is read only from inside the
//! project, and each path refused is named once.

mod common;

use common::{context, dir};

const SECRET: &str = "TOP SECRET VALUE";

fn notice(rel: &str) -> String {
    format!("{rel} is a link out of the project and was not read.")
}

#[tokio::test]
async fn each_document_that_leads_out_is_named_once() {
    for rel in [
        "README.md",
        "PROJECT_STATUS.md",
        "BUSINESS_OVERVIEW.md",
        "CLAUDE.md",
        "AGENTS.md",
        ".claude/CLAUDE.md",
        ".marvin/memory.md",
        ".marvin/backlog.md",
        "graphify-out/graph.json",
    ] {
        let away = dir();
        let secret = away.put("secret.txt", &format!("# {SECRET}\n"));
        let wd = dir();
        wd.put("a.txt", "a");
        wd.link(rel, &secret);
        let text = context(&wd).await.text;
        assert!(!text.contains(SECRET), "{rel}: {text}");
        assert_eq!(text.matches(&notice(rel)).count(), 1, "{rel}: {text}");
    }
}

#[tokio::test]
async fn decision_and_fact_folders_and_one_decision() {
    let away = dir();
    let one = away.put("0001-x.md", &format!("# {SECRET}\n"));
    let wd = dir();
    wd.put("docs/adr/0002-own.md", "# Own decision\n");
    wd.link("docs/decisions", &away.path);
    wd.link(".marvin/memory", &away.path);
    wd.link("docs/adr/0003-linked.md", &one);
    wd.put(".marvin/memory.md", &"- fact\n".repeat(2000));
    let text = context(&wd).await.text;
    assert!(!text.contains(SECRET));
    assert!(text.contains("Own decision"));
    for rel in [
        "docs/decisions",
        ".marvin/memory",
        "docs/adr/0003-linked.md",
    ] {
        assert!(text.contains(&notice(rel)), "{rel}: {text}");
    }
}

#[tokio::test]
async fn more_than_twenty_are_counted() {
    let away = dir();
    let secret = away.put("s.md", "x");
    let wd = dir();
    for n in 0..23 {
        wd.link(&format!("docs/adr/{n:04}-x.md"), &secret);
    }
    let text = context(&wd).await.text;
    assert_eq!(text.matches("and was not read._").count(), 20);
    assert!(text.contains("_3 more links out of the project were not read._"));
}

#[tokio::test]
async fn a_manifest_behind_such_a_link_gives_no_tags() {
    let away = dir();
    let manifest = away.put("package.json", r#"{"dependencies":{"express":"1"}}"#);
    let memory = away.put("m.md", "GDPR multi-tenant\n");
    let wd = dir();
    for n in 0..4 {
        wd.put(&format!("f{n}.txt"), "x");
    }
    wd.link("package.json", &manifest);
    wd.link(".marvin/memory.md", &memory);
    let text = context(&wd).await.text;
    for tag in ["express", "gdpr", "multi-tenant"] {
        assert!(!text.to_lowercase().contains(tag), "{tag}: {text}");
    }
    // It is there, so no one is told to write one over it.
    assert!(!text.contains("No `.marvin/memory.md`"), "{text}");
}

#[tokio::test]
async fn a_link_that_stays_inside_is_read() {
    let wd = dir();
    let inside = wd.put("docs/readme.md", "INSIDE TEXT\n");
    wd.link("README.md", &inside);
    let text = context(&wd).await.text;
    assert!(text.contains("INSIDE TEXT") && !text.contains("link out of"));
}

#[tokio::test]
async fn a_tab_reads_its_project_and_the_project_its_tabs() {
    let wd = dir();
    let readme = wd.put("docs/readme.md", "ROOT TEXT\n");
    let rules = wd.put("docs/rules.md", "ROOT RULES\n");
    wd.put("graphify-out/reflections/LESSONS.md", "OLD LESSON\n");
    wd.put(
        "graphify-out/graph.json",
        r#"{"nodes": [{"id": "a", "label": "rootSymbol"}, {"id": "b", "label": "other"}], "links": [{"source": "a", "target": "b", "relation": "calls"}]}"#,
    );
    let tab = ".marvin/worktrees/tab-a";
    wd.link(&format!("{tab}/README.md"), &readme);
    wd.link(&format!("{tab}/CLAUDE.md"), &rules);
    wd.link(
        &format!("{tab}/graphify-out"),
        &wd.path.join("graphify-out"),
    );
    let options = marvin_context::ContextOptions {
        first_message: true,
        env: Vec::new(),
        off: Vec::new(),
    };
    let text = marvin_context::project_context(&wd.path.join(tab), options)
        .await
        .text;
    for part in ["ROOT TEXT", "ROOT RULES", "rootSymbol"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("OLD LESSON"), "{text}");
    assert!(!text.contains("link out of"), "{text}");

    let other = dir();
    let note = other.put(".marvin/worktrees/tab-a/notes.md", "TAB TEXT\n");
    other.link("README.md", &note);
    assert!(context(&other).await.text.contains("TAB TEXT"));
}

#[tokio::test]
async fn a_marvin_folder_kept_elsewhere() {
    let kept = dir();
    kept.put("memory.md", "- KEPT FACT\n");
    let away = dir();
    let secret = away.put("secret.txt", &format!("- {SECRET}\n"));
    kept.link("backlog.md", &secret);
    let wd = dir();
    wd.put("a.txt", "a");
    wd.link(".marvin", &kept.path);
    let text = context(&wd).await.text;
    assert!(text.contains("KEPT FACT") && !text.contains(SECRET));
    assert!(text.contains(&notice(".marvin/backlog.md")), "{text}");

    // The rest of that folder is not open to links of the project.
    let x = kept.put("x.md", &format!("{SECRET}\n"));
    wd.link("CLAUDE.md", &x);
    assert!(!context(&wd).await.text.contains(SECRET));
}

/// Indexes and backlog notes that lead elsewhere are left as they are, and the
/// canvas is not written outside the project.
#[tokio::test]
async fn the_set_up_leaves_what_leads_elsewhere() {
    let away = dir();
    let index = away.put("index", "mine");
    let text = "---\ntitle: T\nstatus: open\n---\n\nbody\n";
    let note = away.put("note", text);
    let canvas = dir();
    let wd = dir();
    wd.put(".marvin/memory/a.md", "---\nname: a\ndescription: d\n---\n");
    for rel in [
        ".marvin/backlog.md",
        ".marvin/memory.md",
        ".marvin/plans.md",
    ] {
        wd.link(rel, &index);
    }
    wd.link(".marvin/backlog/n.md", &note);
    wd.link("graphify-out/obsidian", &canvas.path);
    let server = marvin_context::obsidian_server_with(wd.path.clone(), Vec::new(), String::new());
    let call = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {"name": "obsidian_init", "arguments": {}},
    });
    let said = server.handle(&call).await.to_string();
    assert!(said.contains(
        " Left as they are, being links out of the project: .marvin/backlog.md, .marvin/memory.md, .marvin/plans.md."
    ), "{said}");
    assert!(
        said.contains(
            "graph canvas not written: graphify-out/obsidian is a link out of the project."
        ),
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(&index).expect("index"), "mine");
    assert_eq!(std::fs::read_to_string(&note).expect("note"), text);
    assert_eq!(std::fs::read_dir(&canvas.path).expect("away").count(), 0);
}

/// Each folder is walked once, however many links lead to it.
#[tokio::test]
async fn links_do_not_add_files() {
    let wd = dir();
    wd.put("walk/one.txt", "x");
    for name in ["a", "b"] {
        wd.link(&format!("walk/{name}"), &wd.path.join("walk"));
    }
    assert!(!context(&wd).await.text.contains("Workflow health"));
}
