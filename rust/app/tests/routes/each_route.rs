//! The routes no other test calls over HTTP, one family a test: that the path
//! leads to its handler, and that the handler gets what the request says. What
//! the handlers do in detail is tested in their own crates.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use marvin_base::projects::{NO_CONVERSATION, NOT_OPENED};
use serde_json::{Value, json};

use super::user_key::{HEADER, KEY};
use super::{Door, World, start_as, world};

struct Calls {
    world: World,
    door: Door,
}

/// An engine that may run turns, with the user's key, over a git project that
/// has a remote beside it.
async fn calls(extra: &[(&str, &str)]) -> Calls {
    let world = world();
    std::fs::write(
        world.home.join(".gitconfig"),
        "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n",
    )
    .unwrap();
    std::fs::create_dir(world.project.join("src")).unwrap();
    write(&world, "src/main.txt", "alpha\nbeta\n");
    write(&world, ".gitignore", ".marvin/\n");
    let remote = world.home.with_file_name("remote.git");
    git(
        &world,
        &["init", "-q", "--bare", &remote.display().to_string()],
    );
    git(&world, &["init", "-q"]);
    git(&world, &["add", "."]);
    git(&world, &["commit", "-qm", "first"]);
    git(
        &world,
        &["remote", "add", "origin", &remote.display().to_string()],
    );
    git(&world, &["push", "-qu", "origin", "main"]);
    let mut env = vec![("MARVIN_RUST_ALLOW_TURNS", "1")];
    env.extend_from_slice(extra);
    let door = start_as(&world, &env, Some(KEY)).await;
    Calls { world, door }
}

fn write(world: &World, path: &str, text: &str) {
    std::fs::write(world.project.join(path), text).unwrap();
}

fn git(world: &World, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(&world.project)
        .env("HOME", &world.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

impl Calls {
    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let method = method.parse().unwrap();
        let mut request = self
            .door
            .client
            .request(method, self.door.at(path))
            .header("x-marvin-client", "1")
            .header("x-marvin-supervisor-token", self.door.token(&self.world))
            .header(HEADER, KEY);
        if let Some(body) = body {
            request = request
                .header("content-type", "application/json")
                .body(body.to_string());
        }
        let answer = request.send().await.unwrap();
        let status = answer.status().as_u16();
        let text = answer.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(text.into()))
    }

    /// A read about the project, named as `key`.
    async fn read(&self, path: &str, key: &str) -> Value {
        let mark = if path.contains('?') { '&' } else { '?' };
        let path = format!("{path}{mark}{key}={}", self.world.project.display());
        let (status, said) = self.send("GET", &path, None).await;
        assert_eq!(status, 200, "{path}: {said}");
        said
    }

    /// A change in the project: `cwd` is added.
    async fn change(&self, path: &str, mut body: Value) -> (u16, Value) {
        body["cwd"] = self.world.project.to_str().into();
        self.send("POST", path, Some(&body)).await
    }

    async fn changed(&self, path: &str, body: Value) -> Value {
        let (status, said) = self.change(path, body.clone()).await;
        assert_eq!(
            (status, &said["ok"]),
            (200, &json!(true)),
            "{path} {body}: {said}"
        );
        said
    }

    async fn refused(&self, method: &str, path: &str, body: Option<Value>, want: (u16, &str)) {
        let (status, said) = self.send(method, path, body.as_ref()).await;
        assert_eq!(
            (status, said["error"].as_str()),
            (want.0, Some(want.1)),
            "{method} {path}"
        );
    }

    fn holds(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.world.project.join(path)).ok()
    }
}

#[tokio::test]
async fn the_file_routes_read_the_project() {
    // The stand-in for `open` writes down what it was asked to show.
    let bin = tempfile::tempdir().unwrap();
    let out = bin.path().canonicalize().unwrap().join("shown");
    let script = format!(
        "#!/bin/sh\necho \"$@\" >'{0}.part'; mv '{0}.part' '{0}'\n",
        out.display()
    );
    let open = bin.path().join("open");
    std::fs::write(&open, script).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let c = calls(&[("PATH", &path)]).await;
    let project = c.world.project.display().to_string();
    write(&c.world, "src/main.txt", "alpha\nbeta\ngamma\n");
    let png = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0xff];
    std::fs::write(c.world.project.join("dot.png"), png).unwrap();

    let raw = |file: &str| format!("/api/files/raw?cwd={project}&path={file}");
    let picture = c
        .door
        .client
        .get(c.door.at(&raw("dot.png")))
        .send()
        .await
        .unwrap();
    assert_eq!(picture.headers()["content-type"], "image/png");
    assert_eq!(picture.bytes().await.unwrap(), png.as_slice());
    c.refused("GET", &raw("src/main.txt"), None, (415, "unsupported-mime"))
        .await;

    let found = c.read("/api/files/search?q=beta", "cwd").await;
    let line = json!({"line": 2, "col": 1, "text": "beta"});
    assert_eq!(
        found["results"],
        json!([{"file": "src/main.txt", "matches": [line]}])
    );

    let status = c.read("/api/files/status", "cwd").await;
    assert_eq!(
        (&status["isGit"], &status["branch"]),
        (&json!(true), &json!("main"))
    );
    let marks = json!({format!("{project}/src/main.txt"): "M", format!("{project}/dot.png"): "??"});
    assert_eq!(status["status"], marks);

    let tree = c.read("/api/files/tree?depth=1", "cwd").await;
    let names = tree["tree"].as_array().unwrap().iter().map(|n| &n["name"]);
    assert!(
        names.clone().any(|n| n == "src") && names.clone().any(|n| n == "dot.png"),
        "{tree}"
    );

    let text = c.read("/api/files/content?path=src/main.txt", "cwd").await;
    assert_eq!(text["content"], "alpha\nbeta\ngamma\n", "{text}");
    let away = format!("/api/files/content?cwd={project}&path=../away");
    c.refused("GET", &away, None, (400, "path-escapes-cwd"))
        .await;

    c.changed("/api/files/reveal", json!({"path": "src/main.txt"}))
        .await;
    super::until("the file is shown", || out.exists()).await;
    let asked = std::fs::read_to_string(&out).unwrap();
    assert_eq!(asked.trim(), format!("-R {project}/src/main.txt"));
    let no_path = Some(json!({"cwd": project}));
    c.refused(
        "POST",
        "/api/files/reveal",
        no_path,
        (400, "cwd and path required"),
    )
    .await;
}

