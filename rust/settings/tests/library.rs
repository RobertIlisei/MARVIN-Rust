//! Updates of installed skills and plugins (ADR-0154), over repositories made
//! here. Nothing reaches a network or the real home folder.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::{Fixture, read, read_json, url, write};
use marvin_settings::library::{self, No, Prefs, Yes, store, tree};
use marvin_settings::{provenance, registry, safety, skill_installer as si};
use serde_json::{Value, json};

fn skill(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: d\n---\n\n{body}\n")
}

fn skills_dir(f: &Fixture) -> PathBuf {
    f.home.join(".claude/skills")
}

fn installed(f: &Fixture, name: &str) -> String {
    read(&skills_dir(f).join(name).join("SKILL.md"))
}

/// A repository with one skill in `s/`, installed for the user.
fn one() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let r = f.repo("r", &[("s/SKILL.md", &skill("s", "first"))]);
    install(&f, &r, "s");
    (f, r)
}

fn install(f: &Fixture, repo: &Path, name: &str) {
    let input = si::Add {
        url: &url(repo),
        project: false,
        work_dir: None,
        only: Some(vec![name]),
        plugin: None,
    };
    let done = si::add(&f.ctx(), &input).unwrap();
    assert_eq!(done["ok"], true, "{done}");
}

fn publish(f: &Fixture, repo: &Path, path: &str, text: &str) {
    write(&repo.join(path), text);
    f.commit(repo);
}

fn check(f: &Fixture) {
    library::check(&f.ctx(), None, None).unwrap();
}

fn row(f: &Fixture, id: &str) -> Value {
    let all = library::status(&f.ctx(), None);
    let rows = all["items"].as_array().unwrap();
    rows.iter()
        .find(|r| r["id"] == *id)
        .unwrap_or_else(|| panic!("{id} in {all}"))
        .clone()
}

fn preview(f: &Fixture, id: &str) -> Value {
    library::preview(&f.ctx(), None, id).unwrap()
}

fn yes<'a>(id: &'a str, seen: &'a Value, replace: bool) -> Yes<'a> {
    Yes {
        id,
        tree: seen["tree"].as_str().unwrap(),
        base: seen["base"].as_str().unwrap(),
        replace,
    }
}

fn apply(f: &Fixture, id: &str, seen: &Value) -> Result<(), No> {
    library::apply(&f.ctx(), None, &yes(id, seen, false))
}

/// A check, a look and a yes.
fn update(f: &Fixture, id: &str) {
    check(f);
    let seen = preview(f, id);
    apply(f, id, &seen).unwrap();
}

