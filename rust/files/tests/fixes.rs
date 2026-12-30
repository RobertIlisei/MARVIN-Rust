//! `files-git-paths.test.ts`, `projects-writes.test.ts` and the newer cases of
//! `files-tree-route.test.ts` and `git-route-errors.test.ts`, on the handlers
//! the front door calls.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use common::{Env, body, folder, git, put};
use marvin_files::fs_write_confirm_registry::FsConfirms;
use marvin_files::projects::{add_project, list_projects, set_active_project_id};
use marvin_files::reply::Reply;
use marvin_files::routes::{Query, git as routes, read, write};
use serde_json::{Value, json};
use tempfile::TempDir;

const NAMES: [&str; 6] = ["[id].txt", "a*", "{x,y}", "!y", "(group)", "q?"];
const NEIGHBOURS: [&str; 4] = ["i.txt", "ab", "x", "qq"];

struct Repo {
    env: Env,
    _dir: TempDir,
    root: String,
}

fn repo() -> Repo {
    let env = Env::new();
    let (dir, root) = folder();
    env.register(&root);
    let repo = Repo {
        env,
        _dir: dir,
        root,
    };
    repo.git(&["init", "-q", "-b", "main"]);
    repo.git(&["config", "user.email", "t@x"]);
    repo.git(&["config", "user.name", "t"]);
    for name in NAMES.iter().chain(&NEIGHBOURS) {
        put(&repo.root, name, "a0\n");
    }
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "init"]);
    repo
}

fn encode(value: &str) -> String {
    value.bytes().map(|b| format!("%{b:02X}")).collect()
}

impl Repo {
    fn git(&self, args: &[&str]) -> String {
        git(&self.env, &self.root, args)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(Path::new(&self.root).join(name)).unwrap()
    }

    fn change(&self) {
        for name in NAMES.iter().chain(&NEIGHBOURS) {
            put(&self.root, name, "a1\n");
        }
    }

