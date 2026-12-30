//! skill-installer, install-at-ref, clone-args and install-update .test.ts,
//! over local repositories.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Fixture, write};
use marvin_settings::provenance::{self, Source};
use marvin_settings::routes::{self, Reply};
use marvin_settings::skill_installer::{self as si, Add, GitUrl};
use marvin_settings::{git, library, plugin_installer as pi, safety, skills};
use serde_json::{Value, json};

fn git_url(clone_url: &str, branch: Option<&str>, subpath: Option<&str>) -> GitUrl {
    GitUrl {
        clone_url: clone_url.into(),
        branch: branch.map(Into::into),
        subpath: subpath.map(Into::into),
    }
}

// skill-installer.test.ts
#[test]
fn a_plain_github_url_clones_the_repository() {
    assert_eq!(
        si::parse_git_url("https://github.com/anthropics/skills"),
        Some(git_url(
            "https://github.com/anthropics/skills.git",
            None,
            None
        ))
    );
}

#[test]
fn a_tree_url_gives_branch_and_folder() {
    assert_eq!(
        si::parse_git_url("https://github.com/owner/repo/tree/main/skills/pdf"),
        Some(git_url(
            "https://github.com/owner/repo.git",
            Some("main"),
            Some("skills/pdf")
        ))
    );
}

#[test]
fn ssh_passes_and_junk_is_rejected() {
    let ssh = si::parse_git_url("git@github.com:owner/repo.git").unwrap();
    assert_eq!(ssh.clone_url, "git@github.com:owner/repo.git");
    assert_eq!(si::parse_git_url("not a url"), None);
}

fn skill_in(dir: &Path, name: &str, description: &str) {
    write(
        &dir.join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: {description}\n---\n\nbody\n"),
    );
}

#[test]
fn discovery_finds_every_skill_folder() {
    let f = Fixture::new();
    let root = f.base().join("disc");
    skill_in(&root.join("alpha"), "alpha", "the alpha skill");
    skill_in(&root.join("nested/beta"), "beta", "the beta skill");
    write(&root.join("docs/README.md"), "hi");
    let mut names: Vec<String> = si::discover(&root).into_iter().map(|s| s.name).collect();
    names.sort();
    assert_eq!(names, ["alpha", "beta"]);
}

/// A repository with one folder per skill.
fn repo(f: &Fixture, name: &str, skills: &[(&str, &str)]) -> PathBuf {
    let files: Vec<(String, String)> = skills
        .iter()
        .map(|(n, body)| {
            let text = format!("---\nname: {n}\ndescription: {n} skill\n---\n\n{body}\n");
            (format!("{n}/SKILL.md"), text)
        })
        .collect();
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    f.repo(name, &files)
}

fn add(f: &Fixture, url: &str, wd: &Path, only: &[&str], plugin: Option<&str>) -> Value {
    let input = Add {
        url,
        project: true,
        work_dir: Some(wd),
        only: (!only.is_empty()).then(|| only.to_vec()),
        plugin,
    };
    let result = si::add(&f.ctx(), &input).unwrap();
    assert_eq!(f.tmp_entries(), 0, "clones are removed");
    result
}

fn names(list: &Value) -> Vec<&str> {
    let mut out: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    out.sort();
    out
}

fn dir_of(wd: &Path, name: &str) -> PathBuf {
    wd.join(".marvin/skills").join(name)
}

#[test]
fn a_single_skill_repository_installs() {
    let f = Fixture::new();
    let r = repo(&f, "r", &[("solo-skill", "only one")]);
    let wd = f.project("ws");
    let res = add(&f, r.to_str().unwrap(), &wd, &[], None);
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(names(&res["installed"]), ["solo-skill"]);
    assert!(dir_of(&wd, "solo-skill").join("SKILL.md").exists());
}

#[test]
fn several_skills_without_a_selection_give_the_list() {
    let f = Fixture::new();
    let r = repo(&f, "r", &[("one", "first"), ("two", "second")]);
    let wd = f.project("ws");
    let res = add(&f, r.to_str().unwrap(), &wd, &[], None);
    assert!(res.get("installed").is_none());
    assert_eq!(names(&res["available"]), ["one", "two"]);
    assert!(!dir_of(&wd, "one").exists());
}