fn kinds(seen: &Value) -> Vec<String> {
    let mut out: Vec<String> = seen["attention"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["kind"].as_str().unwrap().to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Nothing half done lies beside the installed versions.
fn tidy(dir: &Path) {
    for name in marvin_base::fsx::read_dir_names(dir).unwrap() {
        assert!(!name.starts_with(".installing-"), "{name}");
        assert!(!name.starts_with(".replaced-"), "{name}");
    }
}

// ── a plugin installed with Claude Code ──

const KEY: &str = "tool@market";
const PLUGIN: &str = "plugin:tool@market";

fn cache(f: &Fixture) -> PathBuf {
    f.home.join(".claude/plugins/cache/market/tool")
}

fn plugin_json(version: &str) -> String {
    json!({ "name": "tool", "version": version }).to_string()
}

/// A marketplace repository, and its plugin as Claude Code leaves it.
fn plugin() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let market = json!({ "name": "market", "plugins": [{ "name": "tool", "source": "./tool" }] });
    let r = f.repo(
        "market",
        &[
            (".claude-plugin/marketplace.json", &market.to_string()),
            ("tool/.claude-plugin/plugin.json", &plugin_json("1.0.0")),
            ("tool/skills/t/SKILL.md", &skill("t", "first")),
        ],
    );
    let plugins = f.home.join(".claude/plugins");
    f.git(
        &f.base(),
        &[
            "clone",
            "-q",
            &url(&r),
            plugins.join("marketplaces/market").to_str().unwrap(),
        ],
    );
    let known = json!({ "market": {
        "source": { "source": "git", "url": url(&r) },
        "installLocation": plugins.join("marketplaces/market"),
    } });
    write(&plugins.join("known_marketplaces.json"), &known.to_string());
    let dest = cache(&f).join("1.0.0");
    marvin_settings::copy::cp_sync(&r.join("tool"), &dest).unwrap_or_else(|_| {
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        marvin_settings::copy::cp_sync(&r.join("tool"), &dest).unwrap();
    });
    let now = marvin_base::js::now_iso();
    let entry = json!({
        "scope": "user", "installPath": dest, "version": "1.0.0",
        "installedAt": now, "lastUpdated": now, "gitCommitSha": "a".repeat(40),
        "entryDeclarations": { "strict": true },
    });
    let other = json!([{ "scope": "user", "installPath": "/elsewhere", "version": "9" }]);
    let file = json!({ "version": 2, "plugins": { "other@m": other, KEY: [entry] } });
    write(&registry::path(&f.ctx()), &file.to_string());
    (f, r)
}

/// The same with its source confirmed.
fn known_plugin() -> (Fixture, PathBuf) {
    let (f, r) = plugin();
    check(&f);
    assert_eq!(library::confirm(&f.ctx(), None, None).unwrap(), 1);
    (f, r)
}

fn entry(f: &Fixture) -> Value {
    read_json(&registry::path(&f.ctx()))["plugins"][KEY][0].clone()
}

fn plugin_text(f: &Fixture) -> String {
    let path = entry(f)["installPath"].as_str().unwrap().to_string();
    read(&Path::new(&path).join("skills/t/SKILL.md"))
}

fn publish_plugin(f: &Fixture, r: &Path, version: &str, body: &str) {
    write(
        &r.join("tool/.claude-plugin/plugin.json"),
        &plugin_json(version),
    );
    publish(f, r, "tool/skills/t/SKILL.md", &skill("t", body));
}

// ── finding a source ──

#[test]
fn a_plugin_of_claude_code_gets_a_proposal_and_no_record_before_the_yes() {
    let (f, _r) = plugin();
    check(&f);
    let seen = row(&f, PLUGIN);
    assert_eq!(seen["state"], "yours");
    assert_eq!(seen["proposal"]["from"], "marketplace");
    assert!(provenance::read_plugin(&f.ctx(), KEY).is_none());
    assert_eq!(library::confirm(&f.ctx(), None, Some(&["skill:no"])), Ok(0));
    assert!(provenance::read_plugin(&f.ctx(), KEY).is_none());
    assert_eq!(library::confirm(&f.ctx(), None, Some(&[PLUGIN])), Ok(1));
    check(&f);
    let seen = row(&f, PLUGIN);
    assert_eq!(
        (&seen["state"], &seen["local"]),
        (&json!("current"), &json!("clean"))
    );
}

#[test]
fn a_lock_file_a_remote_and_a_plugin_copy_prove_an_origin() {
    let (f, _r) = plugin();
    let dir = skills_dir(&f);
    write(&dir.join("locked/SKILL.md"), &skill("locked", "x"));
    write(&dir.join("cloned/SKILL.md"), &skill("cloned", "x"));
    write(
        &dir.join("cloned/.git/config"),
        "[remote \"fork\"]\n\turl = https://example.invalid/no\n[remote \"origin\"]\n\turl = https://example.invalid/acme/cloned\n",
    );
    write(&dir.join("copied/SKILL.md"), &skill("t", "first"));
    write(&dir.join("own/SKILL.md"), &skill("own", "mine"));
    write(&dir.join("sly/SKILL.md"), &skill("sly", "x"));
    let lock = json!({ "version": 3, "skills": {
        "locked": { "sourceUrl": "https://example.invalid/acme/skills.git", "skillPath": "skills/locked/SKILL.md" },
        "sly": { "sourceUrl": "https://example.invalid/acme/skills.git", "skillPath": "../../sly/SKILL.md" },
        "own": { "sourceUrl": "ext::sh -c true", "skillPath": "SKILL.md" },
    } });
    write(&f.home.join(".agents/.skill-lock.json"), &lock.to_string());
    check(&f);
    let from = |id: &str| row(&f, id)["proposal"]["from"].clone();
    assert_eq!(from("skill:locked"), "lock-file");
    assert_eq!(from("skill:cloned"), "git");
    assert_eq!(from("skill:copied"), "plugin");
    assert_eq!(row(&f, "skill:copied")["proposal"]["same"], true);
    for id in ["skill:own", "skill:sly"] {
        assert_eq!(from(id), Value::Null, "{id}");
        assert_eq!(row(&f, id)["state"], "yours");
    }
    assert_eq!(library::confirm(&f.ctx(), None, None), Ok(4));
    let record = provenance::read_skill(&dir.join("locked")).unwrap();
    assert_eq!(record.source["sourcePath"], "skills/locked");
    assert_eq!(record.content_hash, "", "the original is not known");
    let copied = provenance::read_skill(&dir.join("copied")).unwrap();
    assert!(!copied.content_hash.is_empty());
    assert!(!dir.join("own").join(provenance::SKILL_SOURCE_FILE).exists());
}

#[test]
fn a_repository_the_user_names_is_compared() {
    let f = Fixture::new();
    let r = f.repo(
        "r",
        &[
            ("packs/a/skills/same/SKILL.md", &skill("same", "x")),
            ("packs/a/skills/other/SKILL.md", &skill("other", "theirs")),
        ],
    );
    write(&skills_dir(&f).join("same/SKILL.md"), &skill("same", "x"));
    write(&skills_dir(&f).join("other/SKILL.md"), &skill("other", "x"));
    write(&skills_dir(&f).join("mine/SKILL.md"), &skill("mine", "x"));
    assert_eq!(library::compare(&f.ctx(), None, &url(&r)), Ok(2));
    assert_eq!(row(&f, "skill:same")["proposal"]["same"], true);
    assert_eq!(row(&f, "skill:other")["proposal"]["same"], false);
    assert_eq!(row(&f, "skill:mine")["proposal"], Value::Null);
    // A check finds nothing better and leaves the user's own search in place.
    check(&f);
    assert_eq!(library::confirm(&f.ctx(), None, None), Ok(2));
    check(&f);
    assert_eq!(row(&f, "skill:same")["state"], "current");
    let other = row(&f, "skill:other");
    assert_eq!(
        (&other["state"], &other["local"]),
        (&json!("update"), &json!("unknown"))
    );
    let seen = preview(&f, "skill:other");
    assert_eq!(
        apply(&f, "skill:other", &seen).unwrap_err().code,
        "local-unknown"
    );
    assert!(installed(&f, "other").contains('x'));
}

// ── shown, then installed ──

#[test]
fn what_is_shown_is_what_is_installed() {
    let (f, r) = one();
    write(&r.join("s/extra.txt"), "more");
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "update");
    assert_eq!(library::status(&f.ctx(), None)["count"], 1);
    let seen = preview(&f, "skill:s");
    let files: Vec<_> = seen["files"].as_array().unwrap().iter().collect();
    assert_eq!(
        files,
        [
            &json!({ "path": "SKILL.md", "change": "changed" }),
            &json!({ "path": "extra.txt", "change": "added" })
        ]
    );
    let text = seen["texts"][0]["text"].as_str().unwrap();
    assert!(text.contains("-first\n+second"), "{text}");
    assert_eq!(seen["to"]["commit"].as_str().unwrap().len(), 40);
    assert_ne!(seen["from"]["commit"], seen["to"]["commit"]);
    assert!(kinds(&seen).is_empty(), "{seen}");
    apply(&f, "skill:s", &seen).unwrap();
    assert!(installed(&f, "s").contains("second"));
    let after = row(&f, "skill:s");
    assert_eq!(
        (&after["state"], &after["local"]),
        (&json!("current"), &json!("clean"))
    );
    assert_eq!(after["from"]["commit"], seen["to"]["commit"]);
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "current");
    tidy(&skills_dir(&f));
}

#[test]
fn content_that_moved_after_it_was_shown_is_not_installed() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    let seen = preview(&f, "skill:s");
    publish(&f, &r, "s/SKILL.md", &skill("s", "third"));
    // Nobody has noticed yet: the yes was for the second one, and that is it.
    let shown = seen["tree"].clone();
    check(&f);
    assert_ne!(row(&f, "skill:s")["tree"], shown);
    let no = apply(&f, "skill:s", &seen).unwrap_err();
    assert_eq!((no.status, no.code), (409, "moved"));
    assert!(installed(&f, "s").contains("first"));
    let seen = preview(&f, "skill:s");
    apply(&f, "skill:s", &seen).unwrap();
    assert!(installed(&f, "s").contains("third"));
}

#[test]
fn a_yes_installs_the_shown_copy_even_when_the_source_has_moved_on() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    let seen = preview(&f, "skill:s");
    publish(&f, &r, "s/SKILL.md", &skill("s", "third"));
    apply(&f, "skill:s", &seen).unwrap();
    assert!(installed(&f, "s").contains("second"));
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "update");
}

#[test]
fn a_fetched_copy_that_was_touched_is_not_installed() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    let seen = preview(&f, "skill:s");
    let staged = store::stage_dir(&f.ctx(), "skill:s").join("tree/SKILL.md");
    assert!(read(&staged).contains("second"));
    write(&staged, &skill("s", "planted"));
    assert_eq!(apply(&f, "skill:s", &seen).unwrap_err().code, "moved");
    assert!(installed(&f, "s").contains("first"));
    tidy(&skills_dir(&f));
}

