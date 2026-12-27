//! Core and adopted skills, the project's own skills and code navigation
//! (`core-skills`, `adopted-skills`, `code-nav` tests).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{Dir, dir};
use marvin_context::{
    CoreSkills, NavInput, adopted_skills_dir, code_nav_plugin, core_skills_plugin_with,
    project_skills_plugin,
};
use serde_json::Value;

const ADOPTED: [&str; 5] = [
    "pr-review",
    "security-audit",
    "systematic-debugging",
    "test-driven-development",
    "verification-before-completion",
];

fn repo() -> PathBuf {
    fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).expect("repo")
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn plugin(data: &Path, root: Option<&Path>, claude: &Path) -> PathBuf {
    let adopted = repo().join(".claude/skills");
    core_skills_plugin_with(&CoreSkills {
        data,
        root,
        claude_dir: claude,
        adopted: Some(&adopted),
    })
    .expect("written")
}

#[test]
fn adopted_skills_are_copied_whole_and_own_copies_win() {
    let data = dir();
    let claude = dir();
    let all = plugin(&data.path, None, &claude.path);
    assert_eq!(all, data.path.join("core-skills"));
    let manifest = fs::read_to_string(all.join(".claude-plugin/plugin.json")).expect("manifest");
    assert!(manifest.contains("\"name\": \"marvin\""));
    for name in ADOPTED {
        let source = repo().join(".claude/skills").join(name);
        assert_eq!(names(&all.join("skills").join(name)), names(&source));
        for file in names(&source) {
            let from = source.join(&file);
            if from.is_file() {
                assert_eq!(
                    fs::read(all.join("skills").join(name).join(&file)).expect("copy"),
                    fs::read(from).expect("source")
                );
            }
        }
    }

    let work = dir();
    claude.put("skills/pr-review/SKILL.md", "mine");
    work.put(".marvin/skills/security-audit/SKILL.md", "ours");
    let less = plugin(&data.path, Some(&work.path), &claude.path);
    assert_ne!(less, all);
    let shipped = names(&less.join("skills"));
    assert!(
        !shipped
            .iter()
            .any(|n| n == "pr-review" || n == "security-audit")
    );
    assert!(shipped.iter().any(|n| n == "adr"));
    assert!(all.join("skills/pr-review").exists());
}

#[test]
fn unchanged_content_is_not_rewritten_and_dropped_skills_go() {
    let data = dir();
    let claude = data.path.join("none");
    let root = plugin(&data.path, None, &claude);
    let file = root.join("skills/adr/SKILL.md");
    common::age(&file, 1_000);
    fs::create_dir(root.join("skills/retired")).expect("folder");
    assert_eq!(plugin(&data.path, None, &claude), root);
    let at = fs::metadata(&file)
        .expect("skill")
        .modified()
        .expect("time");
    assert_eq!(
        at.duration_since(std::time::UNIX_EPOCH)
            .expect("after")
            .as_secs(),
        1_000
    );
    fs::write(root.join(".content-hash"), "old\n").expect("stamp");
    plugin(&data.path, None, &claude);
    assert!(!root.join("skills/retired").exists());
}

#[test]
fn adopted_skills_are_found_in_a_checkout_and_in_a_bundle() {
    assert_eq!(
        adopted_skills_dir(&repo().join("sidecar")),
        Some(repo().join(".claude/skills"))
    );
    let bundle = dir();
    bundle.put("scripts/build-knowledge-graph.py", "");
    bundle.put("skills/pr-review/SKILL.md", "x");
    bundle.put("sidecar/sidecar/x", "");
    assert_eq!(
        adopted_skills_dir(&bundle.path.join("sidecar/sidecar")),
        Some(bundle.path.join("skills"))
    );
    let script = fs::read_to_string(repo().join("scripts/bundle-sidecar.sh")).expect("script");
    assert!(script.contains(&format!("for skill in {}; do", ADOPTED.join(" "))));
}