#[test]
fn only_the_selected_skill_installs() {
    let f = Fixture::new();
    let r = repo(&f, "r", &[("keep", "wanted"), ("skip", "not wanted")]);
    let wd = f.project("ws");
    let res = add(&f, r.to_str().unwrap(), &wd, &["keep"], None);
    assert_eq!(names(&res["installed"]), ["keep"]);
    assert!(dir_of(&wd, "keep").exists() && !dir_of(&wd, "skip").exists());
}

#[test]
fn a_skill_that_is_there_already_is_never_replaced() {
    let (f, r, wd) = with(&[("one", "new"), ("two", "new")], &["one"]);
    let mine = dir_of(&wd, "one").join("SKILL.md");
    write(&mine, "---\nname: one\ndescription: d\n---\n\nmine\n");
    let before = hash(&dir_of(&wd, "one"));
    let answer = add(&f, r.to_str().unwrap(), &wd, &["one", "two"], None);
    assert_eq!(answer["ok"], false, "{answer}");
    assert_eq!(answer["code"], "exists");
    let said = answer["error"].as_str().unwrap();
    assert!(said.contains("“one” is already there"), "{said}");
    assert!(!said.contains("“two”"), "{said}");
    assert!(
        said.contains(dir_of(&wd, "one").to_str().unwrap()),
        "{said}"
    );
    assert_eq!(hash(&dir_of(&wd, "one")), before);
    assert!(text(&wd, "one").contains("mine"));
    assert!(!dir_of(&wd, "two").exists(), "all or none");
    // The one that is not there installs.
    let answer = add(&f, r.to_str().unwrap(), &wd, &["two"], None);
    assert_eq!(answer["ok"], true, "{answer}");
}

#[test]
fn a_link_or_a_folder_without_a_skill_is_there_too() {
    let f = Fixture::new();
    let r = repo(&f, "r", &[("linked", "x"), ("notes", "x")]);
    let wd = f.project("ws");
    let elsewhere = f.base().join("elsewhere");
    write(&elsewhere.join("SKILL.md"), "mine");
    fs::create_dir_all(wd.join(".marvin/skills")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir_of(&wd, "linked")).unwrap();
    write(&dir_of(&wd, "notes").join("notes.txt"), "mine");
    let answer = add(&f, r.to_str().unwrap(), &wd, &["linked", "notes"], None);
    assert_eq!(answer["code"], "exists", "{answer}");
    let said = answer["error"].as_str().unwrap();
    assert!(said.contains("“linked”, “notes” are already there"));
    assert!(safety::is_link(&dir_of(&wd, "linked")));
    assert_eq!(common::read(&elsewhere.join("SKILL.md")), "mine");
}

#[test]
fn of_two_skills_with_one_name_one_is_installed() {
    let f = Fixture::new();
    let one = "---\nname: same\ndescription: d\n---\n";
    let r = f.repo("r", &[("a/SKILL.md", one), ("b/SKILL.md", one)]);
    let wd = f.project("ws");
    let answer = add(&f, r.to_str().unwrap(), &wd, &["same"], None);
    assert_eq!(names(&answer["installed"]), ["same"], "{answer}");
}

#[test]
fn the_route_says_that_a_skill_is_there_with_a_code() {
    let (f, r, wd) = with(&[("solo", "v1")], &[]);
    let body = json!({ "url": r, "scope": "project-local", "workDir": wd });
    let Reply::Json(status, said) = routes::add_skill(&f.ctx(), &body) else {
        panic!("no answer");
    };
    assert_eq!((status, &said["code"]), (409, &json!("exists")), "{said}");
    assert!(said["error"].as_str().unwrap().contains("“solo”"));
}