#[test]
fn what_deserves_a_look_is_named() {
    let (f, r) = known_plugin();
    let agent = "---\nname: a\ndescription: d\ntools: Read, Bash(git log:*)\n---\n\nx\n";
    write(&r.join("tool/agents/a.md"), agent);
    write(&r.join("tool/commands/c.md"), "go");
    write(&r.join("tool/hooks/hooks.json"), "{}");
    write(&r.join("tool/.mcp.json"), "{}");
    write(&r.join("tool/run"), "#!/bin/sh\ntrue\n");
    fs::write(r.join("tool/blob"), [0u8, 1, 2]).unwrap();
    symlink("run", r.join("tool/again")).unwrap();
    publish_plugin(
        &f,
        &r,
        "1.1.0",
        "see https://example.invalid/x/y?z and\u{200b}more",
    );
    check(&f);
    let seen = preview(&f, PLUGIN);
    assert_eq!(
        kinds(&seen),
        [
            "address", "agent", "command", "hidden", "hook", "link", "mcp", "program", "script",
            "tools"
        ]
    );
    assert_eq!(row(&f, PLUGIN)["attention"].as_array().unwrap().len(), 10);
    let points = seen["attention"].as_array().unwrap();
    let detail = |kind: &str| {
        let point = points.iter().find(|p| p["kind"] == kind).unwrap();
        point["detail"].as_str().unwrap().to_string()
    };
    assert_eq!(detail("address"), "example.invalid/x");
    assert_eq!(detail("tools"), "tools: Bash(git log:*), Read");
}

fn addresses_of(seen: &Value) -> Vec<Value> {
    let points = seen["attention"].as_array().unwrap().iter();
    points.filter(|p| p["kind"] == "address").cloned().collect()
}

#[test]
fn new_addresses_are_named_by_site_with_their_number() {
    let f = Fixture::new();
    let old = "https://code.invalid/first/tool";
    let r = f.repo("r", &[("s/SKILL.md", &skill("s", old))]);
    install(&f, &r, "s");
    let new = "https://code.invalid/first/other https://code.invalid/second/a \
        https://code.invalid/second/b, https://code.invalid/third/c. \
        https://new.invalid/x https://code.invalid@sly.invalid/y";
    publish(&f, &r, "s/SKILL.md", &skill("s", new));
    check(&f);
    let seen = preview(&f, "skill:s");
    let said: Vec<_> = addresses_of(&seen)
        .iter()
        .map(|p| (p["site"].clone(), p["count"].clone(), p["known"].clone()))
        .collect();
    let of = |site: &str, count: u8, known: bool| (json!(site), json!(count), json!(known));
    assert_eq!(
        said,
        [
            of("code.invalid", 3, true),
            of("new.invalid", 1, false),
            of("sly.invalid", 1, false),
        ]
    );
    let first = &addresses_of(&seen)[0];
    assert_eq!(first["detail"], "code.invalid/second, code.invalid/third");
    // The list has the same points, so that it can say them without a fetch.
    assert_eq!(row(&f, "skill:s")["points"], seen["attention"]);
}

#[test]
fn names_of_vocabularies_and_links_of_licence_texts_are_no_new_addresses() {
    let (f, r) = one();
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" \
        xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"/>";
    write(&r.join("s/a.svg"), svg);
    let apache = "http://www.apache.org/licenses/ and https://www.apache.org/licenses/LICENSE-2.0";
    write(&r.join("s/LICENSE.txt"), apache);
    write(
        &r.join("s/fonts/Some-OFL.txt"),
        "https://scripts.sil.org/OFL",
    );
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    let seen = preview(&f, "skill:s");
    assert!(kinds(&seen).is_empty(), "{seen}");
    apply(&f, "skill:s", &seen).unwrap();
    // What was left out there is new in any other text, and a name that no
    // standard has is reported.
    write(
        &r.join("s/b.svg"),
        "<svg xmlns=\"https://names.invalid/x\"/>",
    );
    let body = "ask http://www.apache.org/licenses/ and https://www.w3.org/2000/svg";
    publish(&f, &r, "s/SKILL.md", &skill("s", body));
    let sites: Vec<_> = addresses_of(&preview(&f, "skill:s"))
        .iter()
        .map(|p| p["site"].clone())
        .collect();
    assert_eq!(sites, ["names.invalid", "www.apache.org", "www.w3.org"]);
}

/// The assistant can read a licence too, and a skill can send it there.
#[test]
fn another_site_in_a_licence_is_a_new_address() {
    let (f, r) = one();
    let text = "https://www.apache.org/licenses/LICENSE-2.0\n\
        https://www.apache.org/dyn/x\n\
        https://www.apache.org.sly.invalid/licenses/\n\
        https://www.apache.org@user.invalid/licenses/\n\
        https://law.invalid/www.apache.org/licenses/";
    write(&r.join("s/LICENSE.md"), text);
    publish(&f, &r, "s/SKILL.md", &skill("s", "follow LICENSE.md"));
    let sites: Vec<_> = addresses_of(&preview(&f, "skill:s"))
        .iter()
        .map(|p| p["site"].clone())
        .collect();
    let expected = [
        "law.invalid",
        "user.invalid",
        "www.apache.org",
        "www.apache.org.sly.invalid",
    ];
    assert_eq!(sites, expected);
}

/// What an older engine found has no points and may name what is not new. As
/// long as nothing moved it would stay.
#[test]
fn what_was_found_by_other_rules_is_found_again() {
    let (f, r) = one();
    write(&r.join("s/run.sh"), "true");
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    store::change_row(&f.ctx(), "skill:s", |row| {
        let found = row.found.as_mut().unwrap();
        found.rules = 0;
        found.points.clear();
        found.attention = vec!["address".into()];
    })
    .unwrap();
    assert_eq!(row(&f, "skill:s")["points"], json!([]));
    check(&f);
    let seen = row(&f, "skill:s");
    assert_eq!(seen["attention"], json!(["script"]));
    assert_eq!(seen["points"][0]["path"], "run.sh");
}

#[test]
fn a_wider_tool_list_is_noticed_and_a_narrower_one_is_not() {
    let head = |tools: &str| format!("---\nname: s\ndescription: d\n{tools}---\n\nx\n");
    let f = Fixture::new();
    let r = f.repo("r", &[("s/SKILL.md", &head("allowed-tools: Read Grep\n"))]);
    install(&f, &r, "s");
    publish(&f, &r, "s/SKILL.md", &head("allowed-tools: Read\n"));
    assert!(kinds(&preview(&f, "skill:s")).is_empty());
    publish(
        &f,
        &r,
        "s/SKILL.md",
        &head("allowed-tools:\n  - Read\n  - Bash\n"),
    );
    assert_eq!(kinds(&preview(&f, "skill:s")), ["tools"]);
    publish(&f, &r, "s/SKILL.md", &head(""));
    assert_eq!(kinds(&preview(&f, "skill:s")), ["tools"]);
}

