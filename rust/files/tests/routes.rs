//! `files-tree-route.test.ts`, `files-view-temp-route.test.ts` and
//! `file-save-recreate.test.ts`, on the handlers the front door calls.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use common::{Env, body, folder, put};
use marvin_files::fs_write_confirm_registry::FsConfirms;
use marvin_files::reply::Reply;
use marvin_files::routes::{Query, projects, read, write};
use serde_json::{Value, json};
use tempfile::TempDir;

const PNG: [u8; 16] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52,
];

struct Project {
    env: Env,
    _dir: TempDir,
    root: String,
}

fn project() -> Project {
    let env = Env::new();
    let (dir, root) = folder();
    env.register(&root);
    Project {
        env,
        _dir: dir,
        root,
    }
}

fn encode(value: &str) -> String {
    value.bytes().map(|b| format!("%{b:02X}")).collect()
}

impl Project {
    fn query(&self, path: &str) -> Query {
        let raw = format!("cwd={}&path={}", encode(&self.root), encode(path));
        Query::of(Some(&raw))
    }

    fn save(&self, over: Value) -> Reply {
        let mut request = json!({ "cwd": self.root, "content": "kept text" });
        for (key, value) in over.as_object().unwrap() {
            request[key] = value.clone();
        }
        let confirms = FsConfirms::default();
        write::save(
            &self.env.ctx(),
            &confirms,
            None,
            request.to_string().as_bytes(),
        )
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(Path::new(&self.root).join(name)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        Path::new(&self.root).join(name).exists()
    }
}

// ── The tree ────────────────────────────────────────────────────────────────

fn paths(root: &str, nodes: &Value, out: &mut Vec<String>) {
    for node in nodes.as_array().into_iter().flatten() {
        let path = node["path"].as_str().unwrap();
        out.push(path.strip_prefix(&format!("{root}/")).unwrap().to_string());
        paths(root, &node["children"], out);
    }
}

#[tokio::test]
async fn the_tree_lists_folders_first_without_generated_bulk() {
    let p = project();
    for f in [
        "b.ts",
        "a.ts",
        "src/we\"ird \\ na\tme.ts",
        "src/ă.md",
        "zeta/x",
        "node_modules/m/i.js",
        "graphify-out/graph.json",
        "graphify-out/cache/c",
        ".marvin/memory.md",
        ".marvin/worktrees/tab/a.ts",
        ".claude/skills/s.md",
        ".claude/worktrees/w/a.ts",
    ] {
        put(&p.root, f, "x");
    }
    fs::create_dir(format!("{}/empty", p.root)).unwrap();
    symlink(std::env::temp_dir(), format!("{}/link", p.root)).unwrap();
    let walks = read::Walks::default();
    let query = Query::of(Some(&format!("cwd={}", encode(&p.root))));
    let reply = read::tree(p.env.arc(), &walks, query).await;
    let answer = body(&reply);
    let mut got = Vec::new();
    paths(&p.root, &answer["tree"], &mut got);
    assert_eq!(
        got,
        [
            ".claude",
            ".claude/skills",
            ".claude/skills/s.md",
            ".marvin",
            ".marvin/memory.md",
            "empty",
            "graphify-out",
            "graphify-out/graph.json",
            "src",
            "src/ă.md",
            "src/we\"ird \\ na\tme.ts",
            "zeta",
            "zeta/x",
            "a.ts",
            "b.ts",
        ]
    );
    assert_eq!(answer["root"], p.root.as_str());
    assert_eq!(answer["truncated"], false);
    assert_eq!(answer["count"], got.len());
}

#[tokio::test]
async fn trees_asked_for_together_are_one_answer_and_a_gone_client_leaves_none() {
    let p = project();
    put(&p.root, "src/a.ts", "x");
    let walks = read::Walks::default();
    let query = || Query::of(Some(&format!("cwd={}", encode(&p.root))));
    let (a, b, c) = tokio::join!(
        read::tree(p.env.arc(), &walks, query()),
        read::tree(p.env.arc(), &walks, query()),
        read::tree(p.env.arc(), &walks, query()),
    );
    assert_eq!(a.body, b.body);
    assert_eq!(b.body, c.body);
    // A client that goes away drops the future; the next one is served.
    let gone = read::tree(p.env.arc(), &walks, query());
    let _ = tokio::time::timeout(std::time::Duration::from_millis(5), gone).await;
    assert_eq!(read::tree(p.env.arc(), &walks, query()).await.body, a.body);
}

// ── Viewing a temp file ─────────────────────────────────────────────────────

#[test]
fn content_shows_a_temp_capture_read_only_and_a_project_file_writable() {
    let p = project();
    let (_shots, shots) = folder();
    let capture = format!("{shots}/capture.png");
    fs::write(&capture, PNG).unwrap();
    put(&p.root, "inside.txt", "hello");
    let ctx = p.env.ctx();
    let shown = read::content(&ctx, &p.query(&capture));
    assert_eq!(shown.status, 200);
    let shown = body(&shown);
    assert_eq!(shown["binary"], true);
    assert_eq!(shown["readOnly"], true);
    assert_eq!(shown["size"], PNG.len());
    let inside = read::content(&ctx, &p.query("inside.txt"));
    assert_eq!(body(&inside)["readOnly"], false);
}

#[test]
fn content_and_raw_refuse_what_is_outside_project_and_temp() {
    let p = project();
    let (_shots, shots) = folder();
    // Outside the project and under no temp root, wherever this checkout lies.
    let target = "/etc/hosts".to_owned();
    let ctx = p.env.ctx();
    let refused = read::content(&ctx, &p.query(&target));
    assert_eq!(refused.status, 400);
    let refused = body(&refused);
    assert_eq!(refused["error"], "path-escapes-cwd");
    let message = format!("This file is outside the project, so MARVIN does not open it: {target}");
    assert_eq!(refused["message"], message.as_str());
    let raw = read::raw(&ctx, &p.query(&target));
    assert_eq!(raw.status, 400);
    assert!(
        body(&raw)["message"]
            .as_str()
            .unwrap()
            .contains("outside the project")
    );

    let link = format!("{shots}/passwd.png");
    symlink("/etc/passwd", &link).unwrap();
    let linked = read::content(&ctx, &p.query(&link));
    assert_eq!(linked.status, 400);
    assert_eq!(body(&linked)["error"], "symlink-rejected");
    let walk = format!("{shots}/../../../../../../etc/passwd");
    assert_eq!(read::content(&ctx, &p.query(&walk)).status, 400);
    fs::create_dir(format!("{shots}/d")).unwrap();
    assert_eq!(
        read::content(&ctx, &p.query(&format!("{shots}/d"))).status,
        400
    );
}

#[test]
fn raw_serves_only_previewable_types_and_save_never_writes_a_temp_file() {
    let p = project();
    let (_shots, shots) = folder();
    let capture = format!("{shots}/capture.png");
    fs::write(&capture, PNG).unwrap();
    let ctx = p.env.ctx();
    let image = read::raw(&ctx, &p.query(&capture));
    assert_eq!(image.status, 200);
    assert!(
        image
            .headers
            .iter()
            .any(|(n, v)| *n == "content-type" && v == "image/png")
    );
    assert_eq!(image.body, PNG);
    let notes = put(&shots, "notes.txt", "x");
    assert_eq!(read::raw(&ctx, &p.query(&notes)).status, 415);
    let saved = p.save(json!({ "path": capture, "content": "overwritten" }));
    assert!(saved.status >= 400);
    assert_eq!(fs::read(&capture).unwrap(), PNG);
}

// ── Saving a deleted file ───────────────────────────────────────────────────

#[test]
fn a_deleted_file_needs_a_literal_recreate() {
    let p = project();
    let plain = p.save(json!({ "path": "gone.txt", "expectedMtime": 1 }));
    assert_eq!(plain.status, 404);
    assert_eq!(body(&plain)["error"], "not-found");
    assert!(!p.exists("gone.txt"));
    assert_eq!(
        p.save(json!({ "path": "gone.txt", "recreate": "true" }))
            .status,
        404
    );
    let back = p.save(json!({ "path": "gone.txt", "expectedMtime": 1, "recreate": true }));
    assert_eq!(back.status, 200);
    assert_eq!(p.read("gone.txt"), "kept text");
    let deep = p.save(json!({ "path": "a/b/gone.txt", "recreate": true }));
    assert_eq!(deep.status, 200);
    assert_eq!(p.read("a/b/gone.txt"), "kept text");
}

#[test]
fn recreate_never_overwrites() {
    let p = project();
    put(&p.root, "back.txt", "someone else's");
    let stale = p.save(json!({ "path": "back.txt", "expectedMtime": 1, "recreate": true }));
    assert_eq!(stale.status, 409);
    assert_eq!(body(&stale)["error"], "stale");
    assert_eq!(
        p.save(json!({ "path": "back.txt", "recreate": true }))
            .status,
        409
    );
    assert_eq!(p.read("back.txt"), "someone else's");
}

#[test]
fn recreate_stays_inside_the_project() {
    let p = project();
    let (_out, outside) = folder();
    let name = outside.rsplit('/').next().unwrap();
    let walk = p.save(json!({ "path": format!("../{name}/x.txt"), "recreate": true }));
    assert_eq!(walk.status, 400);
    assert_eq!(body(&walk)["error"], "path-escapes-cwd");
    let absolute = p.save(json!({ "path": format!("{outside}/x.txt"), "recreate": true }));
    assert_eq!(absolute.status, 400);
    symlink(&outside, format!("{}/link", p.root)).unwrap();
    for target in ["link/x.txt", "link/deeper/x.txt"] {
        let reply = p.save(json!({ "path": target, "recreate": true }));
        assert_eq!(reply.status, 400);
        assert_eq!(body(&reply)["error"], "symlink-escapes-cwd");
    }
    assert!(!Path::new(&outside).join("x.txt").exists());
    assert!(!Path::new(&outside).join("deeper").exists());
}

#[test]
fn recreate_follows_no_dangling_link() {
    let p = project();
    let (_out, outside) = folder();
    symlink(
        format!("{outside}/not-there"),
        format!("{}/dangling", p.root),
    )
    .unwrap();
    let parent = p.save(json!({ "path": "dangling/x.txt", "recreate": true }));
    assert_eq!(parent.status, 400);
    assert_eq!(body(&parent)["error"], "symlink-rejected");
    assert!(!Path::new(&outside).join("not-there").exists());
    symlink(
        format!("{outside}/victim.txt"),
        format!("{}/gone.txt", p.root),
    )
    .unwrap();
    let target = p.save(json!({ "path": "gone.txt", "recreate": true }));
    assert_eq!(target.status, 400);
    assert_eq!(body(&target)["error"], "symlink-rejected");
    assert!(!Path::new(&outside).join("victim.txt").exists());
}

#[test]
fn recreate_keeps_the_deny_list_and_the_confirm() {
    let p = project();
    let git = p.save(json!({ "path": ".git/hooks/pre-commit", "recreate": true }));
    assert_eq!(git.status, 403);
    assert!(!p.exists(".git"));
    let secret = p.save(json!({ "path": "conf/.env", "recreate": true }));
    assert_eq!(secret.status, 409);
    assert_eq!(body(&secret)["error"], "needs-confirm");
    assert!(!p.exists("conf"));
}

#[test]
fn a_write_that_is_not_permitted_names_the_system_code() {
    let p = project();
    let locked = format!("{}/locked", p.root);
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let reply = p.save(json!({ "path": "locked/x.txt", "recreate": true }));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    // Root may write anywhere.
    if reply.status != 200 {
        assert_eq!(reply.status, 500);
        let reply = body(&reply);
        assert_eq!(reply["code"], "EACCES");
        assert!(reply["detail"].as_str().unwrap().contains("EACCES"));
    }
}

// ── The Trash, never the real one ───────────────────────────────────────────

#[test]
fn delete_to_trash_hands_the_stub_literal_paths_after_the_confirm() {
    let p = project();
    let ctx = p.env.ctx();
    fs::write(
        &ctx.trash,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$HOME/trashed\"\n",
    )
    .unwrap();
    fs::set_permissions(&ctx.trash, fs::Permissions::from_mode(0o755)).unwrap();
    put(&p.root, "app/[id]/page.tsx", "x");
    put(&p.root, "app/i/page.tsx", "y");
    let confirms = FsConfirms::default();
    let request = json!({ "cwd": p.root, "paths": ["app/[id]/page.tsx"], "mode": "trash" });
    let request = request.to_string();
    let op = json!({ "kind": "delete-trash", "paths": ["app/[id]/page.tsx"] });
    let asked = json!({ "cwd": p.root, "op": op }).to_string();
    let minted = body(&write::confirm(&ctx, &confirms, asked.as_bytes()));
    let token = minted["token"].as_str();
    let done = write::delete(&ctx, &confirms, token, request.as_bytes());
    assert_eq!(done.status, 200);
    let trashed = fs::read_to_string(format!("{}/trashed", ctx.home)).unwrap();
    assert_eq!(trashed, format!("{}/app/[id]/page.tsx\n", p.root));
}

#[test]
fn a_project_is_not_added_to_a_list_that_cannot_be_read() {
    let p = project();
    let (_dir, other) = folder();
    let ctx = p.env.ctx();
    let list = ctx.data_dir.projects();
    let allow = |mode| fs::set_permissions(&list, fs::Permissions::from_mode(mode)).unwrap();
    let before = fs::read(&list).unwrap();
    let wanted = json!({"workDir": other}).to_string();
    allow(0o000);
    let refused = projects::add(&ctx, wanted.as_bytes()).unwrap();
    allow(0o600);
    assert_eq!(refused.status, 500);
    let said = body(&refused)["error"].as_str().unwrap().to_string();
    assert!(said.contains("MARVIN has no permission"), "{said}");
    assert_eq!(fs::read(&list).unwrap(), before);
    assert_eq!(projects::add(&ctx, wanted.as_bytes()).unwrap().status, 200);
}

#[test]
fn a_list_that_says_nothing_is_not_shown_as_an_empty_one() {
    let p = project();
    let ctx = p.env.ctx();
    let shown = || body(&projects::list(&ctx).unwrap());
    assert_eq!(shown().get("problem"), None);
    let list = ctx.data_dir.projects();
    let held = fs::read(&list).unwrap();
    for damaged in ["{cut", r#"{"projects": 7}"#] {
        fs::write(&list, damaged).unwrap();
        let now = shown();
        assert_eq!(now["projects"], json!([]));
        let said = now["problem"].as_str().unwrap();
        assert!(
            said.starts_with("The list of projects is damaged"),
            "{said}"
        );
    }
    fs::write(&list, held).unwrap();
    fs::set_permissions(&list, fs::Permissions::from_mode(0o000)).unwrap();
    let now = shown();
    let refused = projects::set_active(&ctx, br#"{"id":"x"}"#).unwrap();
    fs::set_permissions(&list, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(now["problem"].as_str().unwrap().contains("not lost"));
    // Not "Unknown project id": nobody knows.
    assert_eq!(refused.status, 500);
    assert_eq!(body(&refused)["error"], now["problem"]);
    assert_eq!(shown()["projects"].as_array().unwrap().len(), 1);
}
