//! install-safety.test.ts, project-write.test.ts and
//! honeycomb-repo-file.test.ts
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use common::{Fixture, read, url, write};
use marvin_settings::safety::{self, check_package, remove_installed};
use marvin_settings::{
    honeycomb, library, plugin_installer as pi, plugin_loader, registry, skills,
};
use marvin_settings::{skill_installer as si, slash};
use serde_json::{Value, json};

/// A home with things of the user's that no install may touch.
fn fixture() -> Fixture {
    let f = Fixture::new();
    write(&f.home.join("Documents/thesis.txt"), "precious");
    write(&f.home.join(".claude/settings.json"), "{}");
    write(&f.home.join(".claude/skills/mine/SKILL.md"), "mine");
    assert!(f.home.starts_with(fs::canonicalize(f.root.path()).unwrap()));
    f
}

fn untouched(f: &Fixture) {
    assert_eq!(read(&f.home.join("Documents/thesis.txt")), "precious");
    assert_eq!(read(&f.home.join(".claude/settings.json")), "{}");
    assert_eq!(read(&f.home.join(".claude/skills/mine/SKILL.md")), "mine");
}

fn skill(name: &str) -> String {
    format!("---\nname: {name}\ndescription: d\n---\n\nbody\n")
}

fn repo(f: &Fixture, name: &str, files: &[(&str, &str)], links: &[(&str, &str)]) -> PathBuf {
    let dir = f.repo(name, files);
    for (at, target) in links {
        fs::create_dir_all(dir.join(at).parent().unwrap()).unwrap();
        symlink(target, dir.join(at)).unwrap();
    }
    f.commit(&dir);
    dir
}

fn add(f: &Fixture, repo: &Path, only: &[&str]) -> Value {
    let url = url(repo);
    let input = si::Add {
        url: &url,
        project: false,
        work_dir: None,
        only: (!only.is_empty()).then(|| only.to_vec()),
        plugin: None,
    };
    si::add(&f.ctx(), &input).unwrap()
}

/// The row of a skill after a check.
fn checked(f: &Fixture, name: &str) -> Value {
    library::check(&f.ctx(), None, None).unwrap();
    let all = library::status(&f.ctx(), None);
    let mut rows = all["items"].as_array().unwrap().iter();
    let id = format!("skill:{name}");
    rows.find(|r| r["id"] == *id).unwrap().clone()
}

fn install(f: &Fixture, repo: &Path, plugin: Option<&str>) -> Value {
    pi::install_from_git(&f.ctx(), &url(repo), plugin).unwrap()
}

fn names(dir: &Path) -> Vec<String> {
    marvin_base::fsx::read_dir_names(dir).unwrap()
}

fn manifest(name: &str, version: &str) -> String {
    json!({ "name": name, "version": version }).to_string()
}

fn market(f: &Fixture, name: &str, market: &str, entry: Value) -> PathBuf {
    let catalog = json!({ "name": market, "plugins": [entry] }).to_string();
    f.repo(
        name,
        &[
            (".claude-plugin/marketplace.json", &catalog),
            ("p/.claude-plugin/plugin.json", &manifest("p", "1")),
        ],
    )
}

fn error_of(answer: &Value) -> &str {
    assert_eq!(answer["ok"], false, "{answer}");
    answer["error"].as_str().unwrap()
}

#[test]
fn a_skill_named_like_a_dot_segment_is_refused() {
    for name in ["..", ".", ".hidden"] {
        let f = fixture();
        let r = f.repo("s", &[("SKILL.md", &skill(&format!("\"{name}\"")))]);
        assert!(error_of(&add(&f, &r, &[])).contains("folder name"));
        untouched(&f);
    }
}

#[test]
fn one_bad_name_installs_none_of_the_skills() {
    let f = fixture();
    let r = f.repo(
        "s",
        &[("a/SKILL.md", &skill("good")), ("b/SKILL.md", &skill(".."))],
    );
    assert!(error_of(&add(&f, &r, &["good", ".."])).contains(".."));
    assert_eq!(names(&f.home.join(".claude/skills")), ["mine"]);
    untouched(&f);
}