fn market_repo(f: &Fixture, body: &str) -> PathBuf {
    let market = json!({
        "name": "demo-market",
        "owner": { "name": "t" },
        "plugins": [{ "name": "infra-pack", "description": "infra skills", "source": "./plugins/infra" }],
    });
    let skill = |n: &str| format!("---\nname: {n}\ndescription: {n}\n---\n\n{body}\n");
    f.repo(
        "market",
        &[
            (".claude-plugin/marketplace.json", &market.to_string()),
            (
                "plugins/infra/skills/ansible-helper/SKILL.md",
                &skill("ansible-helper"),
            ),
            (
                "plugins/infra/skills/azure-pipeline/SKILL.md",
                &skill("azure-pipeline"),
            ),
        ],
    )
}

#[test]
fn a_marketplace_lists_its_plugins_and_installs_their_skills() {
    let f = Fixture::new();
    let r = market_repo(&f, "v1");
    let wd = f.project("ws");
    let url = r.to_str().unwrap();
    let listed = add(&f, url, &wd, &[], None);
    assert_eq!(listed["marketplace"]["name"], "demo-market");
    assert_eq!(names(&listed["marketplace"]["plugins"]), ["infra-pack"]);
    assert!(listed.get("installed").is_none());
    let installed = add(&f, url, &wd, &[], Some("infra-pack"));
    assert_eq!(
        names(&installed["installed"]),
        ["ansible-helper", "azure-pipeline"]
    );
    for name in ["ansible-helper", "azure-pipeline"] {
        assert!(dir_of(&wd, name).join("SKILL.md").exists());
    }
}

#[test]
fn a_repository_without_skills_is_rejected() {
    let f = Fixture::new();
    let r = f.repo("empty", &[("README.md", "no skills here")]);
    let wd = f.project("ws");
    let res = add(&f, r.to_str().unwrap(), &wd, &[], None);
    assert_eq!(res["ok"], false);
    assert!(res["error"].as_str().unwrap().contains("No SKILL.md"));
}

// install-at-ref.test.ts
#[test]
fn a_tree_url_without_a_path_clones_at_the_ref() {
    for url in [
        "https://github.com/acme/tool/tree/v2.15.0",
        "https://github.com/acme/tool/tree/v2.15.0/",
        "https://github.com/acme/tool.git/tree/v2.15.0",
    ] {
        assert_eq!(
            si::parse_git_url(url),
            Some(git_url(
                "https://github.com/acme/tool.git",
                Some("v2.15.0"),
                None
            )),
            "{url}"
        );
    }
}

#[test]
fn a_ref_git_could_read_as_an_option_is_refused() {
    for r in [
        "-x",
        "--upload-pack=touch",
        "a=b",
        "a%20b",
        "a b",
        "a;b",
        "a..b",
    ] {
        let url = format!("https://github.com/acme/tool/tree/{r}");
        assert_eq!(si::parse_git_url(&url), None, "{r}");
        assert_eq!(si::parse_git_url(&format!("{url}/skills/x")), None, "{r}");
    }
}

/// `https://github.com/acme/<name>` answered by a local repository with the
/// tag `v1.0.0` one commit behind `main`.
fn tagged(f: &mut Fixture, name: &str, file: &str, text: impl Fn(&str) -> String) {
    let r = f.repo(&format!("{name}.git"), &[(file, &text("one"))]);
    f.git(&r, &["tag", "v1.0.0"]);
    write(&r.join(file), &text("two"));
    f.commit(&r);
    let config = f.base().join("gitconfig");
    let repos = f.base().join("repos");
    write(
        &config,
        &format!(
            "[url \"file://{}/\"]\n\tinsteadOf = https://github.com/acme/\n",
            repos.display()
        ),
    );
    f.set("GIT_CONFIG_GLOBAL", config.to_str().unwrap());
}

