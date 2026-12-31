//! `cross-layer-refs.test.ts`: the three consumers the call graph missed.

mod common;

use common::*;
use marvin_graph::cross::{Report, cross_layer_references, render, route_segments};

const ENUM: &str =
    "public enum DocumentType {\n  INVOICE_FINAL,\n  REPORT_SUMMARY,\n  CERTIFICATE_ORIGIN,\n}\n";
const ROUTE: &str = "@GetMapping(\"/accounts/{id}/export-settings/scheduled-export-user\")\nclass ProfileController { void get() { requireOwnAccount(); } }\n";

fn repo() -> Project {
    let p = project();
    p.git_init();
    p.write("api/DocumentType.java", ENUM);
    p.write(
        "spec/document.openapi.yaml",
        "DocumentType:\n  enum: [INVOICE_FINAL, REPORT_SUMMARY, CERTIFICATE_ORIGIN]\n",
    );
    p.write(
        "infra/storage.toml",
        "rpc_bind_addr = \"[::]:3901\"\nrpc_secret = \"abc\"\n",
    );
    p.write(
        "scripts/restore.sh",
        "cp infra/storage.toml /tmp/g.toml\ndocker run -v /tmp/g.toml:/etc/storage.toml storage\n",
    );
    p.write("api/ProfileController.java", ROUTE);
    p.write(
        "web/exports.tsx",
        "fetch(`/accounts/${aid}/export-settings/scheduled-export-user`)\n",
    );
    p.commit_all("base");
    p
}

async fn refs(p: &Project, file: &str) -> Report {
    cross_layer_references(&p.env(), &p.dir(), "HEAD", &[file.to_string()]).await
}

#[tokio::test]
async fn finds_the_spec_that_lists_the_siblings_but_not_the_value() {
    let p = repo();
    p.write(
        "api/DocumentType.java",
        &ENUM.replace("ORIGIN,\n", "ORIGIN,\n  PROOF_OF_SUBMISSION,\n"),
    );
    let r = refs(&p, "api/DocumentType.java").await;
    let gaps: Vec<(&str, &str)> = r
        .gaps
        .iter()
        .map(|g| (g.token.as_str(), g.file.as_str()))
        .collect();
    assert_eq!(
        gaps,
        [("PROOF_OF_SUBMISSION", "spec/document.openapi.yaml")]
    );
    assert!(render(&r).contains("missing from spec/document.openapi.yaml"));
}

#[tokio::test]
async fn finds_a_script_that_names_a_changed_config_file() {
    let p = repo();
    p.write(
        "infra/storage.toml",
        "rpc_bind_addr = \"[::]:3901\"\nrpc_secret_file = \"/run/secrets/storage_rpc_secret\"\n",
    );
    let r = refs(&p, "infra/storage.toml").await;
    let file = r
        .refs
        .iter()
        .find(|x| x.token == "storage.toml")
        .expect("ref");
    assert_eq!(file.kind.name(), "file");
    assert_eq!(file.locations[0], "scripts/restore.sh:1");
}

#[tokio::test]
async fn finds_a_page_that_calls_a_changed_route() {
    let p = repo();
    p.write(
        "api/ProfileController.java",
        &ROUTE.replace("requireOwnAccount", "requireActingAccount"),
    );
    let r = refs(&p, "api/ProfileController.java").await;
    let route = r
        .refs
        .iter()
        .find(|x| x.token == "scheduled-export-user")
        .expect("ref");
    assert_eq!(route.kind.name(), "path");
    assert_eq!(route.locations, ["web/exports.tsx:1"]);
}

/// ADR-0012: the change is read as it is, by no program the repository names.
#[tokio::test]
async fn reads_the_change_without_the_programs_of_the_repository() {
    let p = repo();
    p.write(".git/info/attributes", "* diff=d\n");
    let ran = p.root.join(".git/ran");
    let program = format!("touch '{}'; echo nothing #", ran.display());
    for name in ["diff.external", "diff.d.textconv"] {
        p.git(&["config", name, &program]);
    }
    p.write(
        "api/ProfileController.java",
        &ROUTE.replace("requireOwnAccount", "requireActingAccount"),
    );
    let r = refs(&p, "api/ProfileController.java").await;
    assert!(r.refs.iter().any(|x| x.token == "scheduled-export-user"));
    assert!(!ran.exists());
}