#[tokio::test]
async fn the_file_routes_change_the_project() {
    let c = calls(&[]).await;
    c.changed(
        "/api/files/write/create",
        json!({"path": "made", "kind": "dir"}),
    )
    .await;
    let file = json!({"path": "made/a.txt", "kind": "file", "content": "a\n"});
    c.changed("/api/files/write/create", file.clone()).await;
    let (status, again) = c.change("/api/files/write/create", file).await;
    assert_eq!((status, &again["error"]), (409, &json!("exists")));

    c.changed(
        "/api/files/write/save",
        json!({"path": "made/a.txt", "content": "ă 🙂\n"}),
    )
    .await;
    c.changed(
        "/api/files/write/rename",
        json!({"from": "made/a.txt", "to": "made/b.txt"}),
    )
    .await;
    assert_eq!(c.holds("made/b.txt").as_deref(), Some("ă 🙂\n"));
    c.changed(
        "/api/files/write/move",
        json!({"from": ["made/b.txt"], "to": "src"}),
    )
    .await;
    assert_eq!((c.holds("made/b.txt"), c.holds("made/a.txt")), (None, None));
    assert_eq!(c.holds("src/b.txt").as_deref(), Some("ă 🙂\n"));

    let part = |name: &str, more: &str, text: &str| {
        format!("--cut\r\nContent-Disposition: form-data; name=\"{name}\"{more}\r\n\r\n{text}\r\n")
    };
    let project = c.world.project.display().to_string();
    let body = part("cwd", "", &project)
        + &part("destDir", "", "src")
        + &part("file", "; filename=\"up.txt\"", "sent ü\n")
        + "--cut--\r\n";
    let sent = c.door.client.post(c.door.at("/api/files/write/upload"));
    let sent = sent
        .header("x-marvin-client", "1")
        .header("content-type", "multipart/form-data; boundary=cut")
        .body(body);
    let said: Value =
        serde_json::from_str(&sent.send().await.unwrap().text().await.unwrap()).unwrap();
    assert_eq!(said["uploaded"][0]["name"], "up.txt", "{said}");
    assert_eq!(c.holds("src/up.txt").as_deref(), Some("sent ü\n"));
}