#[test]
fn a_plugin_installed_from_a_tag_stays_on_it() {
    let mut f = Fixture::new();
    tagged(&mut f, "plug", ".claude-plugin/plugin.json", |body| {
        json!({ "name": "plug", "version": body }).to_string()
    });
    let url = "https://github.com/acme/plug/tree/v1.0.0";
    let res = pi::install_from_git(&f.ctx(), url, None).unwrap();
    assert!(res.get("error").is_none(), "{res}");
    assert_eq!(res["installed"]["version"], "one");
    let key = res["installed"]["key"].as_str().unwrap();
    let record = provenance::read_plugin(&f.ctx(), key).unwrap();
    assert_eq!(record.source["url"], url);
    library::check(&f.ctx(), None, None).unwrap();
    let row = library::status(&f.ctx(), None)["items"][0].clone();
    assert_eq!(
        (row["state"].as_str(), row["from"]["version"].as_str()),
        (Some("current"), Some("one")),
        "{row}"
    );
}

/// A check, and unless `check_only` the update after it.
fn update(f: &Fixture, name: &str, wd: &Path, url: Option<&str>, check_only: bool) -> Value {
    let (ctx, id) = (f.ctx(), format!("project:{name}"));
    let answer = || -> Result<&str, library::No> {
        if let Some(url) = url {
            library::set_source(&ctx, Some(wd), &id, url)?;
        }
        library::check(&ctx, Some(wd), Some(&[&id]))?;
        let row = row_of(f, wd, &id);
        match row["state"].as_str().unwrap() {
            "current" => return Ok("up-to-date"),
            "update" if check_only => return Ok("update-available"),
            _ => {}
        }
        let seen = library::preview(&ctx, Some(wd), &id)?;
        let yes = library::Yes {
            id: &id,
            tree: seen["tree"].as_str().unwrap(),
            base: seen["base"].as_str().unwrap(),
            replace: url.is_some(),
        };
        library::apply(&ctx, Some(wd), &yes)?;
        Ok("updated")
    };
    let out = match answer() {
        Ok(status) => json!({ "status": status }),
        Err(no) => json!({ "status": "error", "error": no.message }),
    };
    assert_eq!(f.tmp_entries(), 0, "clones are removed");
    out
}

fn row_of(f: &Fixture, wd: &Path, id: &str) -> Value {
    let all = library::status(&f.ctx(), Some(wd));
    let mut rows = all["items"].as_array().unwrap().iter();
    rows.find(|r| r["id"] == *id).unwrap().clone()
}

#[test]
fn a_skill_installed_from_a_tag_stays_on_it() {
    let mut f = Fixture::new();
    tagged(&mut f, "skills", "s/SKILL.md", |body| {
        format!("---\nname: s\ndescription: d\n---\n\n{body}\n")
    });
    let url = "https://github.com/acme/skills/tree/v1.0.0";
    let wd = f.project("ws");
    let res = add(&f, url, &wd, &[], None);
    assert!(res.get("error").is_none(), "{res}");
    let dir = dir_of(&wd, "s");
    assert!(common::read(&dir.join("SKILL.md")).contains("one"));
    assert_eq!(provenance::read_skill(&dir).unwrap().source["url"], url);
    assert_eq!(update(&f, "s", &wd, None, false)["status"], "up-to-date");
}

