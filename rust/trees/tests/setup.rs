//! `worktree-setup.test.ts`, and the lifecycle cases of `worktrees.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_trees::setup::{
    SetupConfig, expand_port_refs, matches_include, read_setup_config, reserved_env_names,
};
use marvin_trees::worktrees::{list_worktrees, text, worktree_slug};
use serde_json::{Value, json};

#[test]
fn matches_include_anchored_unanchored_globs_and_directories() {
    for (pattern, rel, wanted) in [
        ("/.env", ".env", true),
        ("/.env", "sub/.env", false),
        (".env", "sub/.env", true),
        ("*.local", "config/app.local", true),
        ("*.local", "config/app.locale", false),
        ("config/**", "config/deep/file.json", true),
        ("dir/", "dir/inner.txt", true),
        ("dir/", "dir", true),
        ("# comment", "anything", false),
    ] {
        assert_eq!(matches_include(pattern, rel), wanted, "{pattern} {rel}");
    }
}

fn repo() -> Repo {
    let repo = Repo::new();
    repo.commit(".gitignore", "node_modules/\n.env\n*.local\nbuild/\n");
    write(&repo.dir, "node_modules/pkg/index.js", "// dep\n");
    write(&repo.dir, ".env", "SECRET=1\n");
    write(&repo.dir, "app.local", "local\n");
    write(&repo.dir, "build/out.txt", "built\n");
    repo
}

fn config(repo: &Repo, value: Value) {
    write(&repo.dir, ".marvin/worktree.json", &value.to_string());
}

fn is_link(path: String) -> bool {
    fs::symlink_metadata(path).unwrap().file_type().is_symlink()
}

async fn tree(repo: &Repo, session: &str) -> String {
    text(&repo.tab(session, None).await, "path").to_string()
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names
}

#[tokio::test]
async fn detects_dependency_dirs_and_env_files_never_build_output() {
    let repo = repo();
    write(&repo.dir, "apps/web/node_modules/x/i.js", "");
    fs::create_dir_all(repo.path(".venv/bin")).unwrap();
    repo.commit(
        ".gitignore",
        "node_modules/\n.env\n*.local\nbuild/\n.venv/\n",
    );
    let found = repo.detect_setup(&repo.dir).await.unwrap();
    assert_eq!(
        sorted(found.symlink_directories),
        [".venv", "apps/web/node_modules", "node_modules"]
    );
    assert_eq!(found.copy_ignored, [".env", "*.local"]);
    assert!(found.honor_worktree_include);
}

#[tokio::test]
async fn without_a_config_detection_is_used_and_written_for_the_user() {
    let repo = repo();
    let (first, detected, _) = repo.read_or_detect_setup(&repo.dir).await;
    assert!(detected);
    assert_eq!(first.symlink_directories, ["node_modules"]);
    let written: Value = serde_json::from_str(&read(&repo.dir, ".marvin/worktree.json")).unwrap();
    assert_eq!(written["detected"], true);
    assert_eq!(written["symlinkDirectories"], json!(["node_modules"]));
    config(&repo, json!({"symlinkDirectories": [], "copyIgnored": []}));
    let (second, detected, _) = repo.read_or_detect_setup(&repo.dir).await;
    assert!(!detected && second.symlink_directories.is_empty());
    let path = tree(&repo, "s-detect").await;
    let report = repo.prepare_setup(&repo.dir, &path, &first).await.unwrap();
    assert_eq!(report.symlinked, ["node_modules"]);
    assert!(is_link(format!("{path}/node_modules")));
    assert_eq!(read(&path, ".env"), "SECRET=1\n");
}

#[tokio::test]
async fn does_nothing_without_configuration() {
    let repo = repo();
    let path = tree(&repo, "s0").await;
    let report = repo
        .prepare_setup(&repo.dir, &path, &read_setup_config(&repo.dir))
        .await
        .unwrap();
    assert_eq!(
        report.value(),
        json!({"symlinked": [], "copied": [], "skipped": []})
    );
    assert!(!exists(format!("{path}/.env")) && !exists(format!("{path}/node_modules")));
}

