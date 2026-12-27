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
    write(&first.join("marker"), "");
    assert_eq!(p.load(), first);
    assert!(first.join("marker").exists());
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