#[test]
fn plugin_names_that_leave_the_cache_are_refused() {
    for (m, p, v) in [
        ("..", "p", "1"),
        ("m", "..", "1"),
        ("m", "p", ".."),
        ("m", "p", "."),
        (".m", "p", "1"),
        ("..", "..", ".."),
    ] {
        let f = fixture();
        let catalog = json!({ "name": m, "plugins": [{ "name": p, "source": "./p" }] }).to_string();
        let r = f.repo(
            "m",
            &[
                (".claude-plugin/marketplace.json", &catalog),
                ("p/.claude-plugin/plugin.json", &manifest("x", v)),
            ],
        );
        assert!(error_of(&install(&f, &r, Some(p))).contains("folder name"));
        untouched(&f);
    }
}

#[test]
fn an_update_renamed_to_dot_dot_stays_in_its_folder() {
    let f = fixture();
    let r = f.repo("s", &[("SKILL.md", &skill("one"))]);
    assert_eq!(add(&f, &r, &[])["ok"], true);
    write(&r.join("SKILL.md"), &skill(".."));
    f.commit(&r);
    assert_eq!(checked(&f, "one")["state"], "update");
    let ctx = f.ctx();
    let seen = library::preview(&ctx, None, "skill:one").unwrap();
    let yes = library::Yes {
        id: "skill:one",
        tree: seen["tree"].as_str().unwrap(),
        base: seen["base"].as_str().unwrap(),
        replace: false,
    };
    library::apply(&ctx, None, &yes).unwrap();
    assert_eq!(names(&f.home.join(".claude/skills")), ["mine", "one"]);
    untouched(&f);
}

#[test]
fn folders_that_are_links_elsewhere_are_not_written_through() {
    let f = fixture();
    let cache = f.home.join(".claude/plugins/cache");
    fs::create_dir_all(&cache).unwrap();
    symlink(f.home.join("Documents"), cache.join("mk")).unwrap();
    let r = market(&f, "m", "mk", json!({ "name": "p", "source": "./p" }));
    assert!(error_of(&install(&f, &r, Some("p"))).contains("link"));
    assert_eq!(names(&f.home.join("Documents")), ["thesis.txt"]);

    let work = f.project("ws");
    fs::create_dir_all(work.join(".marvin")).unwrap();
    symlink(f.home.join(".claude/skills"), work.join(".marvin/skills")).unwrap();
    let r = f.repo("s", &[("SKILL.md", &skill("mine"))]);
    let link = url(&r);
    let input = si::Add {
        url: &link,
        project: true,
        work_dir: Some(&work),
        only: None,
        plugin: None,
    };
    assert!(error_of(&si::add(&f.ctx(), &input).unwrap()).contains("outside"));
    untouched(&f);
}

#[test]
fn the_delete_stays_strictly_below_an_install_folder() {
    let f = fixture();
    let skills = f.home.join(".claude/skills");
    for target in [
        f.home.clone(),
        skills.clone(),
        skills.join(".."),
        f.home.join("Documents"),
    ] {
        assert!(remove_installed(&skills, &target).is_err());
    }
    assert!(remove_installed(&f.home, &f.home.join("Documents")).is_err());
    let cache = f.home.join(".claude/plugins/cache");
    fs::create_dir_all(&cache).unwrap();
    symlink(&f.home, cache.join("out")).unwrap();
    assert!(remove_installed(&cache, &cache.join("out/Documents")).is_err());
    untouched(&f);
}

#[test]
fn a_refused_new_version_keeps_the_installed_one() {
    let f = fixture();
    let r = f.repo("s", &[("SKILL.md", &skill("one")), ("data.txt", "v1")]);
    assert_eq!(add(&f, &r, &[])["ok"], true);
    symlink(f.home.join("Documents"), r.join("out")).unwrap();
    write(&r.join("data.txt"), "v2");
    f.commit(&r);
    assert!(error_of(&add(&f, &r, &[])).contains("link"));
    let skills = f.home.join(".claude/skills");
    assert_eq!(read(&skills.join("one/data.txt")), "v1");
    assert_eq!(names(&skills), ["mine", "one"]);
}

#[test]
fn an_update_refuses_a_link_to_the_root_before_hashing() {
    let f = fixture();
    let r = f.repo("s", &[("SKILL.md", &skill("one"))]);
    assert_eq!(add(&f, &r, &[])["ok"], true);
    symlink("/", r.join("all")).unwrap();
    f.commit(&r);
    let row = checked(&f, "one");
    assert_eq!(row["state"], "refused");
    assert!(
        row["reason"].as_str().unwrap().contains("link all"),
        "{row}"
    );
}