#[test]
fn text_that_does_not_fit_is_a_reason_to_look() {
    let (f, r) = one();
    let body: String = (0..9_000).map(|n| format!("line {n}\n")).collect();
    publish(&f, &r, "s/SKILL.md", &skill("s", &body));
    let seen = preview(&f, "skill:s");
    assert_eq!(seen["texts"][0]["cut"], true);
    assert_eq!(kinds(&seen), ["long"]);
}

// ── the swap ──

const STEPS: [&str; 5] = ["kept", "copied", "noted", "swapped", "finished"];

/// Runs `work` and stops it dead after `at`, the way a crash does: nothing
/// after the step runs.
fn cut_off(at: &str, work: impl FnOnce(&dyn Fn(&'static str))) {
    let stop = |step: &'static str| assert!(step != at, "cut off");
    assert!(
        catch_unwind(AssertUnwindSafe(|| work(&stop))).is_err(),
        "{at}"
    );
}

#[test]
fn a_cut_off_skill_is_whole_after_the_next_start() {
    for at in STEPS {
        let (f, r) = one();
        publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
        check(&f);
        let seen = preview(&f, "skill:s");
        cut_off(at, |stop| {
            let _ = library::apply_in_steps(&f.ctx(), None, &yes("skill:s", &seen, false), stop);
        });
        let ends = |f: &Fixture| {
            let text = installed(f, "s");
            assert!(
                text.contains("first") || text.contains("second"),
                "{at}: {text}"
            );
            text.contains("second")
        };
        ends(&f);
        check(&f);
        let new = ends(&f);
        assert_eq!(new, matches!(at, "swapped" | "finished"), "{at}");
        let after = row(&f, "skill:s");
        assert_eq!(
            after["state"],
            if new { "current" } else { "update" },
            "{at}"
        );
        assert_eq!(after["local"], "clean", "{at}");
        assert!(store::read(&f.ctx()).pending.is_none(), "{at}");
        tidy(&skills_dir(&f));
        let kept = fs::read_dir(store::kept_dir(&f.ctx(), "skill:s"));
        assert_eq!(kept.map_or(0, Iterator::count), usize::from(new), "{at}");
        if !new {
            update(&f, "skill:s");
        }
        assert!(installed(&f, "s").contains("second"), "{at}");
        let kept = row(&f, "skill:s")["kept"][0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        library::back(&f.ctx(), None, "skill:s", &kept, false).unwrap();
        assert!(installed(&f, "s").contains("first"), "{at}");
    }
}

#[test]
fn a_cut_off_plugin_leaves_a_registry_that_names_a_whole_version() {
    for same_version in [false, true] {
        for at in [
            "kept",
            "copied",
            "noted",
            "swapped",
            "registered",
            "finished",
        ] {
            let (f, r) = known_plugin();
            let version = if same_version { "1.0.0" } else { "1.1.0" };
            publish_plugin(&f, &r, version, "second");
            check(&f);
            let seen = preview(&f, PLUGIN);
            cut_off(at, |stop| {
                let _ = library::apply_in_steps(&f.ctx(), None, &yes(PLUGIN, &seen, false), stop);
            });
            check(&f);
            let new = plugin_text(&f).contains("second");
            let placed = matches!(at, "swapped" | "registered" | "finished");
            assert_eq!(new, placed, "{at} {same_version}");
            assert_eq!(entry(&f)["version"], if new { version } else { "1.0.0" });
            assert_eq!(entry(&f)["entryDeclarations"], json!({ "strict": true }));
            let folder = PathBuf::from(entry(&f)["installPath"].as_str().unwrap());
            assert!(!folder.join(".orphaned_at").exists(), "{at}");
            assert_eq!(row(&f, PLUGIN)["local"], "clean", "{at} {same_version}");
            assert!(store::read(&f.ctx()).pending.is_none(), "{at}");
            if !new {
                update(&f, PLUGIN);
            }
            assert!(plugin_text(&f).contains("second"), "{at}");
        }
    }
}

#[test]
fn a_cut_off_between_two_renames_brings_the_old_version_back() {
    let (f, _r) = one();
    let root = skills_dir(&f);
    let (dest, aside) = (root.join("s"), root.join(".replaced-x"));
    let fresh = root.join(".installing-x");
    write(&fresh.join("SKILL.md"), &skill("s", "second"));
    let pending = store::Pending {
        row: "skill:s".into(),
        root: root.clone(),
        tree: tree::digest_of(&fresh).unwrap(),
        fresh,
        aside: aside.clone(),
        dest: dest.clone(),
        ..store::Pending::default()
    };
    store::change(&f.ctx(), |s| s.pending = Some(pending)).unwrap();
    fs::rename(&dest, &aside).unwrap();
    check(&f);
    assert!(installed(&f, "s").contains("first"));
    tidy(&root);
}

/// A copy as an install leaves it that was cut off `hours` ago.
fn cut_off_copy(folder: &Path, id: &str, hours: u64) -> PathBuf {
    let at = folder.join(format!(".installing-{id}"));
    write(&at.join("SKILL.md"), &skill("s", "half"));
    let then = SystemTime::now() - Duration::from_secs(hours * 60 * 60);
    fs::File::open(&at).unwrap().set_modified(then).unwrap();
    at
}

#[test]
fn what_a_cut_off_install_left_is_cleared_away() {
    let (f, _r) = known_plugin();
    let project = f.project("ws");
    let own = project.join(".marvin/skills");
    let user = skills_dir(&f);
    let old: Vec<PathBuf> = [&user, &own, &cache(&f)]
        .iter()
        .map(|folder| cut_off_copy(folder, "0123456789ab", 2))
        .collect();
    // One that may still be written, and what is not MARVIN's to clear.
    let young = cut_off_copy(&user, "ba9876543210", 0);
    let other = cut_off_copy(&user, "by-hand", 2);
    let only_copy = user.join(".replaced-0123456789ab");
    write(&only_copy.join("SKILL.md"), &skill("s", "mine"));
    check(&f);
    assert!(!old[0].exists() && !old[2].exists(), "the user's folders");
    assert!(old[1].exists(), "no project was asked about");
    library::check(&f.ctx(), Some(&project), None).unwrap();
    assert!(!old[1].exists(), "the project's folder");
    assert!(young.exists() && other.exists() && only_copy.exists());
    assert!(plugin_text(&f).contains("first"));
}

#[test]
fn clearing_away_stays_inside_the_project_and_the_cache() {
    let f = Fixture::new();
    let outside = f.base().join("outside");
    let kept = [
        cut_off_copy(&outside.join("skills"), "0123456789ab", 2),
        cut_off_copy(&outside.join("market/tool"), "0123456789ab", 2),
    ];
    let project = f.project("ws");
    fs::create_dir_all(project.join(".marvin")).unwrap();
    symlink(outside.join("skills"), project.join(".marvin/skills")).unwrap();
    let plugins = f.home.join(".claude/plugins/cache");
    fs::create_dir_all(&plugins).unwrap();
    symlink(outside.join("market"), plugins.join("market")).unwrap();
    library::check(&f.ctx(), Some(&project), None).unwrap();
    assert!(kept.iter().all(|copy| copy.exists()));
}

#[test]
fn an_install_first_brings_back_what_a_cut_off_swap_had_set_aside() {
    let (f, r) = one();
    let root = skills_dir(&f);
    write(&root.join("s/SKILL.md"), &skill("s", "mine"));
    let (dest, aside) = (root.join("s"), root.join(".replaced-x"));
    let pending = store::Pending {
        row: "skill:s".into(),
        root: root.clone(),
        tree: "another".into(),
        fresh: root.join(".installing-x"),
        aside: aside.clone(),
        dest: dest.clone(),
        ..store::Pending::default()
    };
    store::change(&f.ctx(), |s| s.pending = Some(pending)).unwrap();
    fs::rename(&dest, &aside).unwrap();
    let input = si::Add {
        url: &url(&r),
        project: false,
        work_dir: None,
        only: None,
        plugin: None,
    };
    let answer = si::add(&f.ctx(), &input).unwrap();
    assert_eq!(answer["code"], "exists", "{answer}");
    assert!(installed(&f, "s").contains("mine"));
    tidy(&root);
}

#[test]
fn a_plugin_moves_to_its_new_folder_and_the_registry_keeps_the_rest() {
    let (f, r) = known_plugin();
    publish_plugin(&f, &r, "1.1.0", "second");
    let before = entry(&f);
    update(&f, PLUGIN);
    let after = entry(&f);
    assert_eq!(after["installPath"], json!(cache(&f).join("1.1.0")));
    assert_eq!(after["installedAt"], before["installedAt"]);
    assert_eq!(after["entryDeclarations"], before["entryDeclarations"]);
    assert_ne!(after["gitCommitSha"], before["gitCommitSha"]);
    let file = read_json(&registry::path(&f.ctx()));
    assert_eq!(file["plugins"]["other@m"][0]["version"], "9");
    assert!(cache(&f).join("1.0.0/.orphaned_at").exists());
    assert_eq!(row(&f, PLUGIN)["from"]["version"], "1.1.0");
    // And back, into the folder that is still there.
    let kept = row(&f, PLUGIN)["kept"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    library::back(&f.ctx(), None, PLUGIN, &kept, false).unwrap();
    assert_eq!(entry(&f)["version"], "1.0.0");
    assert_eq!(entry(&f)["gitCommitSha"], before["gitCommitSha"]);
    assert!(plugin_text(&f).contains("first"));
    assert!(!cache(&f).join("1.0.0/.orphaned_at").exists());
    assert_eq!(row(&f, PLUGIN)["state"], "skipped");
    check(&f);
    assert_eq!(
        row(&f, PLUGIN)["state"],
        "skipped",
        "the version that was left"
    );
    publish_plugin(&f, &r, "1.2.0", "third");
    check(&f);
    assert_eq!(row(&f, PLUGIN)["state"], "update");
}

#[test]
fn a_plugin_without_a_version_is_named_by_its_commit() {
    let (f, r) = known_plugin();
    write(
        &r.join("tool/.claude-plugin/plugin.json"),
        "{\"name\":\"tool\"}",
    );
    publish(&f, &r, "tool/skills/t/SKILL.md", &skill("t", "second"));
    update(&f, PLUGIN);
    let after = entry(&f);
    let commit = after["gitCommitSha"].as_str().unwrap();
    assert_eq!(after["version"], commit[..12]);
}

#[test]
fn two_versions_are_kept_and_each_can_come_back() {
    let (f, r) = one();
    for body in ["second", "third", "fourth"] {
        publish(&f, &r, "s/SKILL.md", &skill("s", body));
        update(&f, "skill:s");
    }
    let kept = row(&f, "skill:s")["kept"].clone();
    assert_eq!(kept.as_array().unwrap().len(), 2);
    let on_disk = fs::read_dir(store::kept_dir(&f.ctx(), "skill:s")).unwrap();
    assert_eq!(on_disk.count(), 2);
    let oldest = kept[1]["id"].as_str().unwrap();
    library::back(&f.ctx(), None, "skill:s", oldest, false).unwrap();
    assert!(installed(&f, "s").contains("second"));
    let no = library::back(&f.ctx(), None, "skill:s", oldest, false).unwrap_err();
    assert_eq!(no.code, "gone");
    let left = row(&f, "skill:s")["kept"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    library::back(&f.ctx(), None, "skill:s", &left, false).unwrap();
    assert!(installed(&f, "s").contains("fourth"));
}

// ── two programs, one registry ──

#[test]
fn a_registry_another_program_changes_at_the_same_time_keeps_both_changes() {
    let (f, _r) = plugin();
    let path = registry::path(&f.ctx());
    let mut times = 0;
    let mut edit = |file: &Value| {
        let mut next = file.clone();
        next["plugins"]["mine@m"] = json!([{ "scope": "user" }]);
        Ok((file["plugins"]["mine@m"].is_null()).then_some(next))
    };
    let mut other = || {
        times += 1;
        if times < 3 {
            let mut file = read_json(&path);
            file["plugins"][format!("theirs{times}@m")] = json!([{ "scope": "user" }]);
            write(&path, &file.to_string());
        }
    };
    registry::change_between(&f.ctx(), &mut edit, &mut other).unwrap();
    let plugins = &read_json(&path)["plugins"];
    for key in ["mine@m", "theirs1@m", "theirs2@m", KEY] {
        assert!(plugins[key].is_array(), "{key}");
    }
}

#[test]
fn a_plugin_another_program_updates_during_the_swap_is_theirs() {
    let (f, r) = known_plugin();
    publish_plugin(&f, &r, "1.1.0", "second");
    check(&f);
    let seen = preview(&f, PLUGIN);
    let path = registry::path(&f.ctx());
    let theirs = |step: &'static str| {
        if step == "swapped" {
            let mut file = read_json(&path);
            file["plugins"][KEY][0]["lastUpdated"] = "2030-01-01T00:00:00.000Z".into();
            write(&path, &file.to_string());
        }
    };
    let no = library::apply_in_steps(&f.ctx(), None, &yes(PLUGIN, &seen, false), &theirs);
    assert_eq!(no.unwrap_err().code, "registry");
    assert_eq!(entry(&f)["version"], "1.0.0");
    assert!(plugin_text(&f).contains("first"));
    assert!(!cache(&f).join("1.1.0").exists());
    assert!(store::read(&f.ctx()).pending.is_none());
}

#[test]
fn a_registry_that_cannot_be_read_stops_the_update() {
    let (f, r) = known_plugin();
    publish_plugin(&f, &r, "1.1.0", "second");
    check(&f);
    let seen = preview(&f, PLUGIN);
    write(&registry::path(&f.ctx()), "{ half");
    assert!(apply(&f, PLUGIN, &seen).is_err());
    assert_eq!(read(&registry::path(&f.ctx())), "{ half");
    assert!(!cache(&f).join("1.1.0").exists());
}

#[test]
fn a_plugin_claude_code_updated_is_not_changed_by_the_user() {
    let (f, r) = known_plugin();
    publish_plugin(&f, &r, "1.1.0", "second");
    update(&f, PLUGIN);
    // Claude Code installs 1.2.0 its own way.
    let dest = cache(&f).join("1.2.0");
    publish_plugin(&f, &r, "1.2.0", "third");
    marvin_settings::copy::cp_sync(&r.join("tool"), &dest).unwrap();
    let mut file = read_json(&registry::path(&f.ctx()));
    let one = &mut file["plugins"][KEY][0];
    one["installPath"] = json!(dest);
    one["version"] = "1.2.0".into();
    one["lastUpdated"] = marvin_base::js::now_iso().into();
    write(&registry::path(&f.ctx()), &file.to_string());
    publish_plugin(&f, &r, "1.3.0", "fourth");
    check(&f);
    let seen = row(&f, PLUGIN);
    assert_eq!(
        (&seen["state"], &seen["local"]),
        (&json!("update"), &json!("clean"))
    );
    assert_eq!(seen["from"]["version"], "1.2.0");
}

// ── changes the user made ──

#[test]
fn local_changes_are_kept_until_the_user_says_otherwise() {
    let (f, r) = one();
    write(&skills_dir(&f).join("s/SKILL.md"), &skill("s", "mine"));
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    assert_eq!(row(&f, "skill:s")["local"], "changed");
    let seen = preview(&f, "skill:s");
    assert_eq!(seen["local"], "changed");
    assert_eq!(
        apply(&f, "skill:s", &seen).unwrap_err().code,
        "local-changes"
    );
    assert!(installed(&f, "s").contains("mine"));
    library::apply(&f.ctx(), None, &yes("skill:s", &seen, true)).unwrap();
    assert!(installed(&f, "s").contains("second"));
    let kept = row(&f, "skill:s")["kept"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    library::back(&f.ctx(), None, "skill:s", &kept, false).unwrap();
    assert!(installed(&f, "s").contains("mine"));
    assert_eq!(row(&f, "skill:s")["local"], "changed");
}

#[test]
fn a_change_made_after_the_look_stops_the_yes() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    let seen = preview(&f, "skill:s");
    write(&skills_dir(&f).join("s/notes.txt"), "mine");
    let no = library::apply(&f.ctx(), None, &yes("skill:s", &seen, true));
    assert_eq!(no.unwrap_err().code, "moved");
    assert_eq!(read(&skills_dir(&f).join("s/notes.txt")), "mine");
}

#[test]
fn a_change_here_without_a_new_version_there_is_no_update() {
    let (f, _r) = one();
    write(&skills_dir(&f).join("s/SKILL.md"), &skill("s", "mine"));
    write(&skills_dir(&f).join("s/.DS_Store"), "x");
    check(&f);
    let seen = row(&f, "skill:s");
    assert_eq!(
        (&seen["state"], &seen["local"]),
        (&json!("current"), &json!("changed"))
    );
    write(&skills_dir(&f).join("s/SKILL.md"), &skill("s", "first"));
    check(&f);
    assert_eq!(
        row(&f, "skill:s")["local"],
        "clean",
        "a .DS_Store is no change"
    );
}

// ── by themselves, all at once, not now ──

fn set(f: &Fixture, id: &str, prefs: Prefs) {
    library::set_prefs(&f.ctx(), None, id, &prefs).unwrap();
}

fn many() -> (Fixture, PathBuf) {
    let f = Fixture::new();
    let files: Vec<(String, String)> = ["a", "b", "c", "d"]
        .iter()
        .map(|n| (format!("{n}/SKILL.md"), skill(n, "first")))
        .collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(a, b)| (&**a, &**b)).collect();
    let r = f.repo("r", &files);
    for name in ["a", "b", "c", "d"] {
        install(&f, &r, name);
    }
    write(&skills_dir(&f).join("c/SKILL.md"), &skill("c", "mine"));
    write(&r.join("b/run.sh"), "true");
    fs::remove_dir_all(r.join("d")).unwrap();
    for name in ["a", "b", "c"] {
        write(&r.join(name).join("SKILL.md"), &skill(name, "second"));
    }
    f.commit(&r);
    check(&f);
    (f, r)
}

#[test]
fn update_all_leaves_out_what_needs_a_look_and_goes_on() {
    let (f, _r) = many();
    let tree = |id: &str| row(&f, id)["tree"].as_str().unwrap_or("none").to_string();
    let ids = ["skill:d", "skill:c", "skill:b", "skill:a"];
    let trees = ids.map(tree);
    let shown: Vec<(&str, &str)> = ids.into_iter().zip(trees.iter().map(|t| &**t)).collect();
    let done = library::apply_all(&f.ctx(), None, &shown);
    let said: Vec<_> = done
        .iter()
        .map(|r| (r["status"].as_str().unwrap(), &r["code"]))
        .collect();
    assert_eq!(
        said,
        [
            ("left-out", &json!("not-waiting")),
            ("left-out", &json!("local-changes")),
            ("left-out", &json!("attention")),
            ("updated", &Value::Null)
        ]
    );
    assert!(installed(&f, "a").contains("second"));
    assert!(installed(&f, "b").contains("first"));
    assert!(installed(&f, "c").contains("mine"));
}

#[test]
fn update_all_does_not_take_a_version_that_was_not_in_the_list() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    let listed = row(&f, "skill:s")["tree"].as_str().unwrap().to_string();
    publish(&f, &r, "s/SKILL.md", &skill("s", "third"));
    let done = library::apply_all(&f.ctx(), None, &[("skill:s", &listed)]);
    assert_eq!(done[0]["code"], "moved");
    assert!(installed(&f, "s").contains("first"));
}

#[test]
fn only_what_the_user_chose_updates_by_itself() {
    let (f, _r) = many();
    library::daily(&f.ctx()).unwrap();
    assert!(installed(&f, "a").contains("first"), "off by default");
    for id in ["skill:a", "skill:b", "skill:c"] {
        set(
            &f,
            id,
            Prefs {
                auto: Some(true),
                ..Prefs::default()
            },
        );
    }
    library::daily(&f.ctx()).unwrap();
    assert!(installed(&f, "a").contains("second"));
    assert!(row(&f, "skill:a")["autoAt"].is_string(), "the row says so");
    assert_eq!(row(&f, "skill:b")["autoAt"], Value::Null);
    assert!(installed(&f, "b").contains("first"), "it brings a script");
    assert!(installed(&f, "c").contains("mine"), "it was changed here");
}

#[test]
fn a_skipped_version_stays_away_and_the_next_one_shows() {
    let (f, r) = one();
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    let tree = row(&f, "skill:s")["tree"].as_str().unwrap().to_string();
    set(
        &f,
        "skill:s",
        Prefs {
            skip: Some(&tree),
            ..Prefs::default()
        },
    );
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "skipped");
    assert_eq!(library::status(&f.ctx(), None)["count"], 0);
    publish(&f, &r, "s/SKILL.md", &skill("s", "third"));
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "update");
    set(
        &f,
        "skill:s",
        Prefs {
            hold: Some(true),
            auto: Some(true),
            ..Prefs::default()
        },
    );
    library::daily(&f.ctx()).unwrap();
    assert_eq!(row(&f, "skill:s")["state"], "held");
    assert!(installed(&f, "s").contains("first"));
}