// clone-args.test.ts: a `git` that records its arguments and fails.
fn recording_git(f: &mut Fixture) -> PathBuf {
    let bin = f.base().join("bin");
    let log = bin.join("argv");
    write(
        &bin.join("git"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"{}\"\nexit 1\n",
            log.display()
        ),
    );
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    f.set("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
    write(&log, "");
    log
}

fn before(log: &Path, url: &str) -> String {
    let argv = common::read(log);
    let argv: Vec<&str> = argv.split('\n').collect();
    let at = argv.iter().position(|a| *a == url).unwrap();
    argv[at - 1].to_string()
}

#[test]
fn a_manifest_value_starting_with_a_dash_is_refused_before_git_runs() {
    let hostile = "--upload-pack=touch /tmp/marvin-should-not-exist";
    for source in [
        json!({ "source": "url", "url": hostile }),
        json!({ "source": "git-subdir", "url": hostile, "path": "sub" }),
    ] {
        let mut f = Fixture::new();
        let log = recording_git(&mut f);
        let entry = json!({ "name": "p", "source": source });
        let mut tmps = Vec::new();
        let answer = si::resolve_plugin_dir(&f.ctx(), &f.base(), &entry, &mut tmps, true).unwrap();
        assert!(answer.unwrap_err().contains("not allowed"));
        assert_eq!(common::read(&log), "");
    }
}

#[test]
fn even_a_url_starting_with_a_dash_goes_after_the_options() {
    let hostile = "--upload-pack=touch /tmp/marvin-should-not-exist";
    let mut f = Fixture::new();
    let log = recording_git(&mut f);
    let mut tmps = Vec::new();
    let any = git::Want::default();
    assert_eq!(si::clone_into(&f.ctx(), hostile, any, &mut tmps), Ok(None));
    assert_eq!(before(&log, hostile), "--");
}

#[test]
fn both_installs_separate_the_url_from_the_options() {
    let url = "https://example.invalid/r.git";
    let mut f = Fixture::new();
    let log = recording_git(&mut f);
    assert_eq!(
        pi::install_from_git(&f.ctx(), url, None).unwrap()["ok"],
        false
    );
    assert_eq!(before(&log, url), "--");
    write(&log, "");
    let input = Add {
        url,
        project: false,
        work_dir: None,
        only: None,
        plugin: None,
    };
    assert_eq!(si::add(&f.ctx(), &input).unwrap()["ok"], false);
    assert_eq!(before(&log, url), "--");
    assert_eq!(f.tmp_entries(), 0);
}

// install-update.test.ts
fn hash(dir: &Path) -> String {
    provenance::hash_tree(dir).unwrap()
}

#[test]
fn the_hash_does_not_depend_on_the_place() {
    let f = Fixture::new();
    let (a, b) = (f.base().join("a"), f.base().join("b"));
    for root in [&a, &b] {
        skill_in(root, "x", "same body");
        write(&root.join("sub/extra.txt"), "hello");
    }
    assert_eq!(hash(&a), hash(&b));
}

#[test]
fn the_hash_follows_the_content() {
    let f = Fixture::new();
    let root = f.base().join("h");
    skill_in(&root, "x", "before");
    let before = hash(&root);
    skill_in(&root, "x", "after");
    assert_ne!(hash(&root), before);
}

#[test]
fn the_hash_ignores_git_and_the_provenance_file() {
    let f = Fixture::new();
    let root = f.base().join("h");
    skill_in(&root, "x", "body");
    let base = hash(&root);
    write(
        &root.join(provenance::SKILL_SOURCE_FILE),
        r#"{"version":1}"#,
    );
    write(&root.join(".git/HEAD"), "ref: refs/heads/main");
    assert_eq!(hash(&root), base);
    write(&root.join("NEW.md"), "new");
    assert_ne!(hash(&root), base);
}

fn source(pairs: &[(&str, &str)]) -> Source {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Value::from(*v)))
        .collect()
}

#[test]
fn an_actionable_source_has_a_url_or_marketplace_and_plugin() {
    assert!(!provenance::is_actionable(None));
    assert!(!provenance::is_actionable(Some(&source(&[]))));
    assert!(provenance::is_actionable(Some(&source(&[(
        "url",
        "https://example.test/r.git"
    )]))));
    assert!(!provenance::is_actionable(Some(&source(&[(
        "marketplace",
        "m"
    )]))));
    assert!(provenance::is_actionable(Some(&source(&[
        ("marketplace", "m"),
        ("plugin", "p")
    ]))));
}

#[test]
fn a_record_keeps_installed_at() {
    let first = provenance::build_record(
        source(&[("url", "u")]),
        "sha256:a".into(),
        "2026-01-01T00:00:00.000Z",
        None,
    );
    let second = provenance::build_record(
        source(&[("url", "u")]),
        "sha256:b".into(),
        "2026-02-02T00:00:00.000Z",
        Some(&first),
    );
    assert_eq!(second.installed_at, first.installed_at);
    assert_eq!(second.last_updated, "2026-02-02T00:00:00.000Z");
    assert_eq!(second.content_hash, "sha256:b");
}