#[tokio::test]
async fn links_configured_dirs_and_copies_ignored_matches_never_tracked_ones() {
    let repo = repo();
    config(
        &repo,
        json!({"symlinkDirectories": ["node_modules", "missing-dir", "../escape"],
        "copyIgnored": [".env", "*.local", "README.md"]}),
    );
    let read_back = read_setup_config(&repo.dir);
    assert_eq!(
        read_back.symlink_directories,
        ["node_modules", "missing-dir"]
    );
    let path = tree(&repo, "s1").await;
    let report = repo
        .prepare_setup(&repo.dir, &path, &read_back)
        .await
        .unwrap();
    assert_eq!(report.symlinked, ["node_modules"]);
    assert!(is_link(format!("{path}/node_modules")));
    assert!(report.skipped.iter().any(|(p, _)| p == "missing-dir"));
    assert_eq!(sorted(report.copied), [".env", "app.local"]);
    assert_eq!(read(&path, ".env"), "SECRET=1\n");
    assert!(!exists(format!("{path}/build")));
}

#[tokio::test]
async fn the_graph_is_never_linked() {
    let repo = repo();
    write(&repo.dir, "graphify-out/graph.json", "{}");
    write(&repo.dir, "apps/web/graphify-out/graph.json", "{}");
    repo.commit(".gitignore", "node_modules/\ngraphify-out/\n.env\n");
    let found = repo.detect_setup(&repo.dir).await.unwrap();
    assert_eq!(found.symlink_directories, ["node_modules"]);
    // A file that names it does not get it either, and is told so.
    let named = [
        "node_modules",
        "graphify-out",
        "./Graphify-Out",
        "graphify-out/cache",
        "apps/web/graphify-out",
    ];
    config(&repo, json!({"symlinkDirectories": named}));
    let path = tree(&repo, "s-graph").await;
    let report = repo
        .prepare_setup(&repo.dir, &path, &read_setup_config(&repo.dir))
        .await
        .unwrap();
    assert_eq!(report.symlinked, ["node_modules"]);
    let why = "the tab gets its own copy of the graph";
    let said: Vec<&str> = report
        .skipped
        .iter()
        .filter(|(_, reason)| reason == why)
        .map(|(dir, _)| dir.as_str())
        .collect();
    assert_eq!(said, &named[1..]);
    assert!(fs::symlink_metadata(format!("{path}/graphify-out")).is_err());
}

#[tokio::test]
async fn a_linked_dir_never_shows_in_git_status() {
    let repo = repo();
    config(&repo, json!({"symlinkDirectories": ["node_modules"]}));
    let path = tree(&repo, "s2").await;
    let read_back = read_setup_config(&repo.dir);
    repo.prepare_setup(&repo.dir, &path, &read_back)
        .await
        .unwrap();
    assert_eq!(git_in(&path, &["status", "--porcelain"]), "");
    assert!(read(&repo.dir, ".git/info/exclude").contains("/node_modules\n"));
    assert!(!read(&repo.dir, ".gitignore").contains("/node_modules\n"));
    repo.prepare_setup(&repo.dir, &path, &read_back)
        .await
        .unwrap();
    assert_eq!(
        read(&repo.dir, ".git/info/exclude")
            .split("/node_modules\n")
            .count(),
        2
    );
}

#[tokio::test]
async fn honours_worktreeinclude_and_never_overwrites() {
    let repo = repo();
    write(&repo.dir, ".worktreeinclude", "# secrets\n.env\nbuild/\n");
    let path = tree(&repo, "s2").await;
    write(&path, ".env", "ALREADY=1\n");
    let report = repo
        .prepare_setup(&repo.dir, &path, &SetupConfig::default())
        .await
        .unwrap();
    assert_eq!(report.copied, ["build/out.txt"]);
    let why = &report.skipped.iter().find(|(p, _)| p == ".env").unwrap().1;
    assert!(why.contains("already present"), "{why}");
    assert_eq!(read(&path, ".env"), "ALREADY=1\n");
    config(&repo, json!({"honorWorktreeInclude": false}));
    let second = tree(&repo, "s3").await;
    let report = repo
        .prepare_setup(&repo.dir, &second, &read_setup_config(&repo.dir))
        .await
        .unwrap();
    assert!(report.copied.is_empty());
}

#[test]
fn a_malformed_config_reads_as_the_defaults() {
    let repo = repo();
    write(&repo.dir, ".marvin/worktree.json", "{nope");
    assert_eq!(read_setup_config(&repo.dir), SetupConfig::default());
}