#[test]
fn a_reinstall_that_cannot_be_registered_keeps_the_installed_one() {
    let f = fixture();
    let r = f.repo(
        "pl",
        &[
            (".claude-plugin/plugin.json", &manifest("pl", "1")),
            ("data.txt", "v1"),
        ],
    );
    let first = install(&f, &r, None);
    assert_eq!(first["ok"], true, "{first}");
    write(&r.join("data.txt"), "v2");
    f.commit(&r);
    write(&registry::path(&f.ctx()), "{ half");
    assert!(error_of(&install(&f, &r, None)).contains("installed_plugins.json"));
    let installed = Path::new(first["installed"]["installPath"].as_str().unwrap());
    assert_eq!(read(&installed.join("data.txt")), "v1");
    assert_eq!(read(&registry::path(&f.ctx())), "{ half");
}

#[test]
fn links_that_leave_or_loop_are_refused() {
    for links in [
        vec![("x/link", "../../../..")],
        vec![("x/link", "/etc")],
        vec![("x/link", "link")],
        vec![("x/link", ".")],
        vec![("x/a/l", "../b"), ("x/b/l", "../a")],
    ] {
        let f = fixture();
        let files = [
            ("x/SKILL.md", skill("one")),
            ("x/a/f", "f".into()),
            ("x/b/f", "f".into()),
        ];
        let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (*a, b.as_str())).collect();
        let r = repo(&f, "s", &files, &links);
        assert!(error_of(&add(&f, &r, &[])).contains("link"), "{links:?}");
        assert_eq!(names(&f.home.join(".claude/skills")), ["mine"]);
    }
}

#[test]
fn a_link_that_stays_inside_is_copied_as_written() {
    let f = fixture();
    let r = repo(
        &f,
        "s",
        &[("SKILL.md", &skill("one")), ("a.txt", "a")],
        &[("b.txt", "a.txt")],
    );
    assert_eq!(add(&f, &r, &[])["ok"], true);
    let copied = f.home.join(".claude/skills/one/b.txt");
    assert_eq!(fs::read_link(&copied).unwrap(), Path::new("a.txt"));
}

#[test]
fn a_skill_folder_or_file_that_is_a_link_out_is_refused() {
    let f = fixture();
    let r = repo(
        &f,
        "s",
        &[("real/SKILL.md", &skill("one"))],
        &[("linked", "real")],
    );
    assert!(check_package(&r.join("linked")).is_err());
    assert_eq!(add(&f, &r, &[])["ok"], true);
    let outside = f.home.join("Documents/thesis.txt");
    let sub = repo(
        &f,
        "t",
        &[("README.md", "x")],
        &[("SKILL.md", outside.to_str().unwrap())],
    );
    assert_eq!(add(&f, &sub, &[])["ok"], false);
    untouched(&f);
}

#[test]
fn a_marketplace_entry_path_stays_inside() {
    for source in ["./../..", "./p/../..", "./linked"] {
        let f = fixture();
        let r = market(&f, "m", "mk", json!({ "name": "p", "source": source }));
        symlink(&f.home, r.join("linked")).unwrap();
        f.commit(&r);
        assert_eq!(install(&f, &r, Some("p"))["ok"], false, "{source}");
        untouched(&f);
    }
}

#[test]
fn a_marketplace_source_is_checked_before_git_runs() {
    for source in [
        json!({ "source": "url", "url": "--upload-pack=touch" }),
        json!({ "source": "url", "url": "ext::sh -c true" }),
        json!({ "source": "url", "url": "ssh-ext://x" }),
        json!({ "source": "url", "url": "https://example.invalid/x.git", "ref": "--upload-pack=x" }),
        json!({ "source": "git-subdir", "url": "nonsense", "path": "p" }),
        json!({ "source": "github", "repo": "../../x" }),
    ] {
        let f = fixture();
        let r = market(&f, "m", "mk", json!({ "name": "p", "source": source }));
        assert!(
            error_of(&install(&f, &r, Some("p"))).contains("not allowed"),
            "{source}"
        );
    }
}

#[test]
fn a_local_catalog_may_name_a_local_repository() {
    let f = fixture();
    let other = f.repo(
        "other",
        &[(".claude-plugin/plugin.json", &manifest("p", "1"))],
    );
    let source = json!({ "source": "url", "url": other });
    let r = market(&f, "m", "mk", json!({ "name": "p", "source": source }));
    assert_eq!(install(&f, &r, Some("p"))["ok"], true);
}