#[test]
fn a_record_without_a_reachable_source_is_not_updatable() {
    let record =
        provenance::build_record(source(&[("skillName", "x")]), "sha256:a".into(), "t", None);
    assert_eq!(
        provenance::source_info(Some(&record)).unwrap()["updatable"],
        false
    );
    assert!(provenance::source_info(None).is_none());
}

#[test]
fn upsert_leaves_other_keys() {
    let rec = provenance::build_record(
        source(&[("url", "u"), ("plugin", "hc")]),
        "sha256:a".into(),
        "t",
        None,
    );
    let other = provenance::build_record(
        source(&[("url", "o"), ("plugin", "ot")]),
        "sha256:b".into(),
        "t",
        None,
    );
    let file = json!({ "version": 1, "plugins": { "ot@m": other.to_json() } });
    let out = provenance::upsert(&file, "hc@m", rec.to_json());
    assert_eq!(out["plugins"]["hc@m"], rec.to_json());
    assert_eq!(out["plugins"]["ot@m"], other.to_json());
}

const CACHE: &str = "/home/u/.claude/plugins/cache";

fn prunable(path: &str) -> bool {
    pi::is_prunable_cache_path(Path::new(CACHE), Path::new(path))
}

#[test]
fn accepts_exactly_three_levels() {
    assert!(prunable(&format!("{CACHE}/market/hc/1.0.0")));
}

#[test]
fn refuses_other_depths() {
    for tail in ["", "/market", "/market/hc", "/market/hc/1.0.0/skills"] {
        assert!(!prunable(&format!("{CACHE}{tail}")), "{tail}");
    }
}

#[test]
fn refuses_outside_the_cache() {
    assert!(!prunable("/home/u/.claude/plugins"));
    assert!(!prunable("/etc"));
    assert!(!prunable(&format!("{CACHE}/../../../etc")));
}

fn record(wd: &Path, name: &str) -> Option<provenance::Record> {
    provenance::read_skill(&dir_of(wd, name))
}

/// A fixture with one repository installed into one project.
fn with(skills: &[(&str, &str)], only: &[&str]) -> (Fixture, PathBuf, PathBuf) {
    let f = Fixture::new();
    let r = repo(&f, "r", skills);
    let wd = f.project("ws");
    add(&f, r.to_str().unwrap(), &wd, only, None);
    (f, r, wd)
}

