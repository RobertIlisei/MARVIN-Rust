//! `backlog-mcp.ts`: the model's way into the backlog.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use marvin_base::js;
use marvin_base::paths::{self, DataDir};
use marvin_claude::{McpServer, ToolResult};
use serde_json::{Map, Value};

use super::ToolSet;
use super::schema::{Field, Kind, optional, required, validate};
use crate::backlog::derive::derive_backlog_from_git;
use crate::backlog::groom::{Options, groom_backlog, render_groom_report};
use crate::backlog::notify::{Tabs, notify_tabs_of_resolution};
use crate::backlog::{
    self, AddInput, BacklogItem, Claim, ClaimRefusal, KINDS, Status, TYPE_ALIASES, UpdateFields,
};

const NAME: &str = "marvin-backlog";
const LISTING: &str = include_str!("backlog.json");

const ANY: Kind = Kind::Str {
    min: None,
    max: None,
};
const SOME: Kind = Kind::Str {
    min: Some(1),
    max: None,
};
const ALIASES: &[&str] = &["bug", "chore", "debt", "idea"];
const RESOLUTIONS: &[&str] = &["keep", "done", "dismissed"];
const STATUSES: &[&str] = &["provisional", "open", "doing", "done", "dismissed", "all"];
const POSITIVE: Kind = Kind::Int {
    above: (0, false),
    max: None,
};

fn fields(tool: &str) -> Option<&'static [Field]> {
    const ADD: &[Field] = &[
        required("title", SOME),
        optional("force", Kind::Bool),
        optional("body", ANY),
        optional("severity", ANY),
        optional("priority", ANY),
        optional("type", Kind::Enum(ALIASES)),
        optional("release", ANY),
        optional("origin", ANY),
        optional("waitsOn", ANY),
        optional("relatesTo", ANY),
        optional("kind", Kind::Enum(&KINDS)),
        optional("blocked", Kind::Bool),
        optional("blockedOn", ANY),
        optional("provisional", Kind::Bool),
    ];
    const LIST: &[Field] = &[
        optional("status", Kind::Enum(STATUSES)),
        optional(
            "limit",
            Kind::Int {
                above: (0, false),
                max: Some(200),
            },
        ),
        optional(
            "offset",
            Kind::Int {
                above: (0, true),
                max: None,
            },
        ),
    ];
    const CLAIM: &[Field] = &[required("id", SOME)];
    const RESOLVE: &[Field] = &[
        required("id", SOME),
        required("resolution", Kind::Enum(RESOLUTIONS)),
        optional("note", ANY),
    ];
    const UPDATE: &[Field] = &[
        required("id", SOME),
        optional("severity", ANY),
        optional("priority", ANY),
        optional("kind", Kind::Enum(&KINDS)),
        optional("type", Kind::Enum(ALIASES)),
        optional("release", ANY),
        optional("origin", ANY),
        optional("waitsOn", ANY),
        optional("blocked", Kind::Bool),
        optional(
            "blockedOn",
            Kind::Str {
                min: None,
                max: Some(200),
            },
        ),
        optional("note", SOME),
        optional("body", SOME),
    ];
    const GROOM: &[Field] = &[
        optional("staleDays", POSITIVE),
        optional("maxFindings", POSITIVE),
    ];
    match tool {
        "backlog_add" => Some(ADD),
        "backlog_list" => Some(LIST),
        "backlog_claim" => Some(CLAIM),
        "backlog_resolve" => Some(RESOLVE),
        "backlog_update" => Some(UPDATE),
        "backlog_groom" => Some(GROOM),
        _ => None,
    }
}

fn overlap_note(related: &[BacklogItem], lead: &str) -> String {
    if related.is_empty() {
        return String::new();
    }
    let list: Vec<String> = related
        .iter()
        .map(|i| format!("`{}` \"{}\" [{}]", i.id, i.title, i.status.as_str()))
        .collect();
    let count = if related.len() == 1 {
        "1 live item looks".to_string()
    } else {
        format!("{} live items look", related.len())
    };
    format!(
        " {lead} {count} like the same work: {}. Mention this to the user and let THEM decide \
         whether to merge or resolve \u{2014} do not resolve or rewrite them yourself.",
        list.join(", ")
    )
}

