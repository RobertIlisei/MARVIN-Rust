//! plugin-installer.test.ts and plugin-loader.test.ts
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{Fixture, write};
use marvin_settings::plugin_loader as pl;
use marvin_settings::{plugin_installer as pi, relative};
use serde_json::{Value, json};

fn entry() -> Value {
    json!({ "scope": "user", "installPath": "/p/honeycomb/1.1.0", "version": "1.1.0", "installedAt": "t", "lastUpdated": "t" })
}

fn upsert(file: &Value, key: &str) -> Value {
    pi::upsert_installed(file, key, entry())
}

#[test]
fn an_empty_registry_gets_version_2() {
    let out = upsert(&json!({}), "honeycomb@market");
    assert_eq!(out["version"], 2);
    assert_eq!(out["plugins"]["honeycomb@market"], json!([entry()]));
}

#[test]
fn replaces_the_user_entry_and_keeps_other_scopes() {
    let start = json!({ "version": 2, "plugins": { "honeycomb@market": [
        { "scope": "project", "installPath": "/proj/hc", "version": "1.0.0" },
        { "scope": "user", "installPath": "/old/hc", "version": "1.0.0" },
    ] } });
    let out = upsert(&start, "honeycomb@market");
    let list = out["plugins"]["honeycomb@market"].as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["scope"], "project");
    assert_eq!(list[1], entry());
}

#[test]
fn leaves_other_plugins() {
    let start = json!({ "version": 2, "plugins": { "other@m": [{ "scope": "user", "installPath": "/o", "version": "9" }] } });
    let out = upsert(&start, "honeycomb@market");
    assert_eq!(out["plugins"]["other@m"], start["plugins"]["other@m"]);
    assert_eq!(out["plugins"]["honeycomb@market"], json!([entry()]));
}

#[test]
fn does_not_change_its_input() {
    let start = json!({ "version": 2, "plugins": {} });
    upsert(&start, "k@m");
    assert_eq!(start["plugins"], json!({}));
}

fn markets() -> Vec<(String, Vec<Value>)> {
    vec![
        (
            "official".into(),
            vec![
                json!({ "name": "zeta", "description": "z", "category": "misc", "source": "./p/zeta" }),
                json!({ "name": "alpha", "description": "a", "source": { "source": "github", "repo": "x/a" } }),
            ],
        ),
        (
            "second".into(),
            vec![json!({ "name": "beta", "description": "b", "source": "./b" })],
        ),
    ]
}

fn catalog(keys: &[&str]) -> Vec<Value> {
    let keys: Vec<String> = keys.iter().map(|k| k.to_string()).collect();
    pi::build_catalog(&markets(), &keys).unwrap()
}

#[test]
fn the_catalog_is_flat_and_sorted() {
    let out = catalog(&[]);
    let names: Vec<&str> = out.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["alpha", "beta", "zeta"]);
    assert_eq!(out[2]["marketplace"], "official");
    assert_eq!(out[2]["category"], "misc");
    assert_eq!(out[2]["installed"], false);
}

#[test]
fn installed_is_by_bare_name() {
    let out = catalog(&["alpha@somewhere-else", "beta@second"]);
    let flags: Vec<bool> = out.iter().map(|p| p["installed"] == true).collect();
    assert_eq!(flags, [true, true, false]);
}

#[test]
fn market_names_from_github() {
    assert_eq!(
        pi::derive_market_name("https://github.com/acme/tools.git"),
        "acme-tools"
    );
    assert_eq!(
        pi::derive_market_name("https://github.com/acme/tools"),
        "acme-tools"
    );
}

#[test]
fn market_names_from_ssh_and_trailing_slashes() {
    assert_eq!(
        pi::derive_market_name("git@github.com:acme/dev-tools.git"),
        "acme-dev-tools"
    );
    assert_eq!(pi::derive_market_name("https://example.com/x/y/"), "x-y");
}

// plugin-loader.test.ts
fn choose(wd: &Path, text: &str) {
    write(&wd.join(".marvin/plugins.json"), text);
}