#[test]
fn a_package_too_large_is_refused() {
    let f = fixture();
    let dir = f.base().join("pkg");
    for name in ["a", "b", "c", "d", "e", "f"] {
        write(&dir.join(name), "xxxxxxxxxx");
    }
    let message = |r: Result<(), safety::Failure>| r.unwrap_err().message();
    let many = message(safety::check_package_within(&dir, 5, 1000));
    assert!(many.contains("more than 5 files"), "{many}");
    let big = message(safety::check_package_within(&dir, 10, 50));
    assert!(big.contains("larger than"), "{big}");
    assert!(safety::check_package_within(&dir, 6, 60).is_ok());
}

#[test]
fn a_damaged_registry_is_left_as_it_is() {
    for text in [
        "{ half",
        "null",
        "[]",
        "\"x\"",
        "",
        "{\"plugins\":null,\"version\":2}",
        "{\"plugins\":[]}",
    ] {
        let f = fixture();
        write(&registry::path(&f.ctx()), text);
        let r = f.repo(
            "pl",
            &[(".claude-plugin/plugin.json", &manifest("pl", "1"))],
        );
        assert!(error_of(&install(&f, &r, None)).contains("installed_plugins.json"));
        assert_eq!(read(&registry::path(&f.ctx())), text);
        assert!(
            plugin_loader::list_installed(&f.ctx(), &f.base())
                .unwrap()
                .is_empty()
        );
        assert!(registry::read(&f.ctx()).is_err());
    }
}

#[test]
fn entries_that_are_no_objects_break_nothing() {
    let f = fixture();
    let start = json!({ "version": 2, "plugins": { "a@m": [null, 3], "b@m": "x" }, "extra": 1 });
    write(&registry::path(&f.ctx()), &start.to_string());
    assert!(
        plugin_loader::list_installed(&f.ctx(), &f.base())
            .unwrap()
            .is_empty()
    );
    let r = f.repo(
        "pl",
        &[(".claude-plugin/plugin.json", &manifest("pl", "1"))],
    );
    assert_eq!(install(&f, &r, None)["ok"], true);
    let written = common::read_json(&registry::path(&f.ctx()));
    assert_eq!(written["extra"], 1);
    assert_eq!(written["plugins"]["b@m"], "x");
}

#[test]
fn a_manifest_that_is_no_object_does_not_break_the_list() {
    let f = fixture();
    let dir = f.home.join(".claude/plugins/cache/m/p/1");
    write(&dir.join(".claude-plugin/plugin.json"), "\"text\"");
    let file =
        json!({ "version": 2, "plugins": { "p@m": [{ "scope": "user", "installPath": dir }] } });
    write(&registry::path(&f.ctx()), &file.to_string());
    let rows = plugin_loader::list_installed(&f.ctx(), &f.base()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["name"], "p");
}

// ── writes into a project's .marvin ──

fn save(work: &Path) -> Result<PathBuf, honeycomb::WriteRefusal> {
    honeycomb::write_config(&honeycomb::WriteInput {
        work_dir: work,
        api_key: "test-key-000000",
        environment: "dev",
        dataset: None,
        api_url: None,
    })
}

const THEIRS: &str = r#"{"apiKey":"their-key-000000","environment":"theirs"}"#;

fn source(f: &Fixture, work: &Path) -> Option<&'static str> {
    honeycomb::read_config(&f.ctx(), Some(work)).map(|r| r.source)
}

#[test]
fn a_linked_project_file_is_refused() {
    for name in ["skills.json", "plugins.json", "honeycomb.json"] {
        let f = fixture();
        let work = f.project("ws");
        let target = f.base().join(name);
        write(&target, THEIRS);
        fs::create_dir_all(work.join(".marvin")).unwrap();
        symlink(&target, work.join(".marvin").join(name)).unwrap();
        match name {
            "skills.json" => {
                assert!(skills::set_enabled(&work, &["a".into()], "t").is_err());
            }
            "plugins.json" => {
                assert!(plugin_loader::set_enabled(&work, &["a".into()]).is_err());
            }
            _ => {
                assert_eq!(save(&work).unwrap_err().error, "io-error");
                assert!(!honeycomb::delete_config(&work));
                assert_eq!(source(&f, &work), None);
            }
        }
        assert_eq!(read(&target), THEIRS);
    }
}