/// The path-like reference of an item, as the project holds it. One outside the
/// project counts as present: missing cannot be claimed of it.
pub fn reference_exists(work_dir: &Path, reference: &str) -> bool {
    let root = paths::absolute(work_dir);
    let path = paths::resolve(&root.join(reference));
    path == root || !path.starts_with(&root) || path.exists()
}

/// Who calls, and what it may reach beyond the project's folder.
#[derive(Clone)]
pub struct BacklogTools {
    pub cwd: PathBuf,
    pub data: DataDir,
    pub marvin_session_id: Option<String>,
    pub branch: Option<String>,
    pub project_id: Option<String>,
    /// The other tabs, for the notice of a resolution.
    pub tabs: Option<Arc<dyn Tabs>>,
    /// The one item the runtime started this tab for (ADR-0139).
    pub pulled: Option<String>,
}

struct Args<'a>(&'a Map<String, Value>);

impl<'a> Args<'a> {
    fn text(&self, key: &str) -> Option<&'a str> {
        self.0.get(key).and_then(Value::as_str)
    }
    fn owned(&self, key: &str) -> Option<String> {
        self.text(key).map(str::to_string)
    }
    fn flag(&self, key: &str) -> Option<bool> {
        self.0.get(key).and_then(Value::as_bool)
    }
    fn number(&self, key: &str) -> Option<f64> {
        self.0.get(key).and_then(Value::as_f64)
    }
}

impl BacklogTools {
    fn session(&self) -> Option<&str> {
        self.marvin_session_id.as_deref().filter(|s| !s.is_empty())
    }
    fn branch(&self) -> Option<&str> {
        self.branch.as_deref().filter(|s| !s.is_empty())
    }

    fn add(&self, args: &Args) -> ToolResult {
        let severity = args.text("severity").or_else(|| args.text("priority"));
        let severity = match severity.map(|s| backlog::parse_severity(&Value::from(s))) {
            Some(Err(e)) => return ToolResult::error(e),
            Some(Ok(parsed)) => Some(Value::from(parsed.as_str())),
            None => None,
        };
        let title = args.text("title").unwrap_or_default();
        let body = args.text("body").unwrap_or_default();
        if let Err(why) = backlog::classify_backlog_text(title, body) {
            return ToolResult::error(format!(
                "Rejected \u{2014} this isn't an actionable backlog item ({why}). The backlog \
                 holds deferred WORK; record facts via `remember`, status in git, and \
                 decisions in an ADR (ADR-0044)."
            ));
        }
        let nonempty = |key: &str| args.owned(key).filter(|v| !v.is_empty());
        let input = AddInput {
            title: title.to_string(),
            body: nonempty("body"),
            severity,
            kind: nonempty("kind"),
            r#type: nonempty("type"),
            release: args.owned("release"),
            origin: args.owned("origin"),
            waits_on: args.owned("waitsOn"),
            relates_to: nonempty("relatesTo"),
            blocked: args.flag("blocked"),
            blocked_on: nonempty("blockedOn"),
            session_id: self.session().map(str::to_string),
            provisional: args.flag("provisional") == Some(true),
            force: args.flag("force") == Some(true),
        };
        let added = match backlog::add_backlog_item(&self.cwd, &input) {
            Ok(added) => added,
            Err(fail) => return ToolResult::error(fail.message()),
        };
        if let Some(duplicate) = &added.duplicate_of {
            let title = &added.item.title;
            if let Some(holder) = &added.duplicate_held_by {
                return ToolResult::text(format!(
                    "NOT parked \u{2014} this is already being worked: `{duplicate}` \
                     (\"{title}\") is `doing`, held by {holder}. \
                     Do NOT fix it here as well: tell the user another tab holds it, and let them decide whether to \
                     switch to that tab or continue. If it is genuinely different work, call `backlog_add` again with `force: true`."
                ));
            }
            return ToolResult::text(format!(
                "NOT parked \u{2014} this restates an item already open: `{duplicate}` \
                 (\"{title}\"). Nothing was lost; that item still stands. \
                 If your note adds something, update THAT item's body instead of parking a \
                 second one. If it is genuinely different work, call `backlog_add` again \
                 with `force: true` and say why in the body."
            ));
        }
        let item = &added.item;
        let provisional = item.status == Status::Provisional;
        let next = if provisional {
            "Auto-captured \u{2014} list it at the handoff and keep/dismiss with `backlog_resolve`."
        } else {
            "Surfaces next session and in the backlog panel; resolve with `backlog_resolve`."
        };
        let unclassified = if added.created && item.kind == "unspecified" {
            " It is UNCLASSIFIED \u{2014} call `backlog_add` again with the same title and a `kind` \
             (bug | feature | investigate | test | docs | chore), plus `blocked`/`blockedOn` if it \
             waits on someone outside the repo. An unclassified item makes the user's filters useless."
        } else {
            ""
        };
        ToolResult::text(format!(
            "{} backlog item `{}` ({}{}). {next}{unclassified}{}",
            if added.created { "Parked" } else { "Updated" },
            item.id,
            item.severity.as_str(),
            if provisional { ", provisional" } else { "" },
            overlap_note(&added.related, "Possible overlap \u{2014}")
        ))
    }