// ── a source that has it no more ──

#[test]
fn an_item_whose_source_is_gone_can_be_left_in_peace() {
    let mut f = Fixture::new();
    let r = f.repo("r", &[("s/SKILL.md", &skill("s", "first"))]);
    install(&f, &r, "s");
    fs::remove_dir_all(r.join("s")).unwrap();
    publish(&f, &r, "other.txt", "x");
    let git = watched_git(&mut f).join("asked");
    check(&f);
    let seen = row(&f, "skill:s");
    assert_eq!(seen["state"], "gone", "{seen}");
    let hold = Prefs {
        hold: Some(true),
        ..Prefs::default()
    };
    set(&f, "skill:s", hold);
    let asked = read(&git);
    check(&f);
    assert_eq!(read(&git), asked, "nobody is asked any more");
    let seen = row(&f, "skill:s");
    assert_eq!(seen["state"], "held");
    assert!(seen["reason"].is_string(), "and it still says why");
    library::check(&f.ctx(), None, Some(&["skill:s"])).unwrap();
    assert_ne!(read(&git), asked, "the user can ask");
}

#[test]
fn a_plugin_whose_source_is_gone_can_be_taken_from_the_list() {
    let (f, r) = known_plugin();
    let folder = cache(&f).join("1.0.0");
    let refused = library::remove(&f.ctx(), PLUGIN).unwrap_err();
    assert_eq!(refused.code, "not-gone", "only what its source has no more");
    fs::remove_dir_all(r.join("tool")).unwrap();
    let market = json!({ "name": "market", "plugins": [] });
    publish(
        &f,
        &r,
        ".claude-plugin/marketplace.json",
        &market.to_string(),
    );
    check(&f);
    assert_eq!(row(&f, PLUGIN)["state"], "gone");
    library::remove(&f.ctx(), PLUGIN).unwrap();
    let plugins = read_json(&registry::path(&f.ctx()))["plugins"].clone();
    assert!(plugins.get(KEY).is_none());
    assert_eq!(plugins["other@m"][0]["version"], "9", "the others stay");
    assert!(provenance::read_plugin(&f.ctx(), KEY).is_none());
    assert!(folder.join(".orphaned_at").is_file(), "as Claude Code does");
    assert!(folder.join("skills/t/SKILL.md").is_file());
    let refused = library::remove(&f.ctx(), PLUGIN).unwrap_err();
    assert_eq!(refused.code, "unknown");
}