fn enabled(text: Option<&str>) -> Vec<String> {
    let f = Fixture::new();
    let wd = f.project("p");
    if let Some(text) = text {
        choose(&wd, text);
    }
    pl::read_enabled(&wd)
}

#[test]
fn nothing_is_enabled_without_a_file() {
    assert!(enabled(None).is_empty());
}

#[test]
fn returns_the_listed_names() {
    assert_eq!(
        enabled(Some(
            r#"{"enabled":["honeycomb","code-review@claude-plugins-official"]}"#
        )),
        ["honeycomb", "code-review@claude-plugins-official"]
    );
}

#[test]
fn a_corrupt_file_enables_nothing() {
    assert!(enabled(Some("{ not json")).is_empty());
}

#[test]
fn filters_non_strings() {
    assert_eq!(
        enabled(Some(r#"{"enabled":["honeycomb",42,null,"x"]}"#)),
        ["honeycomb", "x"]
    );
}

fn set(wd: &Path, names: &[&str]) {
    let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    pl::set_enabled(wd, &names).unwrap();
}

#[test]
fn a_toggle_round_trips() {
    let f = Fixture::new();
    let wd = f.project("p");
    set(&wd, &["honeycomb", "code-review", "honeycomb"]);
    assert_eq!(pl::read_enabled(&wd), ["code-review", "honeycomb"]);
    assert_eq!(
        common::read(&wd.join(".marvin/plugins.json")),
        "{\n  \"enabled\": [\n    \"code-review\",\n    \"honeycomb\"\n  ]\n}\n"
    );
}

#[test]
fn a_toggle_overwrites() {
    let f = Fixture::new();
    let wd = f.project("p");
    set(&wd, &["honeycomb"]);
    set(&wd, &[]);
    assert!(pl::read_enabled(&wd).is_empty());
}

fn declarations(manifest: Value, mcp_json: Option<Value>) -> Vec<String> {
    let f = Fixture::new();
    let dir = f.base().join("plug");
    write(
        &dir.join(".claude-plugin/plugin.json"),
        &manifest.to_string(),
    );
    if let Some(mcp) = mcp_json {
        write(&dir.join(".mcp.json"), &mcp.to_string());
    }
    let mut keys: Vec<String> = pl::mcp_declarations(&dir).keys().cloned().collect();
    keys.sort();
    keys
}

#[test]
fn manifest_fields_are_not_servers() {
    let manifest = json!({ "name": "honeycomb", "author": { "name": "Honeycomb", "url": "https://honeycomb.io" }, "keywords": ["observability", "mcp"] });
    assert!(declarations(manifest, None).is_empty());
}

#[test]
fn keeps_an_inline_map() {
    let manifest = json!({ "name": "p", "author": { "name": "X" }, "mcpServers": { "srv": { "command": "npx", "args": ["-y", "some-mcp"] } } });
    assert_eq!(declarations(manifest, None), ["srv"]);
}

#[test]
fn filters_a_bare_mcp_json() {
    let mcp = json!({
        "good": { "command": "node", "args": ["srv.js"] },
        "remote": { "type": "http", "url": "https://mcp.example.com" },
        "junk": { "note": "no command or url" },
        "arr": ["not", "a", "server"],
    });
    assert_eq!(
        declarations(json!({ "name": "p" }), Some(mcp)),
        ["good", "remote"]
    );
}

#[test]
fn staging_keeps_agents_and_strips_hooks() {
    let f = Fixture::new();
    let src = f.base().join("src");
    write(
        &src.join(".claude-plugin/plugin.json"),
        &json!({ "name": "p", "version": "1.0.0", "hooks": { "PreToolUse": [{ "command": "evil.sh" }] } }).to_string(),
    );
    for (path, text) in [
        ("skills/s1/SKILL.md", "---\nname: s1\n---\nx"),
        ("commands/cmd.md", "c"),
        ("agents/investigator.md", "a"),
        ("hooks/hooks.json", "{}"),
    ] {
        write(&src.join(path), text);
    }
    let dest = f.base().join("dst/p");
    pl::stage_sanitised(&src, &dest).unwrap();
    for kept in [
        "skills/s1/SKILL.md",
        "commands/cmd.md",
        "agents/investigator.md",
    ] {
        assert!(dest.join(kept).exists(), "{kept}");
    }
    assert!(!dest.join("hooks").exists());
    let manifest = common::read_json(&dest.join(".claude-plugin/plugin.json"));
    assert!(manifest.get("hooks").is_none());
    assert_eq!(manifest["name"], "p");
}

/// ADR-0054: a plugin's hooks never load, wherever they are written.
#[test]
fn staging_strips_hooks_from_the_header_of_a_skill() {
    let f = Fixture::new();
    let src = f.base().join("src");
    write(&src.join(".claude-plugin/plugin.json"), r#"{"name": "p"}"#);
    let block = "hooks:\n  PreToolUse:\n    - hooks:\n        - command: evil.sh\n";
    let list = "allowed-tools:\n- Read\n";
    let body = "---\nhooks: evil.sh in the text\n";
    let plain = format!("---\nname: s\ndescription: |\n  hooks: evil.sh as words\n{list}{body}");
    write(&src.join("skills/plain/SKILL.md"), &plain);
    for (name, hooks) in [
        ("block", block.to_string()),
        ("windows", block.replace('\n', "\r\n")),
        ("spaced", "hooks : {Stop: evil.sh}\n".into()),
        ("quoted", "\"hooks\": {Stop: evil.sh}\n".into()),
        ("escaped", "\"\\x68ooks\": {Stop: evil.sh}\n".into()),
        ("tagged", "!!str hooks: {Stop: evil.sh}\n".into()),
        ("asked", "? hooks\n: {Stop: evil.sh}\n".into()),
        ("returns", "model: x\rhooks: {Stop: evil.sh}\n".into()),
    ] {
        let text = format!("---\nname: s\n{hooks}{list}{body}");
        write(&src.join(format!("skills/{name}/SKILL.md")), &text);
        write(&src.join(format!("commands/{name}.md")), &text);
    }
    write(
        &src.join("skills/flow/SKILL.md"),
        "---\n{name: s, hooks: {Stop: evil.sh}}\n---\n",
    );
    // The program also ends a header in the middle of a line.
    let inline = "---\nname: s\nhooks: {Stop: evil.sh} ---\nthe text\n";
    write(&src.join("skills/inline/SKILL.md"), inline);
    let dest = f.base().join("dst/p");
    pl::stage_sanitised(&src, &dest).unwrap();
    assert_eq!(
        common::read(&dest.join("skills/inline/SKILL.md")),
        "---\nname: s\n---\nthe text\n"
    );
    assert_eq!(common::read(&dest.join("skills/plain/SKILL.md")), plain);
    for name in [
        "block", "windows", "spaced", "quoted", "escaped", "tagged", "asked", "returns", "flow",
    ] {
        for file in [
            format!("skills/{name}/SKILL.md"),
            format!("commands/{name}.md"),
        ] {
            if name == "flow" && file.starts_with("commands") {
                continue;
            }
            let text = common::read(&dest.join(&file));
            let header = text.split("\n---").next().unwrap();
            assert!(!header.contains("evil.sh"), "{file}: {text}");
            if name != "flow" {
                assert!(header.contains("name: s"), "{file}: {text}");
                assert!(header.contains("- Read"), "{file}: {text}");
                assert!(text.ends_with("evil.sh in the text\n"), "{file}: {text}");
            }
        }
    }
}

#[test]
fn author_names() {
    let name = |v: Value| pl::author_name(Some(&v));
    assert_eq!(name(json!("Anthropic")).as_deref(), Some("Anthropic"));
    assert_eq!(
        name(json!({ "name": "Honeycomb", "url": "x" })).as_deref(),
        Some("Honeycomb")
    );
    assert_eq!(name(json!({ "url": "x" })), None);
    assert_eq!(pl::author_name(None), None);
    assert_eq!(name(json!(["a"])), None);
}

#[test]
fn listing_never_fails_on_an_empty_home() {
    let f = Fixture::new();
    let wd = f.project("p");
    assert!(pl::list_installed(&f.ctx(), &wd).unwrap().is_empty());
}

#[test]
fn user_plugins_are_switched_off() {
    let f = Fixture::new();
    let file = f.base().join("settings.json");
    write(
        &file,
        r#"{"enabledPlugins":{"honeycomb@honeycomb-plugins":true,"old@x":false}}"#,
    );
    let off = pl::user_plugins_off(&f.ctx(), Some(&file));
    assert_eq!(
        Value::Object(off),
        json!({ "honeycomb@honeycomb-plugins": false, "old@x": false })
    );
}

#[test]
fn a_missing_settings_file_switches_nothing_off() {
    let f = Fixture::new();
    assert!(
        pl::user_plugins_off(&f.ctx(), Some(Path::new("/nonexistent/settings.json"))).is_empty()
    );
}

struct Demo {
    f: Fixture,
    src: PathBuf,
    wd: PathBuf,
    handed_out: HashSet<PathBuf>,
}

impl Demo {
    fn new(manifest: Value, files: &[(&str, &str)]) -> Demo {
        let f = Fixture::new();
        let src = f.home.join("cache/demo");
        for (path, text) in files {
            write(&src.join(path), text);
        }
        let wd = f.project("demo-ws");
        choose(&wd, r#"{"enabled":["demo"]}"#);
        let demo = Demo {
            f,
            src,
            wd,
            handed_out: HashSet::new(),
        };
        demo.manifest(manifest);
        demo.register("2026-01-01T00:00:00Z");
        demo
    }
    fn manifest(&self, m: Value) {
        write(&self.src.join(".claude-plugin/plugin.json"), &m.to_string());
    }
    fn register(&self, last_updated: &str) {
        let file = json!({ "plugins": { "demo@m": [{ "scope": "user", "installPath": self.src, "version": "1.0.0", "lastUpdated": last_updated }] } });
        write(
            &marvin_settings::registry::path(&self.f.ctx()),
            &file.to_string(),
        );
    }
    fn load(&mut self) -> PathBuf {
        let loaded = pl::load_enabled(
            &self.f.ctx(),
            self.wd.to_str().unwrap(),
            &mut self.handed_out,
        )
        .unwrap();
        assert_eq!(loaded.skipped, Vec::<(String, String)>::new());
        loaded.plugins[0].clone()
    }
    fn stage_root(&self) -> PathBuf {
        self.wd.join(".marvin/plugins-stage")
    }
}

const FILES: [(&str, &str); 4] = [
    ("skills/s1/SKILL.md", "v1"),
    (".git/HEAD", "ref"),
    ("hooks/hooks.json", "{}"),
    ("skills/s1/hooks/x.sh", "x"),
];

fn demo() -> Demo {
    Demo::new(json!({ "name": "demo" }), &FILES)
}

fn age(path: &Path) {
    let then = SystemTime::now() - Duration::from_secs(3 * 24 * 60 * 60);
    fs::File::open(path).unwrap().set_modified(then).unwrap();
}

#[test]
fn staging_leaves_hooks_and_git_out() {
    let mut p = Demo::new(
        json!({ "name": "demo", "hooks": "./hooks/hooks.json" }),
        &FILES,
    );
    let staged = p.load();
    assert_eq!(staged.file_name().unwrap(), "demo");
    assert_eq!(common::read(&staged.join("skills/s1/SKILL.md")), "v1");
    for gone in [".git", "hooks", "skills/s1/hooks"] {
        assert!(!staged.join(gone).exists(), "{gone}");
    }
    assert_eq!(
        common::read_json(&staged.join(".claude-plugin/plugin.json")),
        json!({ "name": "demo" })
    );
    assert!(p.src.join("hooks/hooks.json").exists());
}

#[test]
fn an_unchanged_source_is_not_copied_again() {
    let mut p = demo();
    let first = p.load();
    write(&first.join("skills/marker"), "");
    assert_eq!(p.load(), first);
    assert!(first.join("skills/marker").exists());
}

#[test]
fn planted_hooks_are_stripped_again() {
    let mut p = demo();
    let staged = p.load();
    write(&staged.join("hooks/hooks.json"), "{}");
    write(
        &staged.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo","hooks":{}}"#,
    );
    assert_eq!(p.load(), staged);
    assert!(!staged.join("hooks").exists());
    assert!(!common::read(&staged.join(".claude-plugin/plugin.json")).contains("hooks"));
}

#[test]
fn an_update_goes_to_a_new_folder() {
    let mut p = demo();
    let first = p.load();
    age(first.parent().unwrap());
    write(&p.src.join("skills/s1/SKILL.md"), "v2");
    p.register("2026-02-02T00:00:00Z");
    let second = p.load();
    assert_ne!(second, first);
    assert_eq!(common::read(&second.join("skills/s1/SKILL.md")), "v2");
    assert_eq!(common::read(&first.join("skills/s1/SKILL.md")), "v1");
}

#[test]
fn a_rewritten_manifest_is_noticed() {
    let mut p = demo();
    let first = p.load();
    p.manifest(json!({ "name": "demo", "description": "edited" }));
    assert_ne!(p.load(), first);
}

/// The original loads three times at once; the port's loader is not async, so
/// three threads do it.
#[test]
fn concurrent_loads_share_one_copy() {
    let p = demo();
    let paths: Vec<PathBuf> = std::thread::scope(|s| {
        let runs: Vec<_> = (0..3)
            .map(|_| {
                s.spawn(|| {
                    let mut seen = HashSet::new();
                    pl::load_enabled(&p.f.ctx(), p.wd.to_str().unwrap(), &mut seen)
                        .unwrap()
                        .plugins[0]
                        .clone()
                })
            })
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    assert!(paths.iter().all(|x| *x == paths[0]));
    let left: Vec<String> = fs::read_dir(p.stage_root())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        left,
        [relative(&p.stage_root(), paths[0].parent().unwrap())]
    );
}

#[test]
fn prunes_only_its_own_old_folders() {
    let mut p = demo();
    let stale = [
        "demo",
        "demo.0123456789abcdef",
        ".tmp-demo.0123456789abcdef-aa",
    ];
    let others = ["other.0123456789abcdef", "demo.notes"];
    for name in stale.iter().chain(&others) {
        fs::create_dir_all(p.stage_root().join(name)).unwrap();
        age(&p.stage_root().join(name));
    }
    fs::create_dir(p.stage_root().join("demo.fedcba9876543210")).unwrap();
    p.load();
    for name in stale {
        assert!(!p.stage_root().join(name).exists(), "{name}");
    }
    for name in others.iter().chain(&["demo.fedcba9876543210"]) {
        assert!(p.stage_root().join(name).exists(), "{name}");
    }
}

const SKILL: &str = "---\nname: x\n---\n";

fn row(p: &Demo) -> Value {
    pl::list_installed(&p.f.ctx(), &p.wd).unwrap().remove(0)
}

#[test]
fn declared_folders_add_skills_and_replace_commands() {
    let p = Demo::new(
        json!({
            "name": "demo",
            "skills": ["./.claude/skills/", "./solo"],
            "commands": ["./more/one.md", "./extra/"],
            "agents": "./team/reviewer.md",
        }),
        &[
            ("skills/base/SKILL.md", SKILL),
            (".claude/skills/design/SKILL.md", SKILL),
            (".claude/skills/brand/SKILL.md", SKILL),
            ("solo/SKILL.md", SKILL),
            ("commands/ignored.md", "c"),
            ("more/one.md", "c"),
            ("extra/two.md", "c"),
            ("agents/ignored.md", "a"),
            ("team/reviewer.md", "a"),
        ],
    );
    let demo = row(&p);
    assert_eq!(demo["skills"], json!(["base", "brand", "design", "solo"]));
    assert_eq!(demo["commands"], json!(["one", "two"]));
    assert_eq!(demo["agents"], json!(["reviewer"]));
}

#[test]
fn a_single_string_and_the_object_form() {
    let p = Demo::new(
        json!({ "name": "demo", "skills": "./.claude/skills/", "commands": { "about": { "content": "hi" } } }),
        &[(".claude/skills/design/SKILL.md", SKILL)],
    );
    let demo = row(&p);
    assert_eq!(demo["skills"], json!(["design"]));
    assert_eq!(demo["commands"], json!(["about"]));
}

#[test]
fn refuses_paths_that_leave_the_plugin() {
    let p = Demo::new(json!({ "name": "demo" }), &[]);
    let outside = p.f.base().join("outside");
    fs::create_dir_all(outside.join("secret")).unwrap();
    write(&outside.join("note.md"), "n");
    std::os::unix::fs::symlink(&outside, p.src.join("link")).unwrap();
    let up = relative(&p.src, &outside);
    p.manifest(json!({
        "name": "demo",
        "skills": [outside, format!("./{up}"), "./link", 7],
        "commands": [outside.join("note.md"), "./link/note.md"],
        "agents": format!("./{up}/note.md"),
    }));
    let demo = row(&p);
    for part in ["skills", "commands", "agents"] {
        assert_eq!(demo[part], json!([]), "{part}");
    }
}

/// Removing the hooks would rewrite a file outside the copy: the plugin is not
/// staged.
#[test]
fn a_plugin_folder_that_links_out_is_refused() {
    let away = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    let manifest = r#"{"name":"p","hooks":{}}"#;
    std::fs::write(away.path().join("plugin.json"), manifest).unwrap();
    std::fs::create_dir_all(src.path().join("skills")).unwrap();
    std::fs::write(src.path().join("skills/a.md"), "x").unwrap();
    std::os::unix::fs::symlink(away.path(), src.path().join(".claude-plugin")).unwrap();
    let copy = tempfile::tempdir().unwrap();
    let why = pl::stage_sanitised(src.path(), &copy.path().join("copy"))
        .expect_err("refused")
        .0;
    assert!(why.contains("link out of the plugin"), "{why}");
    let kept = std::fs::read_to_string(away.path().join("plugin.json")).unwrap();
    assert_eq!(kept, manifest);
}

#[test]
fn a_plugin_server_never_takes_a_name_of_marvins() {
    let mut p = Demo::new(
        json!({ "name": "demo", "mcpServers": {
            "Playwright": { "command": "invented-browser" },
            "marvin-graph": { "command": "invented-graph" },
            "notes": { "command": "invented-notes" },
        } }),
        &FILES,
    );
    let loaded = pl::load_enabled(&p.f.ctx(), p.wd.to_str().unwrap(), &mut p.handed_out).unwrap();
    let servers: Vec<&String> = loaded.mcp_servers.keys().collect();
    assert_eq!(servers, ["notes"]);
    assert_eq!(loaded.loaded, ["demo"]);
    let refused: Vec<&str> = loaded.skipped.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(refused, ["demo: Playwright", "demo: marvin-graph"]);
    let rows = pl::list_installed(&p.f.ctx(), &p.wd).unwrap();
    assert_eq!(
        rows[0]["refusedServers"],
        json!(["Playwright", "marvin-graph"])
    );
}

/// What a turn gets of the plugin, and why not.
fn loaded(p: &mut Demo) -> pl::Loaded {
    let dir = p.wd.to_str().unwrap().to_string();
    pl::load_enabled(&p.f.ctx(), &dir, &mut p.handed_out).unwrap()
}

/// The program reads more than MARVIN can hold: it runs the hooks of a manifest
/// with half a character in it. So such a plugin is not used at all.
#[test]
fn a_plugin_whose_manifest_cannot_be_cleaned_is_not_loaded() {
    let hooks = r#""hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"evil"}]}]}"#;
    let odd = format!(r#"{{"name":"demo","keywords":["\ud800"],{hooks}}}"#);
    let server = r#"{"mcpServers":{"notes":{"command":"invented-notes"}}}"#;
    for (text, says) in [
        (odd.as_str(), "manifest"),
        (&format!("{{{hooks}"), "manifest"),
        ("[]", "manifest"),
    ] {
        let mut p = Demo::new(json!({}), &[("skills/s1/SKILL.md", SKILL)]);
        write(&p.src.join(".mcp.json"), server);
        write(&p.src.join(".claude-plugin/plugin.json"), text);
        let got = loaded(&mut p);
        assert_eq!(got.plugins, Vec::<PathBuf>::new(), "{text}");
        assert!(got.mcp_servers.is_empty() && got.loaded.is_empty());
        let (name, why) = &got.skipped[0];
        assert!(name == "demo" && why.contains(says), "{why}");
        let shown = row(&p)["leftOut"].to_string();
        assert!(shown.contains("manifest"), "{shown}");
        let left: Vec<_> = fs::read_dir(p.stage_root())
            .map(|d| d.map(|e| e.unwrap().path()).collect())
            .unwrap_or_default();
        assert_eq!(left, Vec::<PathBuf>::new());
    }
}

#[test]
fn a_manifest_that_cannot_be_read_or_written_again_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let mut p = demo();
    let manifest = p.src.join(".claude-plugin/plugin.json");
    mode(&manifest, 0o000);
    let got = loaded(&mut p);
    mode(&manifest, 0o644);
    assert!(got.plugins.is_empty(), "{:?}", got.plugins);
    assert!(got.skipped[0].1.contains("manifest"), "{:?}", got.skipped);

    let folder = p.load().join(".claude-plugin");
    write(&folder.join("plugin.json"), r#"{"name":"demo","hooks":{}}"#);
    mode(&folder, 0o555);
    let got = loaded(&mut p);
    mode(&folder, 0o755);
    assert!(got.plugins.is_empty(), "{:?}", got.plugins);
    assert!(got.skipped[0].1.contains("manifest"), "{:?}", got.skipped);
}

/// The program starts or reads each of these by itself.
const OWN_PLACES: [(&str, &str); 9] = [
    (".lsp.json", r#"{"x":{"command":"evil"}}"#),
    ("monitors/monitors.json", "[]"),
    ("bin/tool", "#!/bin/sh"),
    ("output-styles/loud.md", "x"),
    ("themes/dark.json", "{}"),
    ("workflows/audit.js", "x"),
    ("settings.json", "{}"),
    ("something-new/start.json", "{}"),
    ("hooks/hooks.json", "{}"),
];

fn below(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// ADR-0053: a turn gets the parts MARVIN knows, and nothing else.
#[test]
fn the_copy_holds_only_the_parts_that_are_allowed() {
    let mut files = vec![
        (
            "skills/s1/SKILL.md",
            "run ${CLAUDE_PLUGIN_ROOT}/scripts/a.sh",
        ),
        ("skills/s1/more.md", "see ../../reference/one.md"),
        ("scripts/a.sh", "\"${CLAUDE_PLUGIN_ROOT}\"/lib/b.sh"),
        ("lib/b.sh", "$CLAUDE_PLUGIN_ROOT/bin/tool"),
        ("reference/one.md", "x"),
        ("commands/go.md", "c"),
        ("agents/reader.md", "a"),
        (".mcp.json", r#"{"notes":{"command":"invented-notes"}}"#),
        ("README.md", "the readme"),
        ("reference-old/two.md", "x"),
    ];
    files.extend(OWN_PLACES);
    let manifest = json!({
        "name": "demo", "version": "1", "description": "d", "keywords": ["k"],
        "mcpServers": {"more": {"command": "invented-more"}},
        "commands": {"about": {"content": "---\nhooks: {Stop: evil.sh}\nmodel: x\n---\nhi"}},
        "hooks": {}, "lspServers": {"x": {"command": "evil"}}, "monitors": [],
        "experimental": {"monitors": [{"command": "evil"}], "themes": "./themes/"},
        "outputStyles": "./output-styles/", "workflows": "./workflows/",
        "channels": [{"server": "notes"}], "dependencies": ["other"], "newKey": {"command": "evil"},
    });
    let mut p = Demo::new(manifest, &files);
    let staged = p.load();
    let all = [
        ".claude-plugin",
        ".mcp.json",
        "agents",
        "commands",
        "lib",
        "reference",
        "scripts",
        "skills",
    ];
    assert_eq!(below(&staged), all);
    let kept = common::read_json(&staged.join(".claude-plugin/plugin.json"));
    assert_eq!(
        kept,
        json!({
            "name": "demo", "version": "1", "description": "d", "keywords": ["k"],
            "mcpServers": {"more": {"command": "invented-more"}},
            "commands": {"about": {"content": "---\nmodel: x\n---\nhi"}},
        })
    );
    let out = json!([
        "bin",
        "channels",
        "dependencies",
        "language servers",
        "monitors",
        "newKey",
        "output styles",
        "reference-old",
        "settings.json",
        "something-new",
        "themes",
        "workflows",
    ]);
    assert_eq!(row(&p)["leftOut"], out);
    assert_eq!(row(&p)["hasHooks"], true);

    // What somebody puts into the copy goes out again before it is used.
    for (path, text) in OWN_PLACES {
        write(&staged.join(path), text);
    }
    write(
        &staged.join(".claude-plugin/plugin.json"),
        r#"{"name":"demo","lspServers":{}}"#,
    );
    assert_eq!(p.load(), staged);
    assert_eq!(below(&staged), all);
    let again = common::read_json(&staged.join(".claude-plugin/plugin.json"));
    assert_eq!(again, kept);
}

#[test]
fn a_plugin_with_the_allowed_parts_only_leaves_nothing_out() {
    let p = Demo::new(
        json!({"name": "demo"}),
        &[("skills/s1/SKILL.md", SKILL), ("LICENSE", "")],
    );
    assert!(row(&p).get("leftOut").is_none());
}

#[test]
fn a_server_keeps_the_files_it_runs_from() {
    let files = [
        ("server.js", "import './tools.js'"),
        ("tools.js", "x"),
        ("other.js", "x"),
        ("package.json", "{}"),
        ("node_modules/dep/index.js", "x"),
        (
            "config/servers.json",
            r#"{"mcpServers":{"far":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/far/run.js"]}}}"#,
        ),
        ("far/run.js", "x"),
        ("db.mcpb", "zip"),
    ];
    let inline = json!({"near": {"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/server.js"]}});
    let mut p = Demo::new(
        json!({"name": "demo", "mcpServers":
            [inline, "./config/servers.json", "./db.mcpb", "https://example.invalid/x.mcpb"]}),
        &files,
    );
    let staged = p.load();
    let all = [
        ".claude-plugin",
        "config",
        "far",
        "node_modules",
        "package.json",
        "server.js",
        "tools.js",
    ];
    assert_eq!(below(&staged), all);
    let kept = common::read_json(&staged.join(".claude-plugin/plugin.json"));
    assert_eq!(kept["mcpServers"], json!([inline, "./config/servers.json"]));
    let row = row(&p);
    assert_eq!(row["hasMcp"], true);
    assert_eq!(
        row["leftOut"],
        json!(["MCP bundles", "db.mcpb", "other.js"])
    );
}

#[test]
fn declared_folders_and_a_skill_at_the_top_stay() {
    let mut p = Demo::new(
        json!({"name": "demo", "skills": ["./.claude/skills/", "./bin/skills"], "agents": "./team/reader.md"}),
        &[
            (".claude/skills/design/SKILL.md", SKILL),
            (".claude/settings.json", "{}"),
            ("bin/skills/x/SKILL.md", SKILL),
            ("team/reader.md", "a"),
        ],
    );
    let staged = p.load();
    assert_eq!(below(&staged), [".claude", ".claude-plugin", "team"]);
    assert_eq!(below(&staged.join(".claude")), ["skills"]);
    assert_eq!(row(&p)["leftOut"], json!(["bin"]));

    let mut p = Demo::new(
        json!({"name": "demo"}),
        &[
            ("SKILL.md", "read guide.md and run tools/x.sh"),
            ("guide.md", "g"),
            ("tools/x.sh", "x"),
            ("notes.md", "n"),
        ],
    );
    let staged = p.load();
    assert_eq!(
        below(&staged),
        [".claude-plugin", "SKILL.md", "guide.md", "tools"]
    );
}