    fn list(&self, args: &Args) -> ToolResult {
        let status = args.text("status");
        // What git proves fixed is closed first.
        let derived = derive_backlog_from_git(&self.data, &self.cwd.to_string_lossy(), false, None);
        let short = |sha: &str| js::slice_to(sha, 9);
        let derived_line = if derived.resolved.is_empty() {
            String::new()
        } else {
            let closed: Vec<String> = derived
                .resolved
                .iter()
                .map(|r| format!("`{}` ({})", r.id, short(&r.sha)))
                .collect();
            format!(
                "\n\nClosed just now because their fix is on {}: {}.",
                derived.branch.as_deref().unwrap_or("null"),
                closed.join(", ")
            )
        };
        let mut unknown = String::new();
        if !derived.ignored.is_empty() {
            let lines: Vec<String> = derived
                .ignored
                .iter()
                .take(5)
                .map(|u| format!("{} \"{}\" \u{2014} {}", short(&u.sha), u.value, u.why))
                .collect();
            unknown.push_str(&format!(
                "\n\n`Fixes-Backlog:` lines that closed nothing (the whole value must be a comma-separated list of existing slugs): {}.",
                lines.join("; ")
            ));
        }
        if !derived.held.is_empty() {
            let held: Vec<String> = derived.held.iter().map(|h| format!("`{h}`")).collect();
            unknown.push_str(&format!(
                "\n\nFixed on the branch but held by an open tab, so left as they are: {}.",
                held.join(", ")
            ));
        }
        if let Some(status @ ("done" | "dismissed" | "all")) = status {
            let page = backlog::list_resolved(
                &self.cwd,
                Status::parse(status),
                Some(args.number("limit").unwrap_or(50.0)),
                Some(args.number("offset").unwrap_or(0.0)),
            );
            if page.items.is_empty() {
                return ToolResult::text(if status == "all" {
                    "No closed backlog items.".to_string()
                } else {
                    format!("No {status} backlog items.")
                });
            }
            let lines: Vec<String> = page
                .items
                .iter()
                .map(|i| {
                    let derived = if i.resolved_by == "derived" {
                        " \u{b7} derived"
                    } else {
                        ""
                    };
                    let evidence = if i.evidence.is_empty() {
                        String::new()
                    } else {
                        format!(" \u{b7} {}", short(&i.evidence))
                    };
                    format!(
                        "- [{}{derived}] ({}) {} \u{2014} backlog/{}.md{evidence}",
                        i.status.as_str(),
                        i.severity.as_str(),
                        i.title,
                        i.id
                    )
                })
                .collect();
            let end = page.offset + page.items.len() as f64;
            let more = if page.has_more {
                format!(
                    "\n\nMore: call backlog_list again with offset {}.",
                    js::number_to_string(end)
                )
            } else {
                String::new()
            };
            return ToolResult::text(format!(
                "Closed ({}\u{2013}{} of {}):\n{}{more}{derived_line}{unknown}",
                js::number_to_string(page.offset + 1.0),
                js::number_to_string(end),
                page.total,
                lines.join("\n")
            ));
        }
        let items = backlog::list_backlog(&self.cwd, status);
        if items.is_empty() {
            let none = status.map_or("No open backlog items.".to_string(), |s| {
                format!("No {s} backlog items.")
            });
            return ToolResult::text(format!("{none}{derived_line}{unknown}"));
        }
        let mine = |i: &BacklogItem| self.session() == Some(i.claimed_by.as_str());
        let lines: Vec<String> = items
            .iter()
            .map(|i| {
                let doing = i.status == Status::Doing;
                let held = doing
                    .then(|| backlog::describe_claim(&i.claimed_by, &i.claimed_branch))
                    .flatten()
                    .map(|h| {
                        if mine(i) {
                            " \u{b7} held by THIS tab".to_string()
                        } else {
                            format!(" \u{b7} {h}")
                        }
                    })
                    .unwrap_or_default();
                let mut meta = Vec::new();
                if !i.release.is_empty() {
                    meta.push(i.release.clone());
                }
                if i.blocked && !i.blocked_on.is_empty() {
                    meta.push(format!("waits on {}", i.blocked_on));
                }
                let meta = if meta.is_empty() {
                    String::new()
                } else {
                    format!(" \u{b7} {}", meta.join(" \u{b7} "))
                };
                format!(
                    "- [{}{held}] ({}) {}{meta} \u{2014} backlog/{}.md",
                    i.status.as_str(),
                    i.severity.as_str(),
                    i.title,
                    i.id
                )
            })
            .collect();
        let elsewhere = items
            .iter()
            .any(|i| i.status == Status::Doing && !i.claimed_by.is_empty() && !mine(i));
        let warning = if elsewhere {
            "\n\nAn item marked `doing \u{b7} tab: \u{2026}` is being worked by ANOTHER tab right now \u{2014} do not start it here; tell the user."
        } else {
            ""
        };
        ToolResult::text(format!(
            "Backlog ({}):\n{}{warning}{derived_line}{unknown}",
            items.len(),
            lines.join("\n")
        ))
    }