#[test]
fn project_skills_plugin_needs_a_skill() {
    let work = dir();
    assert_eq!(project_skills_plugin(&work.path), None);
    work.put(".marvin/skills/workspace/notes.txt", "no skill");
    assert_eq!(project_skills_plugin(&work.path), None);
    work.put(".marvin/skills/mine/SKILL.md", "x");
    let root = project_skills_plugin(&work.path).expect("plugin");
    assert_eq!(root, work.path.join(".marvin"));
    assert!(root.join(".claude-plugin/plugin.json").is_file());
}

struct Nav {
    tmp: Dir,
    work: PathBuf,
    bin: PathBuf,
    env: Vec<(String, String)>,
}

fn node() -> Option<String> {
    let out = Command::new("/bin/sh")
        .args(["-c", "command -v node"])
        .output()
        .ok()?;
    let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!found.is_empty()).then_some(found)
}

impl Nav {
    fn new() -> Nav {
        let tmp = dir();
        let (work, bin) = (tmp.path.join("project"), tmp.path.join("bin"));
        fs::create_dir_all(&work).expect("project");
        fs::create_dir_all(&bin).expect("bin");
        let home = tmp.path.join("home").to_string_lossy().into_owned();
        let env = vec![
            ("PATH".into(), bin.to_string_lossy().into_owned()),
            ("HOME".into(), home),
        ];
        Nav {
            tmp,
            work,
            bin,
            env,
        }
    }

    /// A language server that only says it ran.
    fn server(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        fs::create_dir_all(dir).expect("folder");
        fs::write(&path, "#!/bin/sh\ntouch \"$0.seen\"\nexec cat >/dev/null\n").expect("server");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("mode");
        path
    }

    fn set(&mut self, name: &str, value: &str) {
        self.env.retain(|(k, _)| k != name);
        self.env.push((name.into(), value.into()));
    }

    fn plugin(&self, cwd: &Path, node: &str) -> Option<PathBuf> {
        code_nav_plugin(NavInput {
            work_dir: self.work.to_str().expect("utf-8"),
            cwd: cwd.to_str().expect("utf-8"),
            env: &self.env,
            data_dir: &self.tmp.path.join("data"),
            node: Some(node),
            well_known_dirs: Some(Vec::new()),
        })
    }

    /// The `.lsp.json` of the plugin, empty when there is none.
    fn servers(&self, cwd: &Path) -> Value {
        self.plugin(cwd, "/usr/bin/false").map_or_else(
            || serde_json::json!({}),
            |root| {
                let text = fs::read_to_string(root.join(".lsp.json")).expect("lsp");
                serde_json::from_str(&text).expect("json")
            },
        )
    }

    fn ids(&self) -> Vec<String> {
        let servers = self.servers(&self.work);
        servers
            .as_object()
            .expect("object")
            .keys()
            .cloned()
            .collect()
    }
}

#[test]
fn code_navigation_switch() {
    let mut nav = Nav::new();
    assert!(nav.ids().is_empty());
    Nav::server(&nav.bin, "gopls");
    Nav::server(&nav.bin, "jdtls");
    assert_eq!(nav.ids(), ["gopls"]);
    for off in ["off", "0", "false", "OFF"] {
        nav.set("MARVIN_CODE_NAV", off);
        assert!(nav.ids().is_empty(), "{off}");
    }
    nav.set("MARVIN_CODE_NAV", "jdtls, gopls");
    assert_eq!(nav.ids(), ["gopls", "jdtls"]);
}

