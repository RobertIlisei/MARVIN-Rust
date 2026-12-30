//! `supervisor-view.ts`: grounds and ledger lines as the window shows them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use marvin_base::{fsx, js, json};
use marvin_policy::fs_constants::{has_deny_segment, is_secret_read_name};
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::policy::{adr_number, file_ref, is_slug};
use crate::util::{ellipsis, inside, str_of};

const EXCERPT_MAX: usize = 200;
const ADR_DIRS: [&str; 3] = ["docs/decisions", "docs/adr", "docs/adrs"];

/// Where a project's grounds are read.
pub struct GroundView {
    pub project: String,
    pub main_root: String,
    pub charter: String,
}

fn cap(text: &str) -> String {
    ellipsis(text, EXCERPT_MAX)
}

fn secret_path(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let name = path.file_name().map(|n| n.to_string_lossy());
    name.is_some_and(|n| is_secret_read_name(&n)) || has_deny_segment(&text)
}

/// A file under `root` by its spelling and by where it really is, that is not
/// a secret.
fn openable(root: &str, rel: &str) -> Option<PathBuf> {
    let abs = inside(root, rel)?;
    let real = std::fs::canonicalize(&abs).ok()?;
    let real_root = std::fs::canonicalize(root).ok()?;
    if !real.starts_with(&real_root) || !real.is_file() || secret_path(&real) {
        return None;
    }
    (!secret_path(&abs)).then_some(abs)
}

fn lines_of(path: &Path) -> Vec<String> {
    fsx::read_text(path)
        .unwrap_or_default()
        .split('\n')
        .map(str::to_string)
        .collect()
}

fn adr_file(root: &str, num: &str) -> Option<PathBuf> {
    let prefix = format!("{num}-");
    ADR_DIRS.iter().find_map(|d| {
        let dir = Path::new(root).join(d);
        let found = fsx::read_dir_names(&dir)
            .ok()?
            .into_iter()
            .find(|n| n.starts_with(&prefix) && n.ends_with(".md"))?;
        Some(dir.join(found))
    })
}

fn first_heading(path: &Path) -> Option<String> {
    lines_of(path).iter().take(40).find_map(|l| {
        let rest = js::trim(l).strip_prefix('#')?;
        let text = js::trim(rest);
        (rest.starts_with(js::is_ws) && !text.is_empty()).then(|| text.to_string())
    })
}

fn first_body_line(path: &Path) -> Option<String> {
    let mut in_front = false;
    for raw in lines_of(path).iter().take(60) {
        let line = js::trim(raw);
        if line == "---" {
            in_front = !in_front;
        } else if !in_front && !line.is_empty() && !line.starts_with('#') {
            return Some(line.to_string());
        }
    }
    None
}

fn open_target(path: Option<&Path>, line: Option<u64>) -> Value {
    let Some(path) = path else { return Value::Null };
    let mut out = json!({"path": path.to_string_lossy()});
    if let Some(line) = line.filter(|l| *l > 0) {
        out["line"] = line.into();
    }
    out
}

impl Supervisor {
    pub fn ground_view(&self, project: &str, work_dir: &str) -> GroundView {
        GroundView {
            project: project.into(),
            main_root: work_dir.into(),
            charter: str_of(&self.state(project), "charter").into(),
        }
    }

    fn tab_root(&self, project: &str, session: &str) -> Option<String> {
        let meta = self.meta(project, session)?;
        let tree = meta.get("tree")?;
        (tree["mode"] == "worktree")
            .then(|| tree["path"].as_str().map(str::to_string))
            .flatten()
    }

