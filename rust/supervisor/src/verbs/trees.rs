//! `worktrees`, `close_session`, `review_scope` and `new_session`: integration,
//! closing and opening are the user's, so these make cards.

use marvin_base::{js, json};
use marvin_followups::supervisor::ledger::digest_args;
use marvin_sessions::posture::{self, Direction, Patch};
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use super::{MAX_MESSAGE_CHARS, UNWRITTEN, Verbs, head, new_id, put, text_arg, trimmed_arg};
use crate::facts::{facts_summary, scope_contradictions};
use crate::inbox::{Draft, build_raw_act};
use crate::util::str_of;

fn slugs_of(args: &Value) -> Vec<String> {
    args["slugs"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .map(crate::util::show)
        .collect()
}

fn human(kind: &str, label: &str, rule: &str) -> Value {
    json!({"code": kind, "label": label, "rule": rule})
}

impl Verbs {
    fn refuse(&self, verb: &str, tab: Option<&str>, code: &str, why: &str, digest: &str) -> String {
        self.note(
            verb,
            tab,
            "refuse",
            code,
            why,
            json!({"argsDigest": digest}),
        )
    }

    /// The card is raised and then the line says so.
    fn carded(
        &self,
        verb: &str,
        tab: Option<&str>,
        draft: Draft,
        reason: &str,
        extra: Value,
    ) -> (String, Option<String>) {
        let id = new_id();
        let mode = str_of(&self.state(), "mode").to_string();
        let item = self.raise(draft, &mode, &id, verb);
        let Some(item_id) = item.clone() else {
            let why = "the card could not be saved; nothing was proposed";
            return (self.note(verb, tab, "refuse", "ledger", why, extra), None);
        };
        let mut line = json!({"id": id, "inboxItemId": item_id});
        if let Value::Object(extra) = extra {
            for (k, v) in extra {
                line[k] = v;
            }
        }
        (
            self.note(verb, tab, "escalate", "human-only", reason, line),
            item,
        )
    }

    pub(super) async fn worktrees(&self, args: &Value) -> String {
        let op = str_of(args, "op");
        if op == "list" {
            return match self.cx.deps.worktrees().await {
                Ok(all) => json::stringify_pretty(&Value::from(all)),
                Err(why) => format!("Refused: {why}."),
            };
        }
        let slugs = slugs_of(args);
        if op == "preview" {
            let wanted = (!slugs.is_empty()).then_some(slugs);
            return json::stringify_pretty(&self.cx.deps.preview(wanted).await);
        }
        let verb = format!("worktrees.{op}");
        let push = op == "prepare-mr" && args["push"] == true;
        let request = op == "prepare-mr" && args["openMergeRequest"] == true;
        let digest = digest_args(&json!({"op": op, "slugs": slugs, "push": push,
            "openMergeRequest": request}));
        let state = self.state();
        if state["mode"] == "off" {
            return self.refuse(&verb, None, "off", "the supervisor is off", &digest);
        }
        if let Err(why) = self.limit("", &format!("{verb}:{digest}")) {
            return self.note(
                &verb,
                None,
                "drop",
                "rate-limit",
                &why,
                json!({"argsDigest": digest}),
            );
        }
        if op == "sweep" {
            if let Some(h) = self.act_hold() {
                let decision = if h.escalate { "escalate" } else { "refuse" };
                return self.note(
                    &verb,
                    None,
                    decision,
                    h.code,
                    h.reason,
                    json!({"argsDigest": digest}),
                );
            }
            let id = new_id();
            if !self.intent(&id, &verb, None, &json!({"argsDigest": digest})) {
                return self.refuse(&verb, None, "ledger", UNWRITTEN, &digest);
            }
            let out = match self.cx.deps.sweep().await {
                Ok(out) => out,
                Err(why) => {
                    let why = format!("the sweep failed: {why}");
                    let extra = json!({"id": id, "argsDigest": digest});
                    return self.note(&verb, None, "refuse", "perform-failed", &why, extra);
                }
            };
            let reclaimed: Vec<&str> = out
                .iter()
                .filter(|o| o["deletedBranch"] == true)
                .map(|o| str_of(o, "slug"))
                .collect();
            let summary = if reclaimed.is_empty() {
                "nothing spent to reclaim".to_string()
            } else {
                format!("reclaimed {}", reclaimed.join(", "))
            };
            let extra = json!({"id": id, "argsDigest": digest, "argSummary": head(&summary, 300)});
            self.note(
                &verb,
                None,
                "act",
                "safe-sweep",
                &format!("swept: {summary}"),
                extra,
            );
            return format!("Swept. {}", json::stringify_pretty(&Value::from(out)));
        }
        let all = match self.cx.deps.worktrees().await {
            Ok(all) => all,
            Err(why) => return format!("Refused: {why}."),
        };
        if op != "merge-all" {
            if slugs.is_empty() {
                let why = format!("{op} needs the worktree slug(s)");
                return self.refuse(&verb, None, "no-slugs", &why, &digest);
            }
            if op == "merge" && slugs.len() != 1 {
                let why = "merge takes one slug; merge-all takes none";
                return self.refuse(&verb, None, "one-slug", why, &digest);
            }
            for slug in &slugs {
                let Some(w) = all.iter().find(|w| w["slug"] == slug.as_str()) else {
                    let why = format!("no worktree {slug}");
                    return self.refuse(&verb, None, "no-worktree", &why, &digest);
                };
                if w["state"] == "session" {
                    let why = format!(
                        "{slug} belongs to an open tab — its branch is decided when the user closes the tab (ADR-0109)"
                    );
                    return self.refuse(&verb, None, "open-tab", &why, &digest);
                }
            }
        }
        let grounds = self.grounds(args, None);
        let mut input = json!({"slugs": slugs});
        if op == "prepare-mr" {
            input["push"] = push.into();
            input["openMergeRequest"] = request.into();
        }
        let raw_act = build_raw_act(&verb, &input);
        let preview = match op {
            "drop" => Value::Null,
            "merge-all" => self.cx.deps.preview(None).await,
            _ => self.cx.deps.preview(Some(slugs.clone())).await,
        };
        let (label, kind, rule) = if op == "drop" {
            (
                "Dropping a worktree that holds work is the user's act",
                "discard",
                "§4.3 discard",
            )
        } else {
            (
                "Integration is the user's act",
                "integration",
                "§4.1 integration",
            )
        };
        let mut draft = Draft::new(None, kind, human("human-only", label, rule), "shadow");
        draft.raw_act = raw_act.clone();
        draft.preview = preview;
        let recommendation = head(&text_arg(args, "recommendation"), 500);
        let text = if recommendation.is_empty() {
            str_of(&raw_act, "summary").to_string()
        } else {
            recommendation
        };
        draft.recommendation = json!({"actionId": "perform", "text": text});
        draft.grounds = grounds.clone();
        let mut act = input;
        act["type"] = "worktrees".into();
        act["op"] = op.into();
        draft.act = act;
        let reason = format!("{label} (ADR-0127 §4) — it is in the user's inbox with a preview");
        let extra =
            json!({"argsDigest": digest, "grounds": grounds, "argSummary": raw_act["summary"]});
        self.carded(&verb, None, draft, &reason, extra).0
    }

    fn close_draft(&self, row: &Value, worktree: &str, text: &str, grounds: Vec<Value>) -> Draft {
        let tab = str_of(row, "marvinSessionId");
        let kind = match worktree {
            "keep" => "scope",
            "merge" => "integration",
            _ => "discard",
        };
        let rule = if worktree == "merge" {
            "§4.1 integration"
        } else {
            "§4.3 discard"
        };
        let because = human("human-only", "Closing a tab is the user's act", rule);
        let mut draft = Draft::new(Some(tab), kind, because, "shadow");
        draft.tab_title = row["title"].clone();
        draft.raw_act = build_raw_act(
            "close_session",
            &json!({"marvinSessionId": tab, "worktree": worktree}),
        );
        let text = head(text, 500);
        let text = if text.is_empty() {
            "Close this tab".into()
        } else {
            text
        };
        draft.recommendation = json!({"actionId": "perform", "text": text});
        draft.grounds = grounds;
        draft.act = json!({"type": "close", "sessionId": tab, "worktree": worktree});
        if worktree == "keep"
            && let Some(at) = self.cx.deps.scope_met_at(tab).filter(|a| !a.is_empty())
        {
            draft.dedupe_key = Some(format!("close:{tab}:{at}"));
        }
        draft
    }

    pub(super) async fn close_session(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let worktree = match str_of(args, "worktree") {
            "merge" => "merge",
            "discard" => "discard",
            _ => "keep",
        };
        let digest = digest_args(&json!({"worktree": worktree}));
        let verb = "close_session";
        if !self.visible(&tab) {
            let why = format!("tab {tab} is not delegated to you (or is a supervisor session)");
            let tab = Some(tab.as_str()).filter(|t| !t.is_empty());
            return self.refuse(verb, tab, "delegation", &why, &digest);
        }
        let Some(row) = self.row(&tab).await else {
            let why = format!("no open tab {tab}");
            return self.refuse(verb, Some(&tab), "no-tab", &why, &digest);
        };
        if json::truthy(row.get("turn")) {
            let why = "a turn is running in this tab";
            return self.refuse(verb, Some(&tab), "turn-live", why, &digest);
        }
        if let Err(why) = self.limit(&tab, &format!("close_session:{digest}")) {
            let extra = json!({"argsDigest": digest});
            return self.note(verb, Some(&tab), "drop", "rate-limit", &why, extra);
        }
        let grounds = self.grounds(args, Some(&row));
        let draft = self.close_draft(
            &row,
            worktree,
            &text_arg(args, "recommendation"),
            grounds.clone(),
        );
        let reason =
            "closing a tab is the user's act (ADR-0127 §4, ADR-0111) — it is in the user's inbox";
        let extra = json!({"argsDigest": digest, "grounds": grounds, "argSummary": format!("close {worktree}")});
        self.carded(verb, Some(&tab), draft, reason, extra).0
    }

    pub(super) async fn review_scope(&self, args: &Value) -> String {
        let tab = trimmed_arg(args, "marvinSessionId");
        let text = trimmed_arg(args, "text");
        let verdict = if args["verdict"] == "missing" {
            "missing"
        } else {
            "ready"
        };
        let digest = digest_args(&json!({"verdict": verdict, "text": text}));
        let verb = "review_scope";
        if !self.visible(&tab) {
            let why = format!("tab {tab} is not delegated to you (or is a supervisor session)");
            let tab = Some(tab.as_str()).filter(|t| !t.is_empty());
            return self.refuse(verb, tab, "delegation", &why, &digest);
        }
        let Some(row) = self.row(&tab).await else {
            let why = format!("no open tab {tab}");
            return self.refuse(verb, Some(&tab), "no-tab", &why, &digest);
        };
        if self.cx.deps.scope_met_at(&tab).is_none_or(|a| a.is_empty()) {
            let why = "the tab has not claimed its scope met — there is no claim to review";
            return self.refuse(verb, Some(&tab), "no-scope-met", why, &digest);
        }
        if text.is_empty() || js::len(&text) > MAX_MESSAGE_CHARS {
            let why = format!("the review needs 1–{MAX_MESSAGE_CHARS} characters");
            return self.refuse(verb, Some(&tab), "text", &why, &digest);
        }
        if contains_secret_shape(&text) {
            let why = "the review carries a secret-shaped string (ADR-0127 §6)";
            return self.refuse(verb, Some(&tab), "secret", why, &digest);
        }
        let contradictions = if verdict == "ready" {
            scope_contradictions(&row)
        } else {
            Vec::new()
        };
        if !contradictions.is_empty() {
            let why = format!(
                "a ready verdict contradicts what the runtime read: {}. Call review_scope with verdict \"missing\" and what is missing.",
                contradictions.join("; ")
            );
            return self.refuse(verb, Some(&tab), "facts-contradict", &why, &digest);
        }
        if let Err(why) = self.limit(&tab, &format!("review_scope:{digest}")) {
            let extra = json!({"argsDigest": digest});
            return self.note(verb, Some(&tab), "drop", "rate-limit", &why, extra);
        }
        let grounds = self.grounds(args, Some(&row));
        let draft = if verdict == "ready" {
            let text = format!(
                "{} — the runtime read: {}",
                head(&text, 300),
                facts_summary(&row)
            );
            self.close_draft(&row, "keep", &text, grounds.clone())
        } else {
            let because = human(
                "human-only",
                "Reopening a finished tab's scope is the user's act",
                "§4.6 scope",
            );
            let mut draft = Draft::new(Some(&tab), "scope", because, "shadow");
            draft.tab_title = row["title"].clone();
            draft.raw_act = build_raw_act(
                "send",
                &json!({"marvinSessionId": tab, "message": text, "kind": "instruction"}),
            );
            draft.recommendation = json!({"actionId": "perform",
                "text": "The scope-met claim misses something; send the tab what is missing"});
            draft.grounds = grounds.clone();
            draft.act = json!({"type": "send", "sessionId": tab, "text": text, "kind": "instruction",
                "grounds": grounds, "reopensScope": true});
            draft
        };
        let reason = format!("scope review ({verdict}) — it is in the user's inbox");
        let extra = json!({"argsDigest": digest, "grounds": grounds, "argSummary": format!("scope {verdict}")});
        // The close card is filed first, the followed merge's card next, and
        // this review's line last.
        let id = new_id();
        let mode = str_of(&self.state(), "mode").to_string();
        let Some(item) = self.raise(draft, &mode, &id, verb) else {
            let why = "the card could not be saved; nothing was proposed";
            return self.note(verb, Some(&tab), "refuse", "ledger", why, extra);
        };
        let after = if verdict == "ready" {
            self.follow_on_ready(&tab, &grounds).await
        } else {
            String::new()
        };
        let mut line = extra;
        line["id"] = id.into();
        line["inboxItemId"] = item.into();
        let reply = self.note(verb, Some(&tab), "escalate", "human-only", &reason, line);
        format!("{reply}{after}")
    }

    async fn follow_on_ready(&self, tab: &str, grounds: &[Value]) -> String {
        let project = &self.cx.project;
        let open = self
            .supervisor
            .list_follows(project, Some("open"), Some(tab));
        let Some(f) = open.first() else {
            return String::new();
        };
        let id = str_of(f, "id");
        if f["until"] == "scope-met" {
            // The review's own intent line, written with its card, covers this.
            self.supervisor.end_follow(project, id, "scope-met");
            return format!(
                " The follow on this tab ends with this review — report it to the user with `reply` and `followId: {id}`."
            );
        }
        let all = self.cx.deps.worktrees().await.unwrap_or_default();
        let Some(w) = all.iter().find(|w| w["sessionId"] == tab) else {
            return " The tab has no worktree of its own, so there is no branch to merge — say so in your report.".into();
        };
        let slugs = vec![str_of(w, "slug").to_string()];
        let raw_act = build_raw_act("worktrees.merge", &json!({"slugs": slugs}));
        let because = human(
            "human-only",
            "Integration is the user's act",
            "§4.1 integration",
        );
        let mut draft = Draft::new(None, "integration", because, "shadow");
        draft.raw_act = raw_act.clone();
        draft.preview = self.cx.deps.preview(Some(slugs.clone())).await;
        draft.recommendation = json!({"actionId": "perform",
            "text": "You asked for this merge when the tab was done; its scope review says it is ready."});
        draft.grounds = grounds.to_vec();
        draft.act = json!({"type": "worktrees", "op": "merge", "slugs": slugs});
        draft.origin = json!({"kind": "follow", "followId": id});
        let at = self.cx.deps.scope_met_at(tab).unwrap_or_default();
        draft.dedupe_key = Some(format!("follow-merge:{id}:{at}"));
        let reason = "the user asked for this merge when the tab was done (ADR-0127 §4) — it is in their inbox with a preview";
        let extra = json!({"grounds": grounds, "argSummary": raw_act["summary"],
            "origin": {"kind": "follow", "followId": id}});
        let (_, item) = self.carded("worktrees.merge", Some(tab), draft, reason, extra);
        item.map_or_else(String::new, |item| {
            format!(" The merge the user asked for is card {item} — list it in your report's `items` (`followId: {id}`).")
        })
    }

    pub(super) async fn new_session(&self, args: &Value) -> String {
        let verb = "new_session";
        let request_id = trimmed_arg(args, "requestId");
        let first = trimmed_arg(args, "firstMessage");
        let title = args["title"]
            .as_str()
            .map_or_else(String::new, |t| head(js::trim(t), 120));
        let until = if args["follow"] == "merge-ready" {
            "merge-ready"
        } else {
            "scope-met"
        };
        let wanted = args
            .get("posture")
            .filter(|p| !p.is_null())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let digest = digest_args(&json!({"requestId": request_id, "firstMessage": first,
            "posture": wanted, "tree": args.get("tree").filter(|t| !t.is_null()),
            "title": title, "until": until}));
        let refuse = |code: &str, why: &str| self.refuse(verb, None, code, why, &digest);
        if self.state()["mode"] == "off" {
            return refuse("off", "the supervisor is off");
        }
        let request = (!request_id.is_empty())
            .then(|| self.cx.deps.user_request(&request_id))
            .flatten();
        let Some((asked_at, _)) = request else {
            return refuse(
                "no-request",
                "a new tab is proposed only on the user's own request — cite the id of their message (ADR-0127 §4 item 7)",
            );
        };
        let used = self
            .supervisor
            .list_inbox(&self.cx.project)
            .iter()
            .any(|i| {
                i["act"]["type"] == "new-tab"
                    && i["act"]["requestId"] == request_id.as_str()
                    && (i["state"] == "open" || i["state"] == "resolved")
            });
        if used {
            return refuse(
                "request-used",
                "that request already has its tab — one request, one tab",
            );
        }
        if args.get("tree").is_some_and(|t| t != "worktree") {
            return refuse(
                "tree",
                "a new tab always gets a fresh worktree — never the shared checkout or an existing tree (ADR-0122)",
            );
        }
        if first.is_empty() || js::len(&first) > MAX_MESSAGE_CHARS {
            return refuse(
                "text",
                &format!("the first message needs 1–{MAX_MESSAGE_CHARS} characters"),
            );
        }
        if contains_secret_shape(&first) || contains_secret_shape(&title) {
            return refuse(
                "secret",
                "the first message carries a secret-shaped string (ADR-0127 §6)",
            );
        }
        let patch = if wanted.as_object().is_some_and(|m| !m.is_empty()) {
            match posture::validate_posture_patch(&wanted) {
                Ok(patch) => patch,
                Err(why) => return refuse("posture", &why),
            }
        } else {
            Patch::default()
        };
        if let Err(why) = self.limit("", &format!("new_session:{request_id}")) {
            return self.note(
                verb,
                None,
                "drop",
                "rate-limit",
                &why,
                json!({"argsDigest": digest}),
            );
        }
        let Some(base) = self.cx.deps.new_tab_base().await else {
            return refuse("no-base", "the project has no posture to start a tab from");
        };
        let posture = crate::queue::patched_posture(&base["posture"], &patch);
        let lookup = posture::lookup_in(self.cx.deps.model_costs().await);
        let wider: Vec<&str> = posture::classify_posture_change(&base["posture"], &patch, &lookup)
            .iter()
            .filter(|c| c.direction == Direction::Widen)
            .map(|c| c.field)
            .collect();
        let grounds = self.grounds(args, None);
        let mut input = json!({"firstMessage": first, "tree": "worktree",
            "posture": serde_json::to_value(&patch).unwrap_or_default()});
        let mut act = json!({"type": "new-tab", "requestId": request_id});
        if !title.is_empty() {
            input["title"] = title.clone().into();
            act["title"] = title.clone().into();
        }
        let raw_act = build_raw_act(verb, &input);
        let model = str_of(&posture, "model").to_string();
        let text = |key: &str, none: &str| match posture.get(key) {
            None | Some(Value::Null) => none.to_string(),
            Some(v) => crate::util::show(v),
        };
        let mut new_tab = json!({"firstMessage": first,
            "tree": {"baseRef": base["baseRef"], "baseSha": base["baseSha"], "mode": "worktree"}});
        let mut shown = json!({});
        put(&mut shown, "model", posture.get("model").cloned());
        shown["modelLabel"] = self.cx.deps.model_label(&model).await.into();
        shown["effort"] = text("thinkingMode", "").into();
        shown["strategy"] = text("permissionStrategy", "").into();
        shown["mode"] = text("mode", "agent").into();
        new_tab["posture"] = shown;
        new_tab["wider"] = wider.into();
        new_tab["requestedBy"] = json!({"kind": "user-message", "ref": request_id, "at": asked_at});
        new_tab["delegation"] = "answer-questions".into();
        new_tab["follow"] = json!({"until": until});
        let label = "Opening a tab is the user's act";
        let mut draft = Draft::new(
            None,
            "new-tab",
            human("human-only", label, "§4.7 topology"),
            "shadow",
        );
        draft.raw_act = raw_act.clone();
        draft.new_tab = new_tab;
        let recommendation = head(&text_arg(args, "recommendation"), 500);
        let recommendation = if recommendation.is_empty() {
            "You asked for a tab for this".to_string()
        } else {
            recommendation
        };
        draft.recommendation = json!({"actionId": "open", "text": recommendation});
        draft.grounds = grounds.clone();
        act["posture"] = posture;
        act["grounds"] = grounds.clone().into();
        act["delegation"] = "answer-questions".into();
        act["follow"] = json!({"until": until});
        draft.act = act;
        let reason =
            "opening a tab is the user's act — the proposal is in their inbox (ADR-0127 §4 item 7)";
        let extra =
            json!({"argsDigest": digest, "grounds": grounds, "argSummary": raw_act["summary"]});
        self.carded(verb, None, draft, reason, extra).0
    }
}