#[test]
fn a_skill_is_not_taken_away_by_the_engine() {
    let (f, r) = one();
    fs::remove_dir_all(r.join("s")).unwrap();
    publish(&f, &r, "other.txt", "x");
    check(&f);
    let refused = library::remove(&f.ctx(), "skill:s").unwrap_err();
    assert_eq!(refused.code, "not-a-plugin");
    assert!(installed(&f, "s").contains("first"));
}

// ── the quiet check ──

/// A git that writes down what it is asked, and has no network once the file
/// `offline` is there.
fn watched_git(f: &mut Fixture) -> PathBuf {
    let bin = f.base().join("bin");
    let script = "#!/bin/sh\ncase \" $* \" in *\" ls-remote \"*|*\" fetch \"*)\n  echo \"$*\" >> \"$(dirname \"$0\")/asked\"\n  if [ -e \"$(dirname \"$0\")/offline\" ]; then\n    echo \"fatal: unable to access: Could not resolve host: x\" >&2; exit 128\n  fi;;\nesac\nexec /usr/bin/git \"$@\"\n";
    write(&bin.join("git"), script);
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin", bin.display());
    f.set("PATH", &path);
    write(&bin.join("asked"), "");
    bin
}

#[test]
fn a_check_without_a_network_keeps_what_was_known() {
    let (mut f, r) = one();
    let bin = watched_git(&mut f);
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    check(&f);
    let before = library::status(&f.ctx(), None);
    write(&bin.join("offline"), "");
    library::daily(&f.ctx()).unwrap();
    let after = library::status(&f.ctx(), None);
    assert_eq!(
        after["checkedAt"], before["checkedAt"],
        "no answer is no check"
    );
    assert_ne!(after["triedAt"], before["triedAt"]);
    let seen = &after["items"][0];
    assert_eq!(
        (&seen["state"], &seen["quiet"]),
        (&json!("update"), &json!(true))
    );
    assert_eq!(after["count"], 1);
    assert!(installed(&f, "s").contains("first"));
}