    fn claim(&self, args: &Args) -> ToolResult {
        let id = args.text("id").unwrap_or_default();
        if let Some(own) = self.pulled.as_deref().filter(|own| *own != id) {
            return ToolResult::error(format!(
                "Refused: this tab was started for the backlog item `{own}` and takes no other one (ADR-0139). Leave `{id}` where it is."
            ));
        }
        let Some(session) = self.session() else {
            return ToolResult::error("claiming needs a session; this caller has none.");
        };
        let claim = Claim {
            session_id: session.to_string(),
            branch: self.branch().map(str::to_string),
        };
        match backlog::claim_backlog_item(&self.cwd, id, &claim, &js::now_iso()) {
            Err(ClaimRefusal::Held { error, .. }) => ToolResult::error(error),
            Err(ClaimRefusal::Other(fail)) => ToolResult::error(fail.message()),
            Ok((_, true)) => {
                ToolResult::text(format!("Backlog item `{id}` is already held by this tab."))
            }
            Ok((_, false)) => {
                let branch = self.branch().map(|b| format!(" ({b})")).unwrap_or_default();
                ToolResult::text(format!(
                    "Claimed backlog item `{id}` for this tab{branch}. It shows as `doing` to every other tab; `backlog_resolve` releases it."
                ))
            }
        }
    }