#[tokio::test]
async fn the_git_routes_read_the_repository() {
    let c = calls(&[]).await;
    git(&c.world, &["branch", "side"]);
    write(&c.world, "src/main.txt", "alpha\nbeta\nkept aside\n");
    git(&c.world, &["stash", "push", "-qm", "an invented stash"]);
    write(&c.world, "src/new.txt", "new\n");
    let head = git(&c.world, &["rev-parse", "HEAD"]);

    let status = c.read("/api/git/status", "cwd").await;
    assert_eq!(status["branch"]["oid"], json!(head), "{status}");
    assert_eq!(status["branch"]["upstream"], "origin/main");
    assert_eq!(status["files"][0]["path"], "src/new.txt");
    assert_eq!(status["files"][0]["entryType"], "untracked");

    write(&c.world, "src/main.txt", "alpha\nchanged\n");
    let diff = c.read("/api/git/diff?path=src/main.txt", "cwd").await;
    assert!(
        diff["diff"].as_str().unwrap().contains("+changed"),
        "{diff}"
    );
    let staged = "/api/git/diff?path=src/main.txt&mode=staged";
    assert_eq!(c.read(staged, "cwd").await["diff"], "");

    let log = c
        .read("/api/git/log?path=src/main.txt&limit=1", "cwd")
        .await;
    assert_eq!(log["commits"][0]["sha"], json!(head), "{log}");
    assert_eq!(log["commits"].as_array().unwrap().len(), 1);
    let none = c.read("/api/git/log?path=src/new.txt", "cwd").await;
    assert_eq!(none["commits"], json!([]));

    let graph = c.read("/api/git/graph", "cwd").await;
    let first = graph["commits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["sha"] == json!(head));
    let refs = first.unwrap()["refs"].as_array().unwrap();
    for want in ["main", "side", "origin/main"] {
        assert!(refs.contains(&json!(want)), "{want}: {graph}");
    }

    let branch = c.read("/api/git/branch", "cwd").await;
    let names = branch["locals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].clone());
    assert_eq!(branch["current"], "main");
    assert_eq!(
        names.collect::<Vec<_>>(),
        [json!("main"), json!("side")],
        "{branch}"
    );

    let repos = c.read("/api/git/repos", "cwd").await;
    assert_eq!(repos["repos"][0]["path"], json!(c.world.project), "{repos}");
    assert_eq!(repos["repos"][0]["dirtyCount"], 2);

    let stash = c.read("/api/git/stash", "cwd").await;
    assert_eq!(
        stash["entries"][0]["message"], "On main: an invented stash",
        "{stash}"
    );
}

#[tokio::test]
async fn the_git_routes_change_the_repository() {
    let c = calls(&[]).await;
    let at = |rev: &str| git(&c.world, &["log", "-1", "--format=%s", rev]);
    write(&c.world, "src/new.txt", "new\n");
    let paths = json!({"paths": ["src/new.txt"]});
    let staged = || git(&c.world, &["diff", "--cached", "--name-only"]);
    c.changed("/api/git/stage", paths.clone()).await;
    assert_eq!(staged(), "src/new.txt");
    c.changed("/api/git/unstage", paths.clone()).await;
    assert_eq!(staged(), "");
    c.changed("/api/git/stage", paths).await;
    c.changed("/api/git/commit", json!({"message": "second"}))
        .await;
    let (status, none) = c
        .change("/api/git/commit", json!({"message": "third"}))
        .await;
    assert_eq!((status, &none["error"]), (409, &json!("nothing-to-commit")));

    assert_eq!(
        (at("main"), at("origin/main")),
        ("second".into(), "first".into())
    );
    c.changed("/api/git/push", json!({})).await;
    let remote = c
        .world
        .home
        .with_file_name("remote.git")
        .display()
        .to_string();
    assert_eq!(
        git(
            &c.world,
            &["--git-dir", &remote, "log", "-1", "--format=%s", "main"]
        ),
        "second"
    );

    c.changed("/api/git/branch/create", json!({"name": "topic/new"}))
        .await;
    c.changed("/api/git/branch/switch", json!({"name": "topic/new"}))
        .await;
    assert_eq!(git(&c.world, &["branch", "--show-current"]), "topic/new");
    c.changed("/api/git/branch/switch", json!({"name": "main"}))
        .await;
    c.changed("/api/git/branch/delete", json!({"name": "topic/new"}))
        .await;
    assert_eq!(git(&c.world, &["branch", "--list", "topic/*"]), "");

    // Somebody else pushes; this checkout hears of it and takes it.
    let other = c.world.home.with_file_name("other").display().to_string();
    git(&c.world, &["clone", "-q", &remote, &other]);
    git(
        &c.world,
        &[
            "-C",
            &other,
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "theirs",
        ],
    );
    git(&c.world, &["-C", &other, "push", "-q"]);
    c.changed("/api/git/fetch", json!({})).await;
    assert_eq!(
        (at("main"), at("origin/main")),
        ("second".into(), "theirs".into())
    );
    c.changed("/api/git/pull", json!({"strategy": "ff-only"}))
        .await;
    assert_eq!(at("main"), "theirs");

    write(&c.world, "src/new.txt", "aside\n");
    c.changed(
        "/api/git/stash",
        json!({"action": "push", "message": "for later"}),
    )
    .await;
    assert_eq!(c.holds("src/new.txt").as_deref(), Some("new\n"));
    c.changed("/api/git/stash", json!({"action": "pop"})).await;
    assert_eq!(c.holds("src/new.txt").as_deref(), Some("aside\n"));
}

fn skill(folder: &Path, name: &str, about: &str) {
    std::fs::create_dir_all(folder.join(name)).unwrap();
    let text = format!("---\nname: {name}\ndescription: {about}\n---\n\n# {name}\n");
    std::fs::write(folder.join(name).join("SKILL.md"), text).unwrap();
}

#[tokio::test]
async fn the_library_routes_know_the_users_skills() {
    let c = calls(&[]).await;
    let own = c.world.home.join(".claude/skills");
    skill(&own, "say-hello", "An invented skill.");

    let skills = c.read("/api/skills", "workDir").await;
    let row = &skills["userGlobal"][0];
    assert_eq!(
        (&row["name"], &row["description"]),
        (&json!("say-hello"), &json!("An invented skill."))
    );

    let file = own.join("say-hello/SKILL.md").display().to_string();
    let (status, shown) = c
        .send("GET", &format!("/api/skills/content?path={file}"), None)
        .await;
    assert_eq!(status, 200, "{shown}");
    assert!(
        shown["content"]
            .as_str()
            .unwrap()
            .ends_with("# say-hello\n"),
        "{shown}"
    );
    let outside = c.world.home.join(".gitconfig").display().to_string();
    let (status, _) = c
        .send("GET", &format!("/api/skills/content?path={outside}"), None)
        .await;
    assert_eq!(status, 403);

    let work = c.world.project.display().to_string();
    let on = json!({"workDir": work, "enabled": ["say-hello"]});
    let (status, said) = c.send("POST", "/api/skills/enable", Some(&on)).await;
    assert_eq!(
        (status, &said["active"]),
        (200, &json!(["say-hello"])),
        "{said}"
    );

    let (_, listed) = c
        .send(
            "GET",
            &format!("/api/commands?projectId=p&workDir={work}"),
            None,
        )
        .await;
    let named = listed["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].clone());
    assert!(named.clone().any(|n| n == "say-hello"), "{listed}");
    c.refused("GET", "/api/commands", None, (400, "projectId is required"))
        .await;

    let made =
        json!({"workDir": work, "name": "made-here", "description": "Invented.", "body": "# M\n"});
    let (status, said) = c.send("POST", "/api/skills/scaffold", Some(&made)).await;
    assert_eq!(status, 200, "{said}");
    assert!(
        c.holds(".marvin/skills/made-here/SKILL.md")
            .unwrap()
            .contains("Invented.")
    );

    let later = json!({"workDir": work, "parkedNames": ["another"], "note": "later"});
    let (status, said) = c.send("POST", "/api/skills/park", Some(&later)).await;
    assert_eq!(status, 200, "{said}");
    assert!(
        c.holds(".marvin/skills.md")
            .unwrap()
            .contains("parked: another")
    );
    let (status, said) = c
        .send("DELETE", &format!("/api/skills/park?workDir={work}"), None)
        .await;
    assert_eq!((status, &said["removed"]), (200, &json!(true)), "{said}");
    c.refused(
        "POST",
        "/api/skills/add",
        Some(json!({})),
        (400, "`url` is required"),
    )
    .await;

    let plugins = c.read("/api/plugins", "workDir").await;
    assert_eq!(plugins["plugins"], json!([]));
    let none = json!({"workDir": work, "enabled": []});
    assert_eq!(c.send("POST", "/api/plugins", Some(&none)).await.0, 200);
}

#[tokio::test]
async fn the_settings_routes_read_and_keep_settings() {
    let c = calls(&[("ANTHROPIC_API_KEY", "")]).await;
    let (status, models) = c.send("GET", "/api/models", None).await;
    assert_eq!(
        (status, &models["source"]),
        (200, &json!("fallback")),
        "{models}"
    );
    assert_eq!(models["models"][0]["live"], false, "{models}");

    let kept = c.world.home.join(".marvin-rust/auth-config.json");
    let mode = |v: &(u16, Value)| (v.0, v.1["config"]["mode"].clone());
    assert_eq!(
        mode(&c.send("GET", "/api/auth/config", None).await),
        (200, Value::Null)
    );
    let cli = json!({"mode": "cli"});
    let saved = c.send("POST", "/api/auth/config", Some(&cli)).await;
    assert_eq!(mode(&saved), (200, json!("cli")));
    assert!(kept.exists());
    assert_eq!(
        mode(&c.send("GET", "/api/auth/config", None).await),
        (200, json!("cli"))
    );
    assert_eq!(
        mode(&c.send("DELETE", "/api/auth/config", None).await),
        (200, Value::Null)
    );
    assert!(!kept.exists());

    let place = c.world.project.display().to_string();
    let to = |url: &str| json!({"cwd": place, "apiKey": "invented-key", "apiUrl": url});
    c.refused(
        "POST",
        "/api/honeycomb/test",
        Some(json!({"cwd": place})),
        (404, "not-configured"),
    )
    .await;
    let foreign = Some(to("https://example.invalid"));
    c.refused(
        "POST",
        "/api/honeycomb/test",
        foreign,
        (400, "invalid-api-url"),
    )
    .await;

    let (_, none) = c.send("GET", "/api/projects/active", None).await;
    assert_eq!(none["id"], Value::Null, "{none}");
    let (status, set) = c
        .send("PUT", "/api/projects/active", Some(&json!({"id": "p"})))
        .await;
    assert_eq!(
        (status, &set["project"]["workDir"]),
        (200, &json!(place)),
        "{set}"
    );
    let (_, active) = c.send("GET", "/api/projects/active", None).await;
    assert_eq!(active["id"], "p");
    let role = json!({"role": "scout", "model": "claude-haiku-5-5"});
    let (status, said) = c
        .send("PUT", "/api/models/roles", Some(&json!({"roles": {}})))
        .await;
    assert_eq!(
        (status, &said["roles"][0]["choice"]),
        (200, &Value::Null),
        "{said}"
    );
    let (status, said) = c.send("PATCH", "/api/models/roles", Some(&role)).await;
    let choice = &said["roles"][0]["choice"];
    assert_eq!(
        (status, choice),
        (200, &json!("claude-haiku-5-5")),
        "{said}"
    );

    let found = c.read("/api/projects/verify", "path").await;
    assert_eq!(
        (&found["ok"], &found["isDirectory"]),
        (&json!(true), &json!(true))
    );
    let gone = c
        .send(
            "GET",
            &format!("/api/projects/verify?path={place}/nope"),
            None,
        )
        .await
        .1;
    assert_eq!(
        (&gone["ok"], &gone["error"]),
        (&json!(false), &json!("Path does not exist."))
    );
    let (status, said) = c.send("DELETE", "/api/projects?id=p", None).await;
    assert_eq!((status, &said["removed"]), (200, &json!(true)), "{said}");
}

#[tokio::test]
async fn the_record_routes_read_what_is_kept() {
    let c = calls(&[]).await;
    let data = c.world.home.join(".marvin-rust");
    let now = marvin_base::js::iso(marvin_base::js::now_ms());
    let spent = |id: &str, session: &str, usd: f64| {
        json!({"id": id, "v": 2, "at": now, "projectId": "p", "marvinSessionId": session,
            "costUsd": usd, "costKind": "billed", "inputTokens": 10, "outputTokens": 5,
            "cacheCreationTokens": 0, "cacheReadTokens": 0, "model": "claude-opus-5",
            "authMode": "anthropic-api"})
    };
    let entries = json!({"entries": [spent("a", "s1", 0.25), spent("b", "s2", 0.5)]});
    std::fs::write(data.join("cost-tracker.json"), entries.to_string()).unwrap();
    for (query, usd) in [
        ("", 0.75),
        ("?projectId=p", 0.75),
        ("?marvinSessionId=s1", 0.25),
        ("?projectId=q", 0.0),
    ] {
        let (status, cost) = c.send("GET", &format!("/api/cost{query}"), None).await;
        assert_eq!(
            (status, cost["today"]["costUsd"].as_f64()),
            (200, Some(usd)),
            "{query}: {cost}"
        );
    }

    // A turn that never ended.
    let sessions = data.join("sessions/p");
    std::fs::create_dir_all(&sessions).unwrap();
    let lines = [
        json!({"type": "turn.user", "at": now, "message": "an invented question"}),
        json!({"type": "turn.started", "at": now, "marvinSessionId": "s1", "projectId": "p", "turnId": "t1"}),
    ];
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(sessions.join("s1.jsonl"), text).unwrap();
    let place = c.world.project.display().to_string();
    let meta = json!({"version": 1, "marvinSessionId": "s1", "projectId": "p", "workDir": place,
        "createdAt": now, "updatedAt": now, "tree": {"mode": "shared"}, "posture": {},
        "lastTurn": {"turnId": "t1", "startedAt": now}});
    std::fs::write(sessions.join("s1.meta.json"), meta.to_string()).unwrap();
    let (_, cut) = c
        .send("GET", "/api/sessions/interrupted?projectId=p", None)
        .await;
    assert_eq!(
        cut["sessions"][0]["lastUserMessage"], "an invented question",
        "{cut}"
    );

    std::fs::create_dir_all(c.world.project.join(".marvin/backlog")).unwrap();
    let line = json!({"at": now, "tool": "Bash", "reason": "a read", "descriptor": "ls"});
    write(&c.world, ".marvin/auto-audit.jsonl", &format!("{line}\n"));
    let audit = c.read("/api/audit/auto", "cwd").await;
    assert_eq!(audit["entries"][0]["descriptor"], "ls", "{audit}");
    write(
        &c.world,
        ".marvin/backlog/tidy.md",
        "---\nid: tidy\ntitle: Tidy up\nstatus: open\nseverity: high\nkind: bug\nblocked: false\n\
         blockedOn: \nsessionId: s\ncreated: 2026-01-05T10:00:00.000Z\n\
         updated: 2026-01-05T10:00:00.000Z\n---\n\nInvented.\n",
    );
    let counts = c.read("/api/backlog/counts", "workDir").await;
    assert_eq!(
        (&counts["counts"]["open"], &counts["counts"]["done"]),
        (&json!(1), &json!(0))
    );
    let groomed = c.read("/api/backlog/groom", "workDir").await;
    assert_eq!(groomed["findings"][0]["id"], "tidy", "{groomed}");
    assert_eq!(groomed["findings"][0]["kind"], "aging-bug");
    let unknown = Some(json!({"workDir": place, "id": "no-such"}));
    let want = (404, "no backlog item \"no-such\"");
    c.refused("POST", "/api/backlog/promote-issue", unknown, want)
        .await;

    assert_eq!(
        c.read("/api/worktrees/job", "cwd").await,
        json!({"job": null})
    );
    let of = format!("cwd={place}&marvinSessionId=s1");
    let diff = format!("/api/changes/diff?{of}&path=src/main.txt");
    c.refused("GET", &diff, None, (404, "no pending change for that path"))
        .await;
    let both = (400, "cwd and marvinSessionId are required");
    c.refused(
        "POST",
        "/api/changes/resolve",
        Some(json!({"cwd": place})),
        both,
    )
    .await;
}

/// What is stopped, removed or started by its name says when there is no such
/// thing, and a path under another method is no route.
#[tokio::test]
async fn an_unknown_name_is_refused() {
    let c = calls(&[]).await;
    let place = c.world.project.display().to_string();
    let job = "/api/background-jobs?id=nope&sessionId=s1";
    c.refused("DELETE", job, None, (404, "no background job \"nope\""))
        .await;
    let project = json!({"projectId": "p"});
    let want = (400, "marvinSessionId is required");
    c.refused("POST", "/api/session/stop-all", Some(project), want)
        .await;
    c.refused(
        "POST",
        "/api/audit",
        Some(json!({})),
        (400, "workDir is required"),
    )
    .await;
    let action = Some(json!({"cwd": place, "action": "nope"}));
    c.refused(
        "POST",
        "/api/worktrees",
        action,
        (400, "unknown action nope"),
    )
    .await;
    for (method, path) in [("DELETE", "/api/health"), ("GET", "/api/skills/park")] {
        assert_eq!(c.send(method, path, None).await.0, 405, "{method} {path}");
    }
}

/// The code stays for the program; the sentence is for the user.
#[tokio::test]
async fn a_refusal_the_user_can_meet_is_a_sentence() {
    let c = calls(&[]).await;
    let long = "x".repeat(20_000);
    for (path, body, status, code, sentence) in [
        (
            "/api/git/branch/create",
            json!({"name": "main"}),
            409,
            "branch-exists",
            "A branch \"main\" is there already.",
        ),
        (
            "/api/git/branch/create",
            json!({"name": "-x"}),
            400,
            "invalid-ref",
            "Git does not take \"-x\" as a branch name.",
        ),
        (
            "/api/git/branch/switch",
            json!({"name": "gone"}),
            404,
            "branch-not-found",
            "There is no branch \"gone\" (any more).",
        ),
        (
            "/api/git/commit",
            json!({"message": long}),
            400,
            "invalid-message",
            "A commit message needs text, and at most 16 KB of it.",
        ),
        (
            "/api/git/fetch",
            json!({"remote": "-x"}),
            400,
            "invalid-remote",
            "Git does not take \"-x\" as the name of a remote.",
        ),
    ] {
        let (got, said) = c.change(path, body).await;
        assert_eq!(
            (got, &said["error"], &said["reason"]),
            (status, &json!(code), &json!(sentence)),
            "{path}"
        );
    }
    write(&c.world, "src/main.txt", "changed\n");
    let (got, said) = c
        .change("/api/git/pull", json!({"strategy": "ff-only"}))
        .await;
    assert_eq!((got, &said["error"]), (409, &json!("dirty-working-tree")));
    let reason = said["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("There are uncommitted changes."),
        "{said}"
    );

    // A folder that is no project, for a pane of files, of git and of trees.
    let away = c.world.home.join("elsewhere");
    std::fs::create_dir(&away).unwrap();
    let body = json!({"cwd": away.display().to_string()});
    let (got, said) = c.send("POST", "/api/worktrees", Some(&body)).await;
    assert_eq!((got, &said["error"]), (400, &json!("cwd-not-registered")));
    assert_eq!(said["reason"], NOT_OPENED);
    for path in ["/api/git/status", "/api/files/tree"] {
        let path = format!("{path}?cwd={}", away.display());
        let (_, said) = c.send("GET", &path, None).await;
        assert_eq!(said["reason"], NOT_OPENED, "{path}: {said}");
    }
    let gone = "/api/sessions/nope?projectId=nope";
    c.refused("GET", gone, None, (404, NO_CONVERSATION)).await;
}

#[tokio::test]
async fn a_notice_is_put_up_and_taken_down() {
    let c = calls(&[]).await;
    let text = json!({"projectId": "p", "text": "An invented notice.", "ttlHours": 24});
    let bare = c.door.post("/api/notices", &text).await;
    assert_eq!(bare.status(), 403);
    let (status, said) = c.send("POST", "/api/notices", Some(&text)).await;
    assert_eq!(
        (status, &said["notice"]["author"]),
        (200, &json!("user")),
        "{said}"
    );
    let id = said["notice"]["id"].as_str().unwrap();
    let path = format!("/api/notices?projectId=p&id={id}");
    assert_eq!(c.send("DELETE", &path, None).await.0, 200);
    let gone = format!("no live notice \"{id}\"");
    c.refused("DELETE", &path, None, (404, &gone)).await;
}

#[tokio::test]
async fn the_stream_routes_wait_for_a_turn() {
    let c = calls(&[]).await;
    c.refused(
        "GET",
        "/api/chat/resume",
        None,
        (400, "marvinSessionId is required"),
    )
    .await;
    let (status, _) = c
        .send("GET", "/api/chat/resume?marvinSessionId=s", None)
        .await;
    assert_eq!(status, 204);
    c.refused(
        "GET",
        "/api/chat/announce",
        None,
        (400, "projectId is required"),
    )
    .await;
    let feed = c
        .door
        .client
        .get(c.door.at("/api/chat/announce?projectId=p"));
    let feed = feed.send().await.unwrap();
    assert_eq!(feed.status(), 200);
    assert_eq!(feed.headers()["content-type"], "text/event-stream");
}

#[tokio::test]
async fn the_practice_routes_keep_the_hour_and_take_a_rule_by_its_id() {
    let c = calls(&[]).await;
    let project = json!({"projectId": "p"});
    for route in ["rules", "draft"] {
        let path = format!("/api/practice/{route}");
        c.refused(
            "POST",
            &path,
            Some(project.clone()),
            (400, "id is required"),
        )
        .await;
    }
    let hour = json!({"projectId": "p", "config": {"hour": 5}});
    let (status, said) = c.send("POST", "/api/practice", Some(&hour)).await;
    assert_eq!(
        (status, &said["config"]["hour"]),
        (200, &json!(5)),
        "{said}"
    );
    let fit = Some(json!({"projectIds": ["p"]}));
    let (status, said) = c.send("POST", "/api/practice/fit", fit.as_ref()).await;
    assert_eq!(
        (status, &said["fit"]["samples"]),
        (200, &json!(0)),
        "{said}"
    );
}

#[tokio::test]
async fn the_supervisors_records_need_its_token() {
    let c = calls(&[]).await;
    let start = json!({"projectId": "p", "action": "start"});
    assert_eq!(c.door.supervisor(&c.world, Some(&start)).await.0, 200);
    let mut seen = Vec::new();
    for route in ["ledger", "follows", "merge", "stats"] {
        let path = format!("/api/supervisor/{route}?projectId=p");
        let bare = c.door.client.get(c.door.at(&path)).send().await.unwrap();
        assert_eq!(bare.status(), 403, "{route}");
        let (status, said) = c.send("GET", &path, None).await;
        assert_eq!(status, 200, "{route}: {said}");
        seen.push(said);
    }
    assert_eq!(seen[0]["entries"][0]["verb"], "start", "{}", seen[0]);
    assert_eq!(seen[1]["follows"], json!([]));
    assert_eq!(seen[2]["authorisation"], Value::Null);
    assert_eq!(seen[3]["stats"]["questions"]["proposals"], 0, "{}", seen[3]);
    let nope = Some(json!({"projectId": "p", "action": "nope"}));
    for (route, body, why) in [
        ("follows", nope.clone(), "action must be \"stop\""),
        (
            "merge",
            nope,
            "action must be propose, revoke, release-hold, priority or retry",
        ),
        (
            "reveal",
            Some(json!({"projectId": "p"})),
            "ledgerId required",
        ),
    ] {
        c.refused(
            "POST",
            &format!("/api/supervisor/{route}"),
            body,
            (400, why),
        )
        .await;
    }
}

/// What the stand-in for Claude plays, with its log beside it.
fn plays(folder: &Path, scripts: &Value) -> Vec<(&'static str, String)> {
    let folder = folder.canonicalize().unwrap();
    let at = |name: &str| folder.join(name).display().to_string();
    std::fs::write(at("script.json"), json!({"scripts": scripts}).to_string()).unwrap();
    std::fs::create_dir(at("log")).unwrap();
    vec![
        ("FAKE_CLAUDE_MODE", String::new()),
        ("FAKE_CLAUDE_SCRIPT", at("script.json")),
        ("FAKE_CLAUDE_LOG", at("log")),
        // The project and the stand-in's folder are both below it.
        (
            "FAKE_CLAUDE_ROOT",
            folder.parent().unwrap().display().to_string(),
        ),
    ]
}

fn pairs<'a>(env: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    env.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

#[tokio::test]
async fn what_a_turn_leaves_is_shown_undone_and_stopped() {
    let folder = tempfile::tempdir().unwrap();
    let env = plays(
        folder.path(),
        &json!([
            {"name": "leaves", "match": "Leave things behind", "steps": [
                {"tool": "Write", "id": "w1", "input": {"file_path": "$CWD/one.txt", "content": "1\n"}},
                {"tool": "mcp__marvin-control__run_background_job", "id": "j1",
                 "input": {"command": "sleep 30", "label": "long", "reason": "invented"}},
                {"tool": "mcp__marvin-control__schedule_wakeup", "id": "s1",
                 "input": {"delaySeconds": 600, "reason": "invented", "prompt": "look again"}},
                {"say": "Left."}, {"result": {}}]},
            // The packet quotes the first message; the last scene that fits plays.
            {"name": "audit", "match": "# Session audit packet", "steps": [{"say": "An invented report."}, {"result": {}}]},
        ]),
    );
    let c = calls(&pairs(&env)).await;
    let place = c.world.project.display().to_string();
    let mut turn = super::message(&c.world, "s", "Leave things behind");
    turn["permissionStrategy"] = "auto".into();
    let turn = c.door.post("/api/chat", &turn).await;
    assert_eq!(turn.status(), 200);
    let stream = turn.text().await.unwrap();
    assert_eq!(c.holds("one.txt").as_deref(), Some("1\n"), "{stream}");

    let of = format!("cwd={place}&marvinSessionId=s&projectId=p");
    let (status, diff) = c
        .send("GET", &format!("/api/changes/diff?{of}&path=one.txt"), None)
        .await;
    assert_eq!((status, &diff["path"]), (200, &json!("one.txt")), "{diff}");
    assert_eq!(diff["hunks"].as_array().unwrap().len(), 1, "{diff}");
    let reject =
        json!({"projectId": "p", "marvinSessionId": "s", "action": "reject", "path": "one.txt"});
    let said = c.changed("/api/changes/resolve", reject).await;
    assert_eq!(said["scope"], "one.txt");
    assert_eq!(c.holds("one.txt"), None);

    let own = json!({"text": "No text files here.", "when": {"on": "edit", "paths": ["*.txt"]}});
    let rule = json!({"projectId": "p", "own": own});
    let (status, tried) = c.send("POST", "/api/practice/try", Some(&rule)).await;
    assert_eq!((status, &tried["fired"]), (200, &json!(1)), "{tried}");
    assert_eq!(tried["examples"][0]["sessionId"], "s", "{tried}");

    let audit = json!({"workDir": place, "projectId": "p", "sessionId": "s"});
    let (status, said) = c.send("POST", "/api/audit", Some(&audit)).await;
    assert_eq!(status, 200, "{said}");
    let report = said["report"].as_str().unwrap();
    assert!(report.ends_with("An invented report.\n"), "{said}");

    let (_, jobs) = c
        .send("GET", "/api/background-jobs?sessionId=s", None)
        .await;
    assert_eq!(jobs["jobs"][0]["command"], "sleep 30", "{jobs}");
    let id = jobs["jobs"][0]["id"].as_str().unwrap();
    let (status, said) = c
        .send("DELETE", &format!("/api/background-jobs?id={id}"), None)
        .await;
    assert_eq!((status, &said["ok"]), (200, &json!(true)), "{said}");
    // It is on the list until its process has ended.
    let deadline = Instant::now() + Duration::from_secs(20);
    let path = "/api/background-jobs?sessionId=s";
    while c.send("GET", path, None).await.1["jobs"] != json!([]) {
        assert!(Instant::now() < deadline, "the job did not end");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let session = json!({"projectId": "p", "marvinSessionId": "s"});
    let (status, said) = c
        .send("POST", "/api/session/stop-all", Some(&session))
        .await;
    assert_eq!(status, 200);
    assert_eq!(
        said,
        json!({"turnCancelled": false, "jobsCancelled": 0, "wakeupsCancelled": 1, "failed": []})
    );

    let (status, said) = c.change("/api/worktrees", json!({"action": "sweep"})).await;
    assert_eq!((status, said), (200, json!({"swept": []})));
}

#[tokio::test]
async fn the_practice_routes_try_a_rule_show_a_line_and_draft() {
    let folder = tempfile::tempdir().unwrap();
    let env = plays(
        folder.path(),
        &json!([{"name": "draft", "match": "Finding:", "steps": [
            {"say": "Message: Run the check again.\nRationale: it failed three times."},
            {"result": {}}]}]),
    );
    let c = calls(&pairs(&env)).await;
    let about = |mut body: Value| {
        body["projectId"] = "p".into();
        body
    };

    c.refused(
        "POST",
        "/api/practice/try",
        Some(about(json!({"id": "nope"}))),
        (404, "no rule to try for that finding"),
    )
    .await;

    write(&c.world, "AGENTS.md", "# Our rules\n");
    let line = about(json!({"text": "Use tabs, not spaces.", "file": "AGENTS.md"}));
    let (status, shown) = c
        .send("POST", "/api/practice/project-line", Some(&line))
        .await;
    assert_eq!((status, &shown["already"]), (200, &json!(false)), "{shown}");
    assert_eq!(shown["before"], "# Our rules\n");
    assert!(
        shown["after"]
            .as_str()
            .unwrap()
            .contains("\n- Use tabs, not spaces.\n"),
        "{shown}"
    );
    assert_eq!(c.holds("AGENTS.md").as_deref(), Some("# Our rules\n"));
    let other = about(json!({"text": "Use tabs.", "file": "notes.md"}));
    let want = (400, "choose AGENTS.md or CLAUDE.md");
    c.refused("POST", "/api/practice/project-line", Some(other), want)
        .await;

    let at = "2026-01-05T10:00:00.000Z";
    let finding = json!({"id": "f1", "kind": "error.repeated", "polarity": "failure",
        "state": "proposed", "extractorVersion": 1, "firstSeen": at, "lastSeen": at,
        "sessions": {"s": {"lastAt": at, "detail": "invented", "count": 1, "cost": 1}},
        "distinctSessions": 3, "costTotal": 3, "rate": null, "value": 0.5});
    let ledger = json!({"version": 1, "projectId": "p", "extractorVersion": 1, "watermarks": {},
        "runs": [], "findings": {"f1": finding}});
    let kept = c.world.home.join(".marvin-rust/practice/p");
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::write(kept.join("ledger.json"), ledger.to_string()).unwrap();
    let (status, draft) = c
        .send(
            "POST",
            "/api/practice/draft",
            Some(&about(json!({"id": "f1"}))),
        )
        .await;
    assert_eq!(
        (status, &draft["message"], &draft["rationale"]),
        (
            200,
            &json!("Run the check again."),
            &json!("it failed three times.")
        ),
        "{draft}"
    );

    let create = json!({"skills": ["x-review"], "paths": ["src/**"], "tier": "nudge"});
    let (status, said) = c
        .send(
            "POST",
            "/api/practice/rules",
            Some(&about(json!({"create": create}))),
        )
        .await;
    assert_eq!(
        (status, &said["rule"]["tier"]),
        (200, &json!("nudge")),
        "{said}"
    );
    let id = said["rule"]["id"].clone();
    let retire = about(json!({"id": id, "status": "retired"}));
    let (status, said) = c.send("POST", "/api/practice/rules", Some(&retire)).await;
    assert_eq!(
        (status, &said["rule"]["status"]),
        (200, &json!("retired")),
        "{said}"
    );
}

#[tokio::test]
async fn a_skill_comes_from_a_repository() {
    let c = calls(&[]).await;
    let from = c.world.home.with_file_name("skills-repo");
    skill(&from, "say-hello", "An invented skill.");
    let from = from.display().to_string();
    git(&c.world, &["init", "-q", &from]);
    git(&c.world, &["-C", &from, "add", "."]);
    git(&c.world, &["-C", &from, "commit", "-qm", "a skill"]);
    let (status, said) = c
        .send("POST", "/api/skills/add", Some(&json!({"url": from})))
        .await;
    assert_eq!(status, 200, "{said}");
    let file = c.world.home.join(".claude/skills/say-hello/SKILL.md");
    assert!(file.is_file(), "{said}");
}

const ITEM: &str = "---\nid: count\ntitle: Count right\nstatus: open\nseverity: high\nkind: bug\n\
     release: next\nblocked: false\nblockedOn: \nsessionId: s\ncreated: 2026-01-05T10:00:00.000Z\n\
     updated: 2026-01-05T10:00:00.000Z\n---\n\nWhy: the counter is off by one.\n\
     Where: src/main.txt:2\nEvidence: a run printed 9 for 10.\nHow to verify: the counter test.\n\
     Out of scope: the display.\n";

#[tokio::test]
async fn the_supervisor_routes_keep_the_pull_and_the_first_messages() {
    let c = calls(&[]).await;
    let (pull, templates) = ("/api/supervisor/pull", "/api/supervisor/templates");
    for path in [pull, templates] {
        let bare = c.door.at(&format!("{path}?projectId=p"));
        let bare = c.door.client.get(bare).send().await.unwrap();
        assert_eq!(bare.status(), 403, "{path}");
    }
    let get = async |path: &str| {
        let (status, said) = c.send("GET", path, None).await;
        assert_eq!(status, 200, "{path}: {said}");
        said
    };
    let post = async |path: &str, mut body: Value| {
        body["projectId"] = "p".into();
        let (status, said) = c.send("POST", path, Some(&body)).await;
        assert_eq!(status, 200, "{path} {body}: {said}");
        said
    };

    std::fs::create_dir_all(c.world.project.join(".marvin/backlog")).unwrap();
    write(&c.world, ".marvin/backlog/count.md", ITEM);
    let off = get(&format!("{pull}?projectId=p")).await;
    assert_eq!(
        (&off["stage"], &off["policy"]),
        (&json!("off"), &Value::Null)
    );
    let policy = json!({"enabled": true, "stage": "shadow", "caps": {"perDay": 2},
        "posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated"}});
    let set = post(pull, json!({"action": "set", "policy": policy})).await;
    assert_eq!(
        (&set["stage"], &set["perDay"]),
        (&json!("shadow"), &json!(2)),
        "{set}"
    );
    let marked = post(
        pull,
        json!({"action": "ready", "id": "count", "needs": ["db"], "reason": "groomed"}),
    )
    .await;
    assert_eq!(marked["marks"]["count"]["needs"], json!(["db"]), "{marked}");
    let seen = get(&format!("{pull}?projectId=p")).await;
    assert_eq!(seen["marks"], marked["marks"]);
    let bare = post(pull, json!({"action": "unready", "id": "count"})).await;
    assert_eq!(bare["marks"], json!({}), "{bare}");
    let off = post(pull, json!({"action": "off"})).await;
    assert_eq!(off["stage"], "off");
    let nope = Some(json!({"projectId": "p", "action": "nope"}));
    let want = (400, "action must be set, reload, off, ready or unready");
    c.refused("POST", pull, nope.clone(), want).await;

    write(&c.world, "first.md", "Do this:\n{{task}}\n");
    git(&c.world, &["add", "first.md"]);
    git(&c.world, &["commit", "-qm", "a template"]);
    let view = get(&format!("{templates}?projectId=p&path=first.md")).await;
    assert_eq!(view["files"], json!([]));
    assert_eq!(view["shown"]["text"], "Do this:\n{{task}}\n", "{view}");
    let approve = json!({"action": "approve", "name": "first", "path": "first.md",
        "kind": "template", "digest": view["shown"]["digest"]});
    let kept = post(templates, approve).await;
    assert_eq!(
        (&kept["files"][0]["name"], &kept["files"][0]["problem"]),
        (&json!("first"), &Value::Null),
        "{kept}"
    );
    let gone = post(templates, json!({"action": "remove", "name": "first"})).await;
    assert_eq!(gone["files"], json!([]), "{gone}");
    let want = (400, "action must be approve or remove");
    c.refused("POST", templates, nope, want).await;
}

#[tokio::test]
async fn the_supervisor_routes_end_a_follow_reveal_and_let_merge() {
    let c = calls(&[]).await;
    let at = "2026-01-05T10:00:00.000Z";
    let kept = c.world.home.join(".marvin-rust/supervisor/p");
    std::fs::create_dir_all(&kept).unwrap();
    for folder in [kept.parent().unwrap(), kept.as_path()] {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let follow = json!({"at": at, "follow": {"id": "f1", "revision": 1, "createdAt": at,
        "sessionId": "s1", "until": "scope-met", "requestId": "r1", "state": "open",
        "endedAt": null, "endedBy": null}});
    std::fs::write(kept.join("follows.jsonl"), format!("{follow}\n")).unwrap();
    let proposal = json!({"id": "l1", "at": at, "projectId": "p", "kind": "verb", "verb": "answer",
        "tab": "s1", "wakeId": null, "reason": "invented", "decision": "propose", "mode": "shadow"});
    std::fs::write(kept.join("ledger.jsonl"), format!("{proposal}\n")).unwrap();
    let post = async |route: &str, mut body: Value| {
        body["projectId"] = "p".into();
        let path = format!("/api/supervisor/{route}");
        let (status, said) = c.send("POST", &path, Some(&body)).await;
        assert_eq!(status, 200, "{path} {body}: {said}");
        said
    };

    let ended = post("follows", json!({"id": "f1", "action": "stop"})).await;
    assert_eq!(
        (&ended["follow"]["state"], &ended["follow"]["endedBy"]),
        (&json!("ended"), &json!("user")),
        "{ended}"
    );
    assert_eq!(post("reveal", json!({"ledgerId": "l1"})).await["ok"], true);
    let (_, ledger) = c
        .send("GET", "/api/supervisor/ledger?projectId=p", None)
        .await;
    let first = &ledger["entries"][0];
    assert_eq!(first["id"], "l1");
    let seen = &first["pairing"]["proposalSeenBeforeAnswer"];
    assert_eq!(seen, true, "{ledger}");

    let propose = json!({"action": "propose", "target": "main", "gate": "true"});
    let card = post("merge", propose).await;
    let approve = json!({"id": card["itemId"], "actionId": "approve"});
    assert_eq!(post("inbox", approve).await["ok"], true);
    let revoked = post("merge", json!({"action": "revoke"})).await;
    assert_eq!(revoked["merge"]["authorisation"], Value::Null, "{revoked}");
}