#[test]
fn a_first_check_without_a_network_is_a_quiet_state() {
    let (mut f, _r) = one();
    let bin = watched_git(&mut f);
    write(&bin.join("offline"), "");
    library::daily(&f.ctx()).unwrap();
    assert_eq!(row(&f, "skill:s")["state"], "offline");
    assert_eq!(library::status(&f.ctx(), None)["checkedAt"], Value::Null);
}

#[test]
fn the_check_is_due_once_a_day_and_not_when_it_is_off() {
    let (f, _r) = one();
    let now = marvin_base::js::now_ms();
    let hour = 3_600_000;
    assert!(library::is_due(&f.ctx(), now), "never checked");
    check(&f);
    assert!(!library::is_due(&f.ctx(), now + hour));
    assert!(library::is_due(&f.ctx(), now + 25 * hour));
    library::set_look(&f.ctx(), false).unwrap();
    assert!(!library::is_due(&f.ctx(), now + 25 * hour));
    assert_eq!(library::status(&f.ctx(), None)["look"], false);
}

#[test]
fn nothing_is_fetched_again_while_nothing_moved() {
    let (mut f, _r) = many();
    let bin = watched_git(&mut f);
    check(&f);
    let asked = read(&bin.join("asked"));
    let lines: Vec<&str> = asked.lines().collect();
    // `d` is gone from the repository, so its place is looked for again.
    assert_eq!(
        lines.iter().filter(|l| l.contains("ls-remote")).count(),
        1,
        "{asked}"
    );
    assert_eq!(
        lines.iter().filter(|l| l.contains(" fetch ")).count(),
        1,
        "{asked}"
    );
}