    fn resolve(&self, args: &Args) -> ToolResult {
        let id = args.text("id").unwrap_or_default();
        let resolution = args.text("resolution").unwrap_or_default();
        let note = args.text("note");
        let keep = resolution == "keep";
        if let Some(own) = &self.pulled {
            let filed = || {
                let item = backlog::get_backlog_item(&self.cwd, id)?;
                Some(item.filed_by(self.session()?))
            };
            let filed = own != id && filed() == Some(true);
            // What it noted down itself it may keep, as every tab may.
            if !(filed && keep) {
                return self.propose(own, id, filed, resolution, note);
            }
        }
        let outcome = if keep {
            backlog::set_backlog_status(&self.cwd, id, Status::Open, note, None)
                .map(|item| (item, Vec::new()))
        } else {
            let status = Status::parse(resolution).unwrap_or(Status::Done);
            backlog::resolve_backlog_item(&self.cwd, id, status, note)
        };
        let (item, related) = match outcome {
            Ok(found) => found,
            Err(fail) => return ToolResult::error(fail.message()),
        };
        // Tell the tabs this touches, so none of them redoes it.
        let mut told = String::new();
        let project = self.project_id.as_deref().filter(|p| !p.is_empty());
        if !keep
            && let (Some(project), Some(session), Some(tabs)) =
                (project, self.session(), &self.tabs)
        {
            let n = notify_tabs_of_resolution(
                tabs.as_ref(),
                project,
                &self.cwd,
                session,
                self.branch(),
                &item,
            )
            .iter()
            .filter(|x| x.delivered != "skipped")
            .count();
            if n > 0 {
                told = format!(
                    " {n} other tab{} notified.",
                    if n == 1 { " was" } else { "s were" }
                );
            }
        }
        let head = if keep {
            format!("Backlog item `{id}` kept (now open).")
        } else {
            format!("Backlog item `{id}` marked {resolution}.{told}")
        };
        ToolResult::text(format!(
            "{head}{}",
            overlap_note(&related, "Still open \u{2014}")
        ))
    }

    /// A pulled tab closes nothing, not its own item either. `filed`: it noted
    /// this one down itself.
    fn propose(
        &self,
        own: &str,
        id: &str,
        filed: bool,
        resolution: &str,
        note: Option<&str>,
    ) -> ToolResult {
        let status = Status::parse(resolution).filter(|_| filed || own == id);
        let (Some(status), Some(session)) = (status, self.session()) else {
            return ToolResult::error(format!(
                "Refused: this tab was started for the backlog item `{own}`; it can only propose that one, and what it filed itself, as done or dismissed (ADR-0139). The user or the supervisor decides about the others."
            ));
        };
        let now = js::now_iso();
        match backlog::propose_resolution(&self.cwd, id, session, status, note, &now) {
            Ok(()) => ToolResult::text(format!(
                "Recorded as a proposal: `{id}` {resolution}. The item stays as it is and closes when a commit with the line `Fixes-Backlog: {id}` is on the project's branch, or when the user or the supervisor resolves it."
            )),
            Err(fail) => ToolResult::error(fail.message()),
        }
    }