#[tokio::test]
async fn never_reports_the_branchs_own_files() {
    let p = repo();
    p.write(
        "web/exports.tsx",
        "fetch(`/accounts/${aid}/export-settings/scheduled-export-user`) // edited\n",
    );
    let r = refs(&p, "web/exports.tsx").await;
    assert!(r.refs.iter().all(|x| {
        x.locations
            .iter()
            .all(|l| !l.starts_with("web/exports.tsx"))
    }));
}

/// A name that starts another, one with signs of an expression in it, and a
/// file that is not UTF-8.
#[tokio::test]
async fn finds_each_name_as_it_is_written() {
    let p = repo();
    p.write("infra/pool.v1+a.toml", "size_limit = 1\n");
    p.write("lib/old.ts", "const a = ORDER_STATE_NEW_LATE;\n");
    p.write(
        "lib/label.ts",
        "INVOICE_FINAL, REPORT_SUMMARY\nORDER_STATE_NEW_LATE\n",
    );
    p.write(
        "scripts/pool.sh",
        "# pool-v1+a.toml\ncp infra/pool.v1+a.toml x\n",
    );
    let latin = std::path::Path::new(&p.dir()).join("scripts/latin.sh");
    std::fs::write(latin, b"# gr\xf6\xdfe\n\xf6 pool.v1+a.toml\n").expect("file");
    p.commit_all("more");
    p.write("infra/pool.v1+a.toml", "size_limit = 2\n");
    p.write(
        "api/DocumentType.java",
        &ENUM.replace(
            "ORIGIN,\n",
            "ORIGIN,\n  ORDER_STATE_NEW,\n  ORDER_STATE_NEW_LATE,\n",
        ),
    );
    let changed = ["infra/pool.v1+a.toml", "api/DocumentType.java"].map(String::from);
    let r = cross_layer_references(&p.env(), &p.dir(), "HEAD", &changed).await;
    let places: Vec<(&str, &[String])> = r
        .refs
        .iter()
        .map(|f| (f.token.as_str(), &f.locations[..]))
        .collect();
    let two = ["scripts/latin.sh:2", "scripts/pool.sh:2"].map(String::from);
    assert_eq!(places, [("pool.v1+a.toml", &two[..])]);
    // The longer name was there before; the shorter one only within it.
    let gaps: Vec<(&str, &str)> = r
        .gaps
        .iter()
        .map(|g| (g.token.as_str(), g.file.as_str()))
        .collect();
    assert_eq!(gaps, [("ORDER_STATE_NEW", "spec/document.openapi.yaml")]);
}

#[test]
fn keeps_only_static_distinctive_segments() {
    let found = route_segments("x(\"/api/v1/{accountId}/export-settings/scheduled-export-user\")");
    assert!(found.has("export-settings") && found.has("scheduled-export-user"));
    assert!(!found.has("api") && !found.has("{accountId}"));
}

/// `graph_change_impact` takes its file list from the model, and the auditors may call it.
#[tokio::test]
async fn reads_nothing_outside_the_repository_by_path_or_through_a_link() {
    let p = repo();
    let outside = project();
    outside.write("Other.java", ROUTE);
    let target = std::path::Path::new(&outside.dir()).join("Other.java");
    std::os::unix::fs::symlink(&target, format!("{}/api/Linked.java", p.dir())).expect("link");
    let name = std::path::Path::new(&outside.dir())
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    for file in [format!("../{name}/Other.java"), "api/Linked.java".into()] {
        let r = refs(&p, &file).await;
        assert!(
            !r.refs.iter().any(|x| x.token == "scheduled-export-user"),
            "{file}"
        );
    }
}