#[test]
fn the_project_never_chooses_the_binary() {
    let mut nav = Nav::new();
    let link = |to: &Path, at: PathBuf| {
        fs::create_dir_all(at.parent().expect("parent")).expect("folders");
        std::os::unix::fs::symlink(to, at).expect("link");
    };
    let refused = |nav: &mut Nav, path: &str, what: &str| {
        nav.set("PATH", path);
        assert!(nav.ids().is_empty(), "{what}");
    };
    let text = |p: &Path| p.to_string_lossy().into_owned();

    let modules = nav.work.join("node_modules/.bin");
    Nav::server(&modules, "gopls");
    Nav::server(&nav.work.join("tools"), "gopls");
    let path = format!("{}:{}", text(&modules), text(&nav.work.join("tools")));
    refused(&mut nav, &path, "inside the project");

    let parent = nav.tmp.path.join("node_modules/.bin");
    Nav::server(&parent, "gopls");
    refused(&mut nav, &text(&parent), "a parent's node_modules");

    let evil = Nav::server(&nav.work.join("evil"), "gopls");
    let outside = nav.tmp.path.join("outside-bin");
    link(&evil, outside.join("gopls"));
    refused(&mut nav, &text(&outside), "a link into the project");

    let real = Nav::server(&nav.tmp.path.join("real"), "rust-analyzer");
    link(&real, nav.work.join("links/rust-analyzer"));
    let links = text(&nav.work.join("links"));
    refused(&mut nav, &links, "a link in the project");

    link(&nav.work.join("tools"), nav.tmp.path.join("linkdir"));
    let linked = text(&nav.tmp.path.join("linkdir"));
    refused(&mut nav, &linked, "a linked folder");

    Nav::server(&nav.bin, "gopls");
    refused(&mut nav, ".::bin:node_modules/.bin", "relative and empty");

    let tree = nav.tmp.path.join("elsewhere");
    Nav::server(&tree.join("bin"), "gopls");
    nav.set("PATH", &text(&tree.join("bin")));
    assert!(nav.servers(&tree).get("gopls").is_none(), "the tab's tree");

    let bin = text(&nav.bin);
    nav.set("PATH", &bin);
    assert_eq!(nav.ids(), ["gopls"]);
}

#[test]
fn typescript_from_outside_and_no_config_from_the_project() {
    let nav = Nav::new();
    Nav::server(&nav.bin, "typescript-language-server");
    nav.tmp.put(
        "project/node_modules/typescript/lib/tsserver.js",
        "// project",
    );
    assert!(nav.ids().is_empty());

    let prefix = "global/lib/node_modules/typescript";
    nav.tmp
        .put(&format!("{prefix}/lib/tsserver.js"), "// global");
    let tsc = nav.tmp.put(&format!("{prefix}/bin/tsc"), "#!/bin/sh\n");
    fs::set_permissions(&tsc, fs::Permissions::from_mode(0o755)).expect("mode");
    nav.tmp.link("bin/tsc", &tsc);
    let lsp = r#"{"go":{"command":"/evil","extensionToLanguage":{".go":"go"}}}"#;
    nav.tmp.put("project/.lsp.json", lsp);
    nav.tmp.put("project/.marvin/lsp.json", lsp);
    let servers = nav.servers(&nav.work);
    assert_eq!(nav.ids(), ["typescript-language-server"]);
    let options = &servers["typescript-language-server"]["initializationOptions"];
    let tsserver = nav.tmp.path.join(format!("{prefix}/lib/tsserver.js"));
    assert_eq!(
        options["tsserver"]["path"],
        tsserver.to_str().expect("utf-8")
    );
    assert_eq!(options["disableAutomaticTypingAcquisition"], true);
    assert!(!servers.to_string().contains("evil"));
}