    fn update(&self, args: &Args) -> ToolResult {
        let id = args.text("id").unwrap_or_default();
        let raw = args.text("severity").or_else(|| args.text("priority"));
        let keys = [
            "kind",
            "type",
            "release",
            "origin",
            "waitsOn",
            "blocked",
            "blockedOn",
            "body",
            "note",
        ];
        if raw.is_none() && !keys.iter().any(|k| args.0.contains_key(*k)) {
            return ToolResult::error(
                "nothing to change \u{2014} pass at least one of severity, kind, release, origin, blocked, blockedOn, body, note.",
            );
        }
        let severity = match raw.map(|s| backlog::parse_severity(&Value::from(s))) {
            Some(Err(e)) => return ToolResult::error(e),
            Some(Ok(parsed)) => Some(parsed),
            None => None,
        };
        let fields = UpdateFields {
            severity: severity.map(|s| Value::from(s.as_str())),
            body: args.owned("body"),
            kind: args.owned("kind"),
            r#type: args.owned("type"),
            release: args.owned("release"),
            origin: args.owned("origin"),
            blocked: args.flag("blocked"),
            blocked_on: args.owned("blockedOn"),
            waits_on: args.owned("waitsOn"),
            note: args.owned("note"),
        };
        let item = match backlog::update_backlog_item(&self.cwd, id, &fields, js::now_ms()) {
            Ok(item) => item,
            Err(fail) => return ToolResult::error(fail.message()),
        };
        let cleared = |v: &str| {
            if v.is_empty() {
                "(cleared)".to_string()
            } else {
                v.to_string()
            }
        };
        let mut changed = Vec::new();
        if let Some(s) = severity {
            changed.push(format!("severity={}", s.as_str()));
        }
        if let Some(kind) = args.text("kind") {
            changed.push(format!("kind={kind}"));
        }
        if let Some(t) = args.text("type") {
            let kind = TYPE_ALIASES
                .iter()
                .find(|(from, _)| *from == t)
                .map_or("undefined", |(_, to)| to);
            changed.push(format!("kind={kind} (from type)"));
        }
        if let Some(v) = args.text("release") {
            changed.push(format!("release={}", cleared(v)));
        }
        if let Some(v) = args.text("origin") {
            changed.push(format!("origin={}", cleared(v)));
        }
        if let Some(v) = args.text("waitsOn") {
            changed.push(format!("blockedOn={} (from waitsOn)", cleared(v)));
        }
        if let Some(b) = args.flag("blocked") {
            changed.push(format!("blocked={b}"));
        }
        if let Some(v) = args.text("blockedOn") {
            changed.push(if v.is_empty() {
                "blockedOn=(cleared)".into()
            } else {
                format!("blockedOn=\"{v}\"")
            });
        }
        if args.0.contains_key("body") {
            changed.push(format!("body ({} chars)", js::len(&item.body)));
        }
        if args.0.contains_key("note") {
            changed.push("note appended".into());
        }
        ToolResult::text(format!(
            "Backlog item `{id}` updated: {}.",
            changed.join(", ")
        ))
    }

    fn groom(&self, args: &Args) -> ToolResult {
        let items = backlog::list_backlog(&self.cwd, None);
        if items.is_empty() {
            return ToolResult::text("Backlog is empty \u{2014} nothing to groom.");
        }
        let exists = |reference: &str| reference_exists(&self.cwd, reference);
        let mut options = Options::at(js::now_ms());
        options.stale_days = args.number("staleDays");
        options.max_findings = args.number("maxFindings").map(|n| n as usize);
        options.file_exists = Some(&exists);
        ToolResult::text(render_groom_report(&groom_backlog(&items, &options)))
    }
}

impl ToolSet for BacklogTools {
    fn call(&self, tool: &str, args: &Value) -> ToolResult {
        let Some(fields) = fields(tool) else {
            return ToolResult::error(format!("MCP error -32602: Tool {tool} not found"));
        };
        let args = match validate(tool, fields, args) {
            Ok(args) => Args(args),
            Err(text) => return ToolResult::error(text),
        };
        match tool {
            "backlog_add" => self.add(&args),
            "backlog_list" => self.list(&args),
            "backlog_claim" => self.claim(&args),
            "backlog_resolve" => self.resolve(&args),
            "backlog_update" => self.update(&args),
            _ => self.groom(&args),
        }
    }
}

/// `marvin-backlog`, for one caller.
pub fn backlog_server(tools: BacklogTools) -> McpServer {
    super::server(NAME, LISTING, Arc::new(tools))
}