    fn changed(&self) -> Vec<String> {
        let out = Command::new("git")
            .args(["status", "--porcelain", "-z"])
            .current_dir(&self.root)
            .env_clear()
            .envs(self.env.ctx().env)
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        text.split('\0')
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn query(&self, extra: &str) -> Query {
        Query::of(Some(&format!("cwd={}{extra}", encode(&self.root))))
    }

    fn request(&self, token: Option<String>, mut body: Value) -> routes::Request {
        body["cwd"] = json!(self.root);
        routes::Request {
            ctx: self.env.arc(),
            confirms: Default::default(),
            token,
            body: body.to_string().into_bytes(),
        }
    }

    /// A git mutation with the confirm card clicked, when the route asks.
    async fn mutate(&self, kind: &str, op: Value) -> Reply {
        let confirms = marvin_policy::git_write_confirm_registry::ConfirmRegistry::default();
        let send = |token: Option<String>| {
            let mut request = self.request(token, op.clone());
            request.confirms = confirms.clone();
            async move {
                match kind {
                    "stage" => routes::stage(request).await,
                    "unstage" => routes::unstage(request).await,
                    "discard" => routes::discard(request).await,
                    "commit" => routes::commit(request).await,
                    _ => routes::branch_delete(request).await,
                }
            }
        };
        let first = send(None).await;
        if body(&first)["error"] != "needs-confirm" {
            return first;
        }
        let mut wanted = op.clone();
        wanted["kind"] = json!(kind);
        let mut request = self.request(None, json!({ "op": wanted }));
        request.confirms = confirms.clone();
        let minted = body(&routes::confirm(request).await);
        send(Some(minted["token"].as_str().unwrap().to_string())).await
    }
}

#[tokio::test]
async fn stage_unstage_and_discard_touch_the_named_file_only() {
    for name in NAMES {
        let r = repo();
        r.change();
        assert_eq!(
            r.mutate("stage", json!({ "paths": [name] })).await.status,
            200
        );
        let staged: Vec<_> = r
            .changed()
            .into_iter()
            .filter(|l| l.starts_with("M "))
            .collect();
        assert_eq!(staged, [format!("M  {name}")]);
        r.git(&["add", "-A"]);
        assert_eq!(
            r.mutate("unstage", json!({ "paths": [name] })).await.status,
            200
        );
        let loose: Vec<_> = r
            .changed()
            .into_iter()
            .filter(|l| l.starts_with(" M"))
            .collect();
        assert_eq!(loose, [format!(" M {name}")]);
        let op = json!({ "paths": [name], "mode": "working" });
        assert_eq!(r.mutate("discard", op).await.status, 200);
        assert_eq!(r.read(name), "a0\n");
        for n in NEIGHBOURS {
            assert_eq!(r.read(n), "a1\n", "{name} reached {n}");
        }
    }
}

#[tokio::test]
async fn an_untracked_discard_diff_and_log_take_the_name_literally() {
    let r = repo();
    r.change();
    put(&r.root, "new*", "n\n");
    put(&r.root, "newer", "n\n");
    let op = json!({ "paths": ["new*"], "mode": "untracked" });
    assert_eq!(r.mutate("discard", op).await.status, 200);
    assert!(!Path::new(&r.root).join("new*").exists());
    assert!(Path::new(&r.root).join("newer").exists());
    let query = format!("&path={}", encode("a*"));
    let diff = body(&routes::diff(r.env.arc(), r.query(&query)).await);
    assert_eq!(
        diff["diff"]
            .as_str()
            .unwrap()
            .matches("diff --git ")
            .count(),
        1
    );
    r.git(&["commit", "-qm", "only the neighbour", "--", "ab"]);
    let log = body(&routes::log(r.env.arc(), r.query(&query)).await);
    assert_eq!(log["commits"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_path_outside_the_repository_and_an_empty_commit_answer_plainly() {
    let r = repo();
    let outside = json!({ "error": "path-outside-repository", "reason": "That path is outside the repository.", "message": "That path is outside the repository." });
    let diff = routes::diff(
        r.env.arc(),
        r.query(&format!("&path={}", encode("../o.txt"))),
    )
    .await;
    assert_eq!((diff.status, body(&diff)), (400, outside.clone()));
    for (kind, op) in [
        ("stage", json!({ "paths": ["/etc/hosts"] })),
        ("unstage", json!({ "paths": ["../o.txt"] })),
        (
            "discard",
            json!({ "paths": ["../o.txt"], "mode": "staged" }),
        ),
    ] {
        let reply = r.mutate(kind, op).await;
        assert_eq!(
            (reply.status, body(&reply)),
            (400, outside.clone()),
            "{kind}"
        );
    }
    for dirty in [false, true] {
        if dirty {
            r.change();
        }
        let reply = r.mutate("commit", json!({ "message": "m" })).await;
        let said = json!({ "error": "nothing-to-commit", "reason": "Nothing is staged to commit.", "message": "Nothing is staged to commit." });
        assert_eq!((reply.status, body(&reply)), (409, said));
    }
}

#[tokio::test]
async fn a_branch_another_worktree_holds_is_named() {
    let r = repo();
    let (_elsewhere, path) = folder();
    let tree = format!("{path}/held");
    r.git(&["worktree", "add", "-q", "-b", "held", &tree]);
    for force in [false, true] {
        let reply = r
            .mutate("branch-delete", json!({ "name": "held", "force": force }))
            .await;
        assert_eq!(reply.status, 409);
        assert_eq!(
            body(&reply),
            json!({
                "error": "branch-in-other-worktree",
                "reason": "That branch is checked out in another worktree. Remove the worktree or switch it to another branch first.",
                "name": "held",
            })
        );
    }
}

#[tokio::test]
async fn status_answers_names_as_they_are_on_disk() {
    let r = repo();
    for name in ["ăîț é.md", "say \"hi\".txt", "x -> y"] {
        put(&r.root, name, "n\n");
    }
    r.git(&["mv", "ab", "după.txt"]);
    put(&r.root, "i.txt", "a1\n");
    let answer = body(&read::status(r.env.arc(), r.query("")).await);
    let prefix = format!("{}/", r.root);
    let got: Vec<(String, String)> = answer["status"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(p, xy)| {
            (
                p.strip_prefix(&prefix).unwrap().to_string(),
                xy.as_str().unwrap().to_string(),
            )
        })
        .collect();
    let mut want = [
        ("ăîț é.md", "??"),
        ("say \"hi\".txt", "??"),
        ("x -> y", "??"),
        ("după.txt", "R"),
        ("i.txt", "M"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .to_vec();
    let mut got = got;
    got.sort();
    want.sort();
    assert_eq!(got, want);
}

fn depth_of(nodes: &Value) -> usize {
    nodes.as_array().map_or(0, |list| {
        list.iter()
            .map(|n| 1 + depth_of(&n["children"]))
            .max()
            .unwrap_or(0)
    })
}

#[tokio::test]
async fn a_nonsense_depth_keeps_the_default() {
    let r = repo();
    put(&r.root, "1/2/3/4/5/6/7/8/9/10/11/12/13/deep.ts", "x");
    let at = async |query: &str| {
        let walks = read::Walks::default();
        let reply = read::tree(r.env.arc(), &walks, r.query(query)).await;
        depth_of(&body(&reply)["tree"])
    };
    let usual = at("").await;
    for bad in ["NaN", "abc", "Infinity", "-1", "1.5", "", "%20"] {
        assert_eq!(at(&format!("&depth={bad}")).await, usual, "depth={bad}");
    }
    assert!(at("&depth=2").await < usual);
    assert!(at("&depth=20").await > usual);
}

#[test]
fn names_that_start_with_two_dots_are_in_the_project_and_the_way_out_stays_shut() {
    let r = repo();
    let ctx = r.env.ctx();
    let confirms = FsConfirms::default();
    let create = |path: &str, kind: &str| {
        let request = json!({ "cwd": r.root, "path": path, "kind": kind, "content": "x" });
        write::create(&ctx, &confirms, None, request.to_string().as_bytes()).status
    };
    assert_eq!(create("..notes", "dir"), 200);
    assert_eq!(create("..notes/...more", "file"), 200);
    let query = r.query(&format!("&path={}", encode("..notes/...more")));
    assert_eq!(read::content(&ctx, &query).status, 200);
    let inside = format!("{}/../x", r.root);
    for target in ["..", "../x", "..notes/../..", "..notes/../../x", &inside] {
        assert_eq!(create(target, "file"), 400, "{target}");
    }
}

#[test]
fn a_string_where_a_list_is_expected_is_refused() {
    let r = repo();
    put(&r.root, "a", "n\n");
    put(&r.root, "b", "n\n");
    for (op, field) in [
        (json!({ "kind": "move", "from": "ab", "to": "." }), "from"),
        (json!({ "kind": "delete-trash", "paths": "ab" }), "paths"),
        (
            json!({ "kind": "delete-permanent", "paths": "ab" }),
            "paths",
        ),
        (json!({ "kind": "delete-permanent", "paths": [1] }), "paths"),
        (json!({ "kind": "delete-permanent" }), "paths"),
    ] {
        let request = json!({ "cwd": r.root, "op": op });
        let reply = write::confirm(
            &r.env.ctx(),
            &FsConfirms::default(),
            request.to_string().as_bytes(),
        );
        assert_eq!(reply.status, 400, "{op}");
        assert_eq!(
            body(&reply),
            json!({ "error": format!("{field}: not-a-list-of-paths") })
        );
    }
}

#[test]
fn writers_that_do_not_share_a_process_lock_keep_every_entry() {
    let env = Env::new();
    let data = env.ctx().data_dir;
    // Each thread stands for a process: only the lock file is between them.
    std::thread::scope(|scope| {
        for tag in ["a", "b", "c", "d"] {
            let data = &data;
            scope.spawn(move || {
                for i in 0..40 {
                    add_project(data, None, &format!("/w/{tag}-{i}")).unwrap();
                }
            });
        }
    });
    assert_eq!(list_projects(&data).unwrap().len(), 160);
}

#[test]
fn the_registry_is_replaced_in_one_step_and_a_dead_lock_is_taken_over() {
    use std::os::unix::fs::MetadataExt;
    let env = Env::new();
    let data = env.ctx().data_dir;
    add_project(&data, None, "/w/one").unwrap();
    set_active_project_id(&data, &json!("w-one")).unwrap();
    let ino = |name: &str| fs::metadata(data.0.join(name)).unwrap().ino();
    let before = (ino("projects.json"), ino("active-project.json"));
    let lock = data.0.join("projects.json.lock");
    fs::write(&lock, "1").unwrap();
    let old = SystemTime::now() - Duration::from_secs(60);
    fs::File::options()
        .write(true)
        .open(&lock)
        .unwrap()
        .set_modified(old)
        .unwrap();
    add_project(&data, None, "/w/two").unwrap();
    set_active_project_id(&data, &Value::Null).unwrap();
    assert!(ino("projects.json") != before.0 && ino("active-project.json") != before.1);
    let mut names: Vec<_> = fs::read_dir(&data.0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["active-project.json", "projects.json"]);
}

/// ADR-0012: the screens show the change itself, and no program which the
/// repository names runs for it.
#[tokio::test]
async fn a_look_at_the_changes_runs_no_program_of_the_repository() {
    let r = repo();
    let ran = Path::new(&r.root).join(".git/ran");
    let program = put(
        &r.root,
        ".git/program",
        format!("#!/bin/sh\ntouch '{}'\ncat\n", ran.display()),
    );
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&program, mode).unwrap();
    put(&r.root, ".git/info/attributes", "* filter=f diff=d\n");
    for name in ["filter.f.clean", "diff.d.textconv", "diff.external"] {
        r.git(&["config", name, &program]);
    }
    r.change();
    let query = |mode: &str| r.query(&format!("&path=ab&mode={mode}"));
    for mode in ["working", "head"] {
        let diff = body(&routes::diff(r.env.arc(), query(mode)).await);
        assert!(
            diff["diff"].as_str().unwrap().contains("\n-a0\n+a1\n"),
            "{diff}"
        );
    }
    let status = body(&routes::status(r.env.arc(), r.query(""), None).await);
    assert!(status.to_string().contains("\"ab\""), "{status}");
    routes::log(r.env.arc(), r.query("&path=ab")).await;
    assert!(!ran.exists());
}