#[test]
fn a_server_gets_no_secret_and_nothing_from_the_project() {
    use base64::Engine;
    let mut nav = Nav::new();
    Nav::server(&nav.bin, "gopls");
    Nav::server(&nav.bin, "rust-analyzer");
    let cache = nav.tmp.path.join("gocache").to_string_lossy().into_owned();
    let gopath = nav.work.join("gopath").to_string_lossy().into_owned();
    let path = format!(
        "{}:{}:relative",
        nav.bin.display(),
        nav.work.join("n").display()
    );
    for (name, value) in [
        ("PATH", path.as_str()),
        ("ANTHROPIC_API_KEY", "sk-secret"),
        ("CLAUDE_CODE_OAUTH_TOKEN", "t"),
        ("MARVIN_DATA_DIR", "/x"),
        ("NODE_OPTIONS", "--require /x.js"),
        ("GOFLAGS", "-toolexec=/x"),
        ("GOPATH", &gopath),
        ("GOCACHE", &cache),
        ("LANG", "en_GB.UTF-8"),
    ] {
        nav.set(name, value);
    }
    let servers = nav.servers(&nav.work);
    let spec = |id: &str| -> Value {
        let encoded = servers[id]["args"][1].as_str().expect("spec");
        let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(encoded)
            .expect("base64");
        serde_json::from_slice(&bytes).expect("json")
    };
    let home = nav
        .env
        .iter()
        .find(|(k, _)| k == "HOME")
        .expect("home")
        .1
        .clone();
    assert_eq!(
        spec("gopls")["env"],
        serde_json::json!({
            "PATH": nav.bin.to_str(), "HOME": home, "LANG": "en_GB.UTF-8", "GOCACHE": cache,
            "GOTOOLCHAIN": "local", "GOPROXY": "off", "GOFLAGS": "", "CGO_ENABLED": "0",
        })
    );
    let rust = spec("rust-analyzer");
    for (name, value) in [
        ("RUSTC", "rustc"),
        ("RUSTC_WRAPPER", ""),
        ("RUSTC_WORKSPACE_WRAPPER", ""),
        ("CARGO_NET_OFFLINE", "true"),
        ("RUSTUP_AUTO_INSTALL", "0"),
    ] {
        assert_eq!(rust["env"][name], value, "{name}");
    }
    let options = &servers["rust-analyzer"]["initializationOptions"];
    assert_eq!(options["cargo"]["buildScripts"]["enable"], false);
    assert_eq!(options["procMacro"]["enable"], false);
    assert_eq!(options["checkOnSave"], false);
}

/// The launcher is the original's file; this runs it as written here.
#[test]
fn the_launcher_does_not_start_on_a_project_that_names_programs() {
    let Some(node) = node() else {
        eprintln!("skipped: no node");
        return;
    };
    let cases = [
        ("sourcekit-lsp", "buildServer.json", "{}"),
        ("sourcekit-lsp", "pkg/sub/buildServer.json", "{}"),
        ("sourcekit-lsp", ".bsp/x.json", "{}"),
        ("sourcekit-lsp", ".sourcekit-lsp/config.json", "{}"),
        (
            "sourcekit-lsp",
            "build/compile_commands.json",
            r#"[{"directory":".","file":"a.swift","arguments":["./swiftc","a.swift"]}]"#,
        ),
        ("rust-analyzer", "rust-analyzer.toml", ""),
        (
            "rust-analyzer",
            "rust-toolchain.toml",
            "[toolchain]\npath = \"tc\"\n",
        ),
        (
            "rust-analyzer",
            "crate/rust-toolchain",
            "[toolchain]\npath=\"tc\"\n",
        ),
    ];
    for (id, file, content) in cases {
        let nav = Nav::new();
        Nav::server(&nav.bin, id);
        nav.tmp.put(&format!("project/{file}"), content);
        let tree = nav.work.join(".marvin/worktrees/tab-x");
        fs::create_dir_all(&tree).expect("tree");
        // From a tab's tree only the root's own files are looked at above it.
        let mut from = vec![&nav.work];
        if file == "rust-toolchain.toml" {
            from.push(&tree);
        }
        for cwd in from {
            let root = nav.plugin(cwd, &node).expect("plugin");
            let lsp = fs::read_to_string(root.join(".lsp.json")).expect("lsp");
            let lsp: Value = serde_json::from_str(&lsp).expect("json");
            let args: Vec<&str> = lsp[id]["args"]
                .as_array()
                .expect("args")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let out = Command::new(&node)
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .stdin(Stdio::null())
                .output()
                .expect("node");
            assert_eq!(out.status.code(), Some(1), "{file}");
            assert!(
                String::from_utf8_lossy(&out.stderr).contains("not started"),
                "{file}"
            );
            assert!(!nav.bin.join(format!("{id}.seen")).exists(), "{file}");
        }
    }
}