    pub fn project_ground(&self, g: &Value, view: &GroundView, tab: Option<&str>) -> Value {
        let resolved = g["provenance"] != "unresolved";
        let provenance = if g["provenance"] == "strong" {
            "strong"
        } else {
            "weak"
        };
        let reference = str_of(g, "ref");
        let tree = tab.unwrap_or("main");
        let out = |kind: &str,
                   r: String,
                   tree: &str,
                   label: String,
                   excerpt: Option<String>,
                   target: Value| {
            json!({"provenance": provenance, "resolved": resolved, "kind": kind, "ref": r,
                "tree": tree, "label": label, "excerpt": excerpt, "openTarget": target})
        };
        let main = Value::Null;
        match str_of(g, "kind") {
            "plan" => {
                let n = js::trim(reference);
                out(
                    "plan-step",
                    format!("plan:[{n}]"),
                    tree,
                    format!("Plan step {n}"),
                    None,
                    main,
                )
            }
            "charter" => out(
                "charter",
                "charter".into(),
                "main",
                "Charter".into(),
                resolved.then(|| cap(reference)),
                main,
            ),
            "dod" => out(
                "dod",
                "dod".into(),
                tree,
                "The user's brief".into(),
                resolved.then(|| cap(reference)),
                main,
            ),
            "adr" => {
                let num = adr_number(js::trim(reference));
                let r = num
                    .as_ref()
                    .map_or_else(|| reference.to_string(), |n| format!("ADR-{n}"));
                let file = num
                    .filter(|_| resolved)
                    .and_then(|n| adr_file(&view.main_root, &n));
                let heading = file.as_deref().and_then(first_heading).map(|h| cap(&h));
                let label = heading.clone().unwrap_or_else(|| r.clone());
                out(
                    "adr",
                    r,
                    "main",
                    label,
                    heading,
                    open_target(file.as_deref(), None),
                )
            }
            "memory" => {
                let slug = js::trim(reference);
                let abs = (resolved && is_slug(slug))
                    .then(|| openable(&view.main_root, &format!(".marvin/memory/{slug}.md")))
                    .flatten();
                let line = abs.as_deref().and_then(first_body_line).map(|l| cap(&l));
                out(
                    "memory",
                    format!("memory:{slug}"),
                    "main",
                    format!("Memory: {slug}"),
                    line,
                    open_target(abs.as_deref(), None),
                )
            }
            "file" => {
                let found = file_ref(js::trim(reference));
                let (main_tree, rel, line) =
                    found.unwrap_or_else(|| (true, reference.to_string(), None));
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let line = line.map(|l| js::number(&l) as u64);
                let root = if main_tree {
                    Some(view.main_root.clone())
                } else {
                    tab.and_then(|t| self.tab_root(&view.project, t))
                };
                let abs = root
                    .filter(|_| resolved)
                    .and_then(|root| openable(&root, &rel));
                let line = line.filter(|l| *l > 0);
                let excerpt = abs.as_deref().zip(line).and_then(|(path, l)| {
                    let at = usize::try_from(l - 1).ok()?;
                    lines_of(path).get(at).map(|l| js::trim(l).to_string())
                });
                let shown = line.map_or_else(|| rel.clone(), |l| format!("{rel}:{l}"));
                out(
                    "file",
                    format!("file:{shown}"),
                    if main_tree { "main" } else { tree },
                    shown,
                    excerpt.filter(|e| !e.is_empty()).map(|e| cap(&e)),
                    open_target(abs.as_deref(), line),
                )
            }
            _ => json!({"provenance": "weak", "resolved": false, "kind": "file", "ref": reference,
                "tree": "main", "label": reference, "excerpt": null, "openTarget": null}),
        }
    }