fn env_of(value: Value) -> Vec<(String, String)> {
    let (_root, dir) = temp();
    write(
        &dir,
        ".marvin/worktree.json",
        &json!({ "env": value }).to_string(),
    );
    read_setup_config(&dir).env
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn env_reads_a_plain_string_map_and_coerces_numbers_and_booleans() {
    assert_eq!(
        env_of(json!({"TESTCONTAINERS_REUSE_ENABLE": "false", "PGPORT": "0"})),
        pairs(&[("TESTCONTAINERS_REUSE_ENABLE", "false"), ("PGPORT", "0")])
    );
    assert_eq!(
        env_of(json!({"PORT": 5432, "DEBUG": true})),
        pairs(&[("PORT", "5432"), ("DEBUG", "true")])
    );
}

#[test]
fn env_drops_entries_that_are_not_usable_and_caps_count_and_length() {
    let found = env_of(
        json!({"not-a-name": "x", "2START": "x", "GOOD": "y", "NESTED": {"a": 1}, "NULLY": null}),
    );
    assert_eq!(found, pairs(&[("GOOD", "y")]));
    let mut many = serde_json::Map::new();
    for i in 0..200 {
        many.insert(format!("V{i}"), "x".into());
    }
    many.insert("HUGE".into(), "x".repeat(5000).into());
    let found = env_of(many.into());
    assert!(found.len() <= 64 && !found.iter().any(|(k, _)| k == "HUGE"));
}

#[test]
fn env_defaults_to_empty_and_a_malformed_file_is_not_fatal() {
    let (_root, dir) = temp();
    write(
        &dir,
        ".marvin/worktree.json",
        r#"{"symlinkDirectories":["node_modules"]}"#,
    );
    assert!(read_setup_config(&dir).env.is_empty());
    write(&dir, ".marvin/worktree.json", "{ not json");
    assert!(read_setup_config(&dir).env.is_empty());
}

#[test]
fn env_refuses_names_that_choose_which_code_runs() {
    let found = env_of(
        json!({"PATH": "/tmp/evil", "NODE_OPTIONS": "--require /tmp/evil.js",
        "DYLD_INSERT_LIBRARIES": "/tmp/evil.dylib", "LD_PRELOAD": "/tmp/evil.so", "GIT_SSH_COMMAND": "/tmp/evil",
        "HOME": "/tmp", "ANTHROPIC_API_KEY": "sk-leak", "CLAUDE_CODE_ENABLE_TASKS": "1", "MARVIN_DATA_DIR": "/tmp",
        "path": "/tmp/evil", "TESTCONTAINERS_REUSE_ENABLE": "false"}),
    );
    assert_eq!(found, pairs(&[("TESTCONTAINERS_REUSE_ENABLE", "false")]));
}

const REFUSED: &str = "BASH_ENV ENV ZDOTDIR SHELLOPTS BASHOPTS PS4 PROMPT_COMMAND FPATH XDG_CONFIG_HOME CURL_HOME \
LESSOPEN LESSCLOSE MANPAGER BROWSER USER LOGNAME CFFIXED_USER_HOME SSH_AUTH_SOCK \
HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy \
SSL_CERT_FILE SSL_CERT_DIR SSLKEYLOGFILE REQUESTS_CA_BUNDLE CURL_CA_BUNDLE NODE_TLS_REJECT_UNAUTHORIZED NODE_EXTRA_CA_CERTS \
GIT_DIR GIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_NAMESPACE \
GIT_SSL_NO_VERIFY GIT_SSL_CAINFO GIT_ALLOW_PROTOCOL GIT_EXEC_PATH GIT_TEMPLATE_DIR GIT_ASKPASS GIT_PROXY_COMMAND \
GIT_PAGER GIT_EDITOR GIT_SEQUENCE_EDITOR GIT_CONFIG_COUNT GIT_CONFIG_KEY_0 GIT_CONFIG_VALUE_0 GIT_CONFIG_PARAMETERS GIT_CONFIG_SYSTEM \
npm_config_script_shell npm_config_shell npm_config_userconfig npm_config_globalconfig npm_config_node_options \
npm_config_prefix npm_config_registry NPM_CONFIG_USERCONFIG pnpm_config_registry pnpm_config_script_shell \
npm_config_git npm_config_node_gyp npm_config_init_module npm_config_pnpmfile npm_config_global_pnpmfile \
npm_config_proxy npm_config_https_proxy npm_config_strict_ssl npm_config_cafile npm_config_ca \
YARN_YARN_PATH YARN_RC_FILENAME YARN_NPM_REGISTRY_SERVER COREPACK_HOME COREPACK_NPM_REGISTRY \
BUN_OPTIONS BUN_INSPECT_PRELOAD BUN_CONFIG_REGISTRY DENO_CERT NODE_REPL_EXTERNAL_MODULE PERL5LIB PERL5DB \
PYTHONHOME PYTHONUSERBASE PYTHONEXECUTABLE PYTHONPYCACHEPREFIX PYTHONBREAKPOINT PYTHONWARNINGS \
PIP_CONFIG_FILE PIP_INDEX_URL PIP_EXTRA_INDEX_URL PIP_TRUSTED_HOST PIP_CERT PIP_PROXY \
UV_CONFIG_FILE UV_INDEX UV_INDEX_URL UV_DEFAULT_INDEX UV_EXTRA_INDEX_URL UV_PYTHON \
RUBYLIB RUBYGEMS_GEMDEPS GEMRC \
_JAVA_OPTIONS JDK_JAVA_OPTIONS GRADLE_OPTS GOFLAGS MAKEFLAGS GNUMAKEFLAGS PHPRC PHP_INI_SCAN_DIR KUBECONFIG \
RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER";

#[test]
fn env_refuses_each_reserved_name() {
    for name in REFUSED.split_whitespace() {
        let found = env_of(json!({ name: "./x", "KEPT": "y" }));
        assert_eq!(found, pairs(&[("KEPT", "y")]), "{name}");
    }
}

#[test]
fn env_keeps_ordinary_names() {
    for name in "PORT DATABASE_URL DOCKER_HOST TESTCONTAINERS_REUSE_ENABLE TESTCONTAINERS_HOST_OVERRIDE COMPOSE_PROJECT_NAME npm_config_cache JAVA_TOOL_OPTIONS MAVEN_OPTS GRADLE_USER_HOME".split(' ') {
        assert_eq!(env_of(json!({ name: "v" })), pairs(&[(name, "v")]), "{name}");
    }
}

#[tokio::test]
async fn env_is_never_guessed() {
    let repo = Repo::new();
    assert!(repo.detect_setup(&repo.dir).await.unwrap().env.is_empty());
}

#[tokio::test]
async fn a_projects_env_map_keeps_the_toolchain_and_names_what_is_not_applied() {
    let repo = Repo::new();
    config(
        &repo,
        json!({"env": {"JAVA_HOME": "/opt/jdk", "GOCACHE": "/tmp/gc", "DEVELOPER_DIR": "./dev", "PATH": "./bin"}}),
    );
    let env = expand_port_refs(&read_setup_config(&repo.dir).env, None);
    for (k, v) in [("JAVA_HOME", "/opt/jdk"), ("GOCACHE", "/tmp/gc")] {
        assert!(env.contains(&(k.to_string(), v.to_string())), "{env:?}");
    }
    assert_eq!(reserved_env_names(&repo.dir), ["DEVELOPER_DIR", "PATH"]);
    fs::create_dir(repo.path("wt")).unwrap();
    let report = repo
        .prepare_setup(&repo.dir, &repo.path("wt"), &read_setup_config(&repo.dir))
        .await
        .unwrap();
    assert_eq!(report.not_applied, ["DEVELOPER_DIR", "PATH"]);
}

#[tokio::test]
async fn creates_a_registered_worktree_excluded_from_status_and_removes_it_keeping_the_branch() {
    let repo = Repo::new();
    let rec = repo
        .create_worktree(&repo.dir, "Add login page")
        .await
        .unwrap();
    assert_eq!(text(&rec, "branch"), "marvin/add-login-page");
    assert!(exists(format!("{}/README.md", text(&rec, "path"))));
    let slugs: Vec<String> = list_worktrees(&repo.dir)
        .iter()
        .map(|w| text(w, "slug").to_string())
        .collect();
    assert_eq!(slugs, ["add-login-page"]);
    assert!(
        !repo
            .git(&["status", "--short"])
            .contains(".marvin/worktrees")
    );
    assert!(read(&repo.dir, ".git/info/exclude").contains(".marvin/worktrees/"));
    let second = repo
        .create_worktree(&repo.dir, "Add login page")
        .await
        .unwrap();
    assert_eq!(text(&second, "slug"), "add-login-page-2");
    let out = repo
        .remove_worktree(&repo.dir, "add-login-page", false)
        .await
        .unwrap();
    assert!(out.removed.is_some(), "{:?}", out.refused);
    assert!(!exists(text(&rec, "path")));
    assert!(
        repo.git(&["branch", "--list", "marvin/*"])
            .contains("marvin/add-login-page")
    );
}

#[test]
fn slugs_are_bounded_and_safe() {
    assert_eq!(
        worktree_slug("  Fix: the (weird) thing!! "),
        "fix-the-weird-thing"
    );
    assert!(worktree_slug(&"x".repeat(100)).len() <= 40);
    assert_eq!(worktree_slug("///"), "task");
}