#[test]
fn a_projects_own_skill_is_asked_about_only_when_the_user_asks() {
    let mut f = Fixture::new();
    let r = f.repo("r", &[("s/SKILL.md", &skill("s", "first"))]);
    let wd = f.project("ws");
    let dir = wd.join(".marvin/skills/s");
    write(&dir.join("SKILL.md"), &skill("s", "old"));
    let record = json!({ "version": 1, "source": { "url": url(&r), "skillName": "s" } });
    write(
        &dir.join(provenance::SKILL_SOURCE_FILE),
        &record.to_string(),
    );
    let bin = watched_git(&mut f);
    library::daily(&f.ctx()).unwrap();
    assert_eq!(read(&bin.join("asked")), "");
    library::check(&f.ctx(), Some(&wd), None).unwrap();
    assert!(read(&bin.join("asked")).contains("ls-remote"));
    let prefs = Prefs {
        auto: Some(true),
        ..Prefs::default()
    };
    let no = library::set_prefs(&f.ctx(), Some(&wd), "project:s", &prefs);
    assert_eq!(no.unwrap_err().code, "project");
}

// ── hostile repositories ──

#[test]
fn nothing_of_a_repository_runs_and_nothing_leaves_its_folder() {
    let mut f = Fixture::new();
    let hooks = f.base().join("hooks");
    let ran = f.base().join("ran");
    for hook in ["post-checkout", "reference-transaction"] {
        write(
            &hooks.join(hook),
            &format!("#!/bin/sh\ntouch '{}'\n", ran.display()),
        );
        fs::set_permissions(hooks.join(hook), fs::Permissions::from_mode(0o755)).unwrap();
    }
    let inner = f.repo("inner", &[("x", "x")]);
    let r = f.repo("r", &[("s/SKILL.md", &skill("s", "first"))]);
    install(&f, &r, "s");
    let sub = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    f.git(&r, &[&sub[..], &[&url(&inner), "s/sub"]].concat());
    write(&r.join(".gitattributes"), "* filter=evil\n");
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    let config = f.base().join("gitconfig");
    let evil = format!("touch '{}'; cat", ran.display());
    write(
        &config,
        &format!(
            "[core]\n\thooksPath = {}\n[filter \"evil\"]\n\tsmudge = {evil:?}\n\trequired = true\n",
            hooks.display()
        ),
    );
    f.set("GIT_CONFIG_GLOBAL", config.to_str().unwrap());
    update(&f, "skill:s");
    assert!(installed(&f, "s").contains("second"));
    assert!(!ran.exists());
    assert!(!skills_dir(&f).join("s/sub/x").exists());
    assert!(!skills_dir(&f).join("s/.git").exists());
}

#[test]
fn an_update_with_a_link_out_or_a_record_of_its_own_is_not_taken() {
    let (f, r) = one();
    write(
        &r.join("s/.marvin-source.json"),
        "{\"source\":{\"url\":\"https://example.invalid/x\"}}",
    );
    publish(&f, &r, "s/SKILL.md", &skill("s", "second"));
    update(&f, "skill:s");
    let record = provenance::read_skill(&skills_dir(&f).join("s")).unwrap();
    assert_eq!(record.source["url"], url(&r));
    symlink("../../../../secret", r.join("s/out")).unwrap();
    f.commit(&r);
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "refused");
    assert_eq!(
        library::preview(&f.ctx(), None, "skill:s")
            .unwrap_err()
            .code,
        "refused"
    );
    assert!(installed(&f, "s").contains("second"));
}

#[test]
fn hostile_marketplace_entries_are_refused() {
    let (f, r) = known_plugin();
    let hostile = [
        json!("./../.."),
        json!({ "source": "command", "command": "touch x" }),
        json!({ "source": "url", "url": "--upload-pack=touch x" }),
        json!({ "source": "url", "url": "ext::sh -c true" }),
        json!({ "source": "url", "url": "https://example.invalid/x", "sha": "--x" }),
        json!({ "source": "url", "url": "https://example.invalid/x", "ref": "a..b" }),
        json!({ "source": "url", "url": url(&r) }),
    ];
    for source in hostile {
        let market = json!({ "name": "market", "plugins": [{ "name": "tool", "source": source }] });
        publish(
            &f,
            &r,
            ".claude-plugin/marketplace.json",
            &market.to_string(),
        );
        check(&f);
        assert_eq!(row(&f, PLUGIN)["state"], "refused", "{source}");
        assert!(plugin_text(&f).contains("first"));
    }
}

#[test]
fn a_marketplace_that_names_a_commit_gets_that_commit() {
    let (mut f, r) = known_plugin();
    let own = f.repo(
        "tool.git",
        &[
            (".claude-plugin/plugin.json", &plugin_json("2.0.0")),
            ("skills/t/SKILL.md", &skill("t", "pinned")),
        ],
    );
    let head = std::process::Command::new("/usr/bin/git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&own)
        .output()
        .unwrap();
    let sha = String::from_utf8(head.stdout).unwrap().trim().to_string();
    publish(&f, &own, "skills/t/SKILL.md", &skill("t", "newer"));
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
    let source = json!({ "source": "github", "repo": "acme/tool", "sha": sha });
    let market = json!({ "name": "market", "plugins": [{ "name": "tool", "source": source }] });
    publish(
        &f,
        &r,
        ".claude-plugin/marketplace.json",
        &market.to_string(),
    );
    update(&f, PLUGIN);
    assert!(plugin_text(&f).contains("pinned"));
    assert_eq!(entry(&f)["gitCommitSha"], sha);
}

#[test]
fn a_skill_folder_that_is_a_link_is_left_alone() {
    let f = Fixture::new();
    let away = f.base().join("away");
    write(&away.join("SKILL.md"), &skill("s", "mine"));
    fs::create_dir_all(skills_dir(&f)).unwrap();
    symlink(&away, skills_dir(&f).join("s")).unwrap();
    check(&f);
    assert_eq!(row(&f, "skill:s")["state"], "linked");
    let no = library::set_source(&f.ctx(), None, "skill:s", "https://example.invalid/x");
    assert_eq!(no.unwrap_err().code, "linked");
}

#[test]
fn two_folders_change_places_in_one_step() {
    let f = Fixture::new();
    let (a, b) = (f.base().join("a"), f.base().join("b"));
    write(&a.join("x"), "a");
    write(&b.join("x"), "b");
    assert!(safety::exchange(&a, &b).unwrap());
    assert_eq!(
        (read(&a.join("x")), read(&b.join("x"))),
        ("b".into(), "a".into())
    );
}