    /// The newest `limit` matching lines before `before`, oldest first.
    pub fn project_ledger(&self, project: &str, query: &LedgerQuery, view: &GroundView) -> Value {
        let all = self.followups.ledger.read(project, None, None);
        let mut pairings: HashMap<&str, &Value> = HashMap::new();
        let mut reveals: HashSet<&str> = HashSet::new();
        for e in &all {
            let proposal = str_of(e, "proposalId");
            if proposal.is_empty() {
                continue;
            }
            if e["kind"] == "pairing" {
                pairings.insert(proposal, e);
            }
            if e["kind"] == "reveal" {
                reveals.insert(proposal);
            }
        }
        let is = |e: &Value, key: &str, want: Option<&str>| {
            want.is_none_or(|w| e[key].as_str() == Some(w))
        };
        let today = self.now_iso()[..10].to_string();
        let indexed: Vec<(usize, &Value)> = all
            .iter()
            .enumerate()
            .filter(|(_, e)| is(e, "tab", query.session) && is(e, "decision", query.decision))
            .collect();
        let today_count = indexed
            .iter()
            .filter(|(_, e)| str_of(e, "at").starts_with(&today))
            .count();
        let window: Vec<(usize, &Value)> = indexed
            .into_iter()
            .filter(|(seq, _)| query.before.is_none_or(|b| (*seq as u64) < b))
            .collect();
        let page = &window[window.len().saturating_sub(query.limit.max(1))..];
        let has_more = window.len() > page.len();
        let null = Value::Null;
        let entries: Vec<Value> = page
            .iter()
            .map(|(seq, e)| {
                let e: &Value = e;
                let or_null = |key: &str| e.get(key).filter(|v| !v.is_null()).unwrap_or(&null).clone();
                let verb = str_of(e, "verb");
                let mut pairing = Value::Null;
                let id = str_of(e, "id");
                if e["kind"] == "verb"
                    && (verb == "answer" || verb == "confirm")
                    && (e["decision"] == "propose" || e["decision"] == "act")
                    && !id.is_empty()
                {
                    pairing = match pairings.get(id).map(|p| &p["pairing"]).filter(|p| p.is_object()) {
                        Some(p) => json!({"actualAnswer": p["actualAnswer"], "answeredBy": p["answeredBy"],
                            "agreement": p["agreement"],
                            "proposalSeenBeforeAnswer": p["proposalSeenBeforeAnswer"]}),
                        None => json!({"actualAnswer": null, "answeredBy": null, "agreement": "pending",
                            "proposalSeenBeforeAnswer": reveals.contains(id)}),
                    };
                }
                let grounds: Vec<Value> = e["grounds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|g| self.project_ground(g, view, e["tab"].as_str()))
                    .collect();
                // A line about the permission itself names it otherwise.
                let grant = match or_null("grantId") {
                    Value::Null => or_null("permissionId"),
                    id => id,
                };
                let mut reason = Map::new();
                reason.insert(
                    "code".into(),
                    e["reasonCode"].as_str().unwrap_or("unspecified").into(),
                );
                if let Some(text) = e.get("reason") {
                    reason.insert("text".into(), text.clone());
                }
                json!({
                    "seq": seq,
                    "id": or_null("id"),
                    "at": e["at"],
                    "wakeId": or_null("wakeId"),
                    "triggers": or_null("triggers"),
                    "actor": actor_of(e),
                    "kind": or_null("kind"),
                    "mandateId": or_null("mandateId"),
                    "grantId": grant,
                    "category": or_null("category"),
                    "sessionId": or_null("tab"),
                    "tabTitle": or_null("tabTitle"),
                    "verb": e["verb"],
                    "decision": or_null("decision"),
                    "mode": or_null("mode"),
                    "argDigest": or_null("argsDigest"),
                    "argSummary": or_null("argSummary"),
                    "reason": reason,
                    "grounds": grounds,
                    "pairing": pairing,
                    "inboxItemId": or_null("inboxItemId"),
                    "costUsd": if e["costUsd"].is_number() { e["costUsd"].clone() } else { Value::Null },
                })
            })
            .collect();
        let next = page.first().filter(|_| has_more).map(|(seq, _)| *seq);
        json!({"entries": entries, "hasMore": has_more, "nextBefore": next, "todayCount": today_count})
    }
}

pub struct LedgerQuery<'a> {
    pub before: Option<u64>,
    pub limit: usize,
    pub session: Option<&'a str>,
    pub decision: Option<&'a str>,
}

/// Who a ledger line is of: whom the line names, or for one that names nobody
/// what its kind says.
pub fn actor_of(e: &Value) -> &'static str {
    match str_of(e, "by") {
        "" => {}
        "user" => return "user",
        "supervisor" => return "supervisor",
        "marvin" => return "runtime",
        // Another program, under whatever name it gave.
        _ => return "external",
    }
    match str_of(e, "kind") {
        "verb" => "supervisor",
        "control"
            if json::truthy(e.get("verb"))
                && (e["verb"] == "auto-pause" || e["verb"] == "boot") =>
        {
            "runtime"
        }
        "control" | "inbox" | "message" | "reveal" => "user",
        _ => "runtime",
    }
}