#[test]
fn an_install_records_url_skill_and_hash() {
    let (_f, r, wd) = with(&[("solo", "v1")], &[]);
    let rec = record(&wd, "solo").unwrap();
    assert_eq!(rec.source["url"], r.to_str().unwrap());
    assert_eq!(rec.source["skillName"], "solo");
    let hex = rec.content_hash.strip_prefix("sha256:").unwrap();
    assert!(hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(rec.installed_at, rec.last_updated);
}

#[test]
fn several_skills_each_get_a_record() {
    let (_f, _r, wd) = with(&[("one", "a"), ("two", "b")], &["one", "two"]);
    for name in ["one", "two"] {
        assert_eq!(record(&wd, name).unwrap().source["skillName"], name);
    }
}

#[test]
fn an_unchanged_upstream_is_up_to_date() {
    let (f, _r, wd) = with(&[("solo", "v1")], &[]);
    assert_eq!(update(&f, "solo", &wd, None, false)["status"], "up-to-date");
}

fn bump(f: &Fixture, r: &Path, folder: &str, name: &str, body: &str) {
    write(
        &r.join(folder).join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: {name} skill\n---\n\n{body}\n"),
    );
    f.commit(r);
}

fn text(wd: &Path, name: &str) -> String {
    common::read(&dir_of(wd, name).join("SKILL.md"))
}

#[test]
fn check_only_reports_without_touching() {
    let (f, r, wd) = with(&[("solo", "v1")], &[]);
    bump(&f, &r, "solo", "solo", "v2");
    assert_eq!(
        update(&f, "solo", &wd, None, true)["status"],
        "update-available"
    );
    assert!(text(&wd, "solo").contains("v1"));
}

#[test]
fn an_update_pulls_and_keeps_installed_at() {
    let (f, r, wd) = with(&[("solo", "v1")], &[]);
    let before = record(&wd, "solo").unwrap();
    write(&r.join("solo/EXTRA.md"), "added upstream");
    bump(&f, &r, "solo", "solo", "v2");
    assert_eq!(update(&f, "solo", &wd, None, false)["status"], "updated");
    assert!(text(&wd, "solo").contains("v2"));
    assert!(dir_of(&wd, "solo").join("EXTRA.md").exists());
    let after = record(&wd, "solo").unwrap();
    assert_eq!(after.installed_at, before.installed_at);
    assert_ne!(after.content_hash, before.content_hash);
    assert_eq!(update(&f, "solo", &wd, None, false)["status"], "up-to-date");
}

#[test]
fn an_upstream_rename_is_followed_in_the_same_folder() {
    let (f, r, wd) = with(&[("oldname", "v1")], &[]);
    bump(&f, &r, "oldname", "newname", "v2");
    let out = update(&f, "oldname", &wd, None, false);
    assert_eq!(out["status"], "updated", "{out}");
    assert!(text(&wd, "oldname").contains("name: newname"));
    assert!(!dir_of(&wd, "newname").exists());
    let source = record(&wd, "oldname").unwrap().source;
    assert_eq!(source["skillName"], "newname");
}

fn error(out: &Value) -> &str {
    assert_eq!(out["status"], "error", "{out}");
    out["error"].as_str().unwrap()
}

#[test]
fn no_recorded_source_is_an_error() {
    let f = Fixture::new();
    let wd = f.project("ws");
    skill_in(&dir_of(&wd, "handmade"), "handmade", "authored in place");
    let out = update(&f, "handmade", &wd, None, false);
    assert!(error(&out).contains("no recorded source"));
}

#[test]
fn a_given_url_backfills_the_record() {
    let (f, r, wd) = with(&[("legacy", "v1")], &[]);
    fs::remove_file(dir_of(&wd, "legacy").join(provenance::SKILL_SOURCE_FILE)).unwrap();
    assert!(record(&wd, "legacy").is_none());
    bump(&f, &r, "legacy", "legacy", "v2");
    let url = r.to_str().unwrap();
    assert_eq!(
        update(&f, "legacy", &wd, Some(url), false)["status"],
        "updated"
    );
    assert!(text(&wd, "legacy").contains("v2"));
    assert_eq!(record(&wd, "legacy").unwrap().source["url"], url);
    assert_eq!(
        update(&f, "legacy", &wd, None, false)["status"],
        "up-to-date"
    );
}

#[test]
fn a_skill_gone_upstream_is_an_error() {
    let (f, r, wd) = with(&[("kept", "a"), ("doomed", "b")], &["kept", "doomed"]);
    fs::remove_dir_all(r.join("doomed")).unwrap();
    f.commit(&r);
    let out = update(&f, "doomed", &wd, None, false);
    assert!(error(&out).contains("not in that repository any more"));
}

#[test]
fn lists_installed_skills_with_their_records() {
    let (f, r, wd) = with(&[("fetched", "v1")], &[]);
    skill_in(&dir_of(&wd, "handmade"), "handmade", "authored");
    let refs = si::list_refs(&f.ctx(), true, Some(&wd));
    assert_eq!(
        refs.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["fetched", "handmade"]
    );
    assert_eq!(
        refs[0].provenance.as_ref().unwrap().source["url"],
        r.to_str().unwrap()
    );
    assert!(refs[1].provenance.is_none());
}

#[test]
fn a_skill_without_a_source_is_left_in_peace() {
    let (f, r, wd) = with(&[("fetched", "v1")], &[]);
    skill_in(&dir_of(&wd, "handmade"), "handmade", "authored");
    bump(&f, &r, "fetched", "fetched", "v2");
    library::check(&f.ctx(), Some(&wd), None).unwrap();
    assert_eq!(row_of(&f, &wd, "project:handmade")["state"], "yours");
    assert_eq!(row_of(&f, &wd, "project:fetched")["state"], "update");
}

#[test]
fn a_marketplace_update_looks_only_at_its_plugin() {
    let f = Fixture::new();
    let r = market_repo(&f, "v1");
    let wd = f.project("ws");
    let installed = add(&f, r.to_str().unwrap(), &wd, &[], Some("infra-pack"));
    assert_eq!(
        names(&installed["installed"]),
        ["ansible-helper", "azure-pipeline"]
    );
    let rec = record(&wd, "ansible-helper").unwrap();
    assert_eq!(rec.source["plugin"], "infra-pack");
    assert_eq!(rec.source["sourcePath"], "skills/ansible-helper");
    assert_eq!(
        update(&f, "ansible-helper", &wd, None, false)["status"],
        "up-to-date"
    );
    bump(
        &f,
        &r,
        "plugins/infra/skills/ansible-helper",
        "ansible-helper",
        "v2",
    );
    assert_eq!(
        update(&f, "ansible-helper", &wd, None, false)["status"],
        "updated"
    );
    assert!(text(&wd, "ansible-helper").contains("v2"));
}

#[test]
fn a_moved_skill_is_found_by_name() {
    let (f, r, wd) = with(&[("mover", "v1")], &[]);
    fs::remove_dir_all(r.join("mover")).unwrap();
    bump(&f, &r, "skills/mover", "mover", "v2");
    assert_eq!(update(&f, "mover", &wd, None, false)["status"], "updated");
    assert!(text(&wd, "mover").contains("v2"));
    assert_eq!(
        record(&wd, "mover").unwrap().source["sourcePath"],
        "skills/mover"
    );
}

// What the port adds.
#[test]
fn a_dot_name_never_replaces_the_skills_folder() {
    for bad in [".", ".."] {
        let f = Fixture::new();
        let text = format!("---\nname: {bad}\ndescription: d\n---\n");
        let r = f.repo("r", &[("x/SKILL.md", &text)]);
        skill_in(&f.home.join(".claude/skills/mine"), "mine", "d");
        write(&f.home.join(".claude/keep"), "k");
        let input = Add {
            url: r.to_str().unwrap(),
            project: false,
            work_dir: None,
            only: None,
            plugin: None,
        };
        assert_eq!(si::add(&f.ctx(), &input).unwrap()["ok"], false);
        assert!(f.home.join(".claude/keep").exists());
        assert!(
            skills::user_global_dir(&f.ctx())
                .join("mine/SKILL.md")
                .exists()
        );
    }
}

#[test]
fn dot_segments_never_leave_the_plugin_cache() {
    let f = Fixture::new();
    let market = json!({ "name": "..", "plugins": [{ "name": "..", "source": "./p" }] });
    let r = f.repo(
        "r",
        &[
            (".claude-plugin/marketplace.json", &market.to_string()),
            (
                "p/.claude-plugin/plugin.json",
                r#"{"name":"p","version":".."}"#,
            ),
        ],
    );
    write(&f.home.join("keep"), "k");
    let res = pi::install_from_git(&f.ctx(), r.to_str().unwrap(), Some("..")).unwrap();
    assert_eq!(res["ok"], false, "{res}");
    assert!(f.home.join("keep").exists());
}

#[test]
fn a_link_that_points_to_itself_is_refused() {
    let f = Fixture::new();
    let r = f.repo(
        "r",
        &[("s/SKILL.md", "---\nname: s\ndescription: d\n---\n")],
    );
    std::os::unix::fs::symlink("loop", r.join("s/loop")).unwrap();
    f.commit(&r);
    let wd = f.project("ws");
    let input = Add {
        url: r.to_str().unwrap(),
        project: true,
        work_dir: Some(&wd),
        only: None,
        plugin: None,
    };
    let answer = si::add(&f.ctx(), &input).unwrap();
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("points to itself"),
        "{answer}"
    );
    assert_eq!(f.tmp_entries(), 0);
}