#[test]
fn a_marvin_folder_that_leads_away_is_refused() {
    for away in ["elsewhere", "nowhere"] {
        let f = fixture();
        let work = f.project("ws");
        let outside = f.base().join("outside");
        write(&outside.join("honeycomb.json"), THEIRS);
        let to = if away == "elsewhere" {
            outside.clone()
        } else {
            f.base().join("missing")
        };
        symlink(&to, work.join(".marvin")).unwrap();
        assert!(skills::set_enabled(&work, &["a".into()], "t").is_err());
        assert!(plugin_loader::set_enabled(&work, &["a".into()]).is_err());
        assert!(save(&work).is_err());
        assert!(!honeycomb::delete_config(&work));
        assert_eq!(source(&f, &work), None);
        assert_eq!(read(&outside.join("honeycomb.json")), THEIRS);
        assert!(!f.base().join("missing").exists());
    }
}

#[test]
fn honeycomb_json_is_private_and_a_toggle_keeps_keys() {
    let f = fixture();
    let work = f.project("ws");
    write(&work.join(".marvin/honeycomb.json"), "{}");
    assert!(save(&work).is_ok());
    assert_eq!(common::mode(&work.join(".marvin/honeycomb.json")), 0o600);
    let file = work.join(".marvin/skills.json");
    write(
        &file,
        r#"{"allowlist":["x"],"mine":{"a":1},"strict":true,"enabled":["old"]}"#,
    );
    skills::set_enabled(&work, &["b".into()], "t").unwrap();
    let kept = common::read_json(&file);
    assert_eq!(kept["allowlist"], json!(["x"]));
    assert_eq!(kept["mine"], json!({ "a": 1 }));
    assert_eq!(kept["strict"], true);
    assert_eq!(kept["enabled"], json!(["b"]));
    assert_eq!(kept["source"], "user");
}

// ── a honeycomb.json that came with the repository ──

#[test]
fn a_tracked_honeycomb_json_is_not_used() {
    let f = fixture();
    let work = f.project("ws");
    f.git(&work, &["init", "-q"]);
    write(&work.join(".marvin/honeycomb.json"), THEIRS);
    let notice = || honeycomb::config_status(&f.ctx(), Some(&work))["notice"].clone();
    assert_eq!(source(&f, &work), Some("workdir"));
    f.git(&work, &["add", "-f", ".marvin/honeycomb.json"]);
    assert_eq!(source(&f, &work), None);
    assert_eq!(
        notice(),
        "honeycomb.json is committed in this repository, so it is not used."
    );
    f.git(&work, &["rm", "-q", "--cached", ".marvin/honeycomb.json"]);
    assert_eq!(source(&f, &work), Some("workdir"));
    assert_eq!(notice(), Value::Null);
}

#[test]
fn another_spelling_of_the_name_is_found_too() {
    let f = fixture();
    let work = f.project("ws");
    f.git(&work, &["init", "-q"]);
    write(&work.join(".marvin/Honeycomb.JSON"), THEIRS);
    f.git(&work, &["add", "-f", ".marvin/Honeycomb.JSON"]);
    // Only a file system that folds case opens the other name.
    if work.join(".marvin/honeycomb.json").exists() {
        assert_eq!(source(&f, &work), None);
    }
}

#[test]
fn without_an_answer_from_git_the_file_counts_as_tracked() {
    let f = fixture();
    let work = f.project("ws");
    fs::create_dir_all(work.join(".git")).unwrap();
    write(&work.join(".marvin/honeycomb.json"), THEIRS);
    assert_eq!(source(&f, &work), None);
}

#[test]
fn git_is_asked_once_for_one_state() {
    let mut f = fixture();
    let work = f.project("ws");
    f.git(&work, &["init", "-q"]);
    write(&work.join(".marvin/honeycomb.json"), THEIRS);
    assert_eq!(source(&f, &work), Some("workdir"));
    f.set("PATH", "/nonexistent");
    assert_eq!(source(&f, &work), Some("workdir"));
}

#[test]
fn a_project_id_that_is_no_folder_name_has_no_commands() {
    let f = fixture();
    for id in ["..", "../x", "a/b", "."] {
        slash::save(&f.ctx(), id, &json!([{ "name": "x" }]), "t");
        assert!(slash::read(&f.ctx(), id).is_none(), "{id}");
    }
}
