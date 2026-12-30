//! `mark_ready` and `resolve_item`: the supervisor's part in the backlog pull
//! (ADR-0139). It says which items may go to a tab; code picks and starts.

use serde_json::{Value, json};

use super::{Verbs, trimmed_arg};
use crate::pull::SUPERVISOR;
use crate::util::str_of;

/// Not in the original's list (RUST-016).
pub(crate) fn tools() -> [Value; 2] {
    let words = |what: &str| json!({"type": "array", "maxItems": 10, "items": {"type": "string", "minLength": 1, "maxLength": 80}, "description": what});
    [
        json!({
            "name": "mark_ready",
            "description": "Mark a backlog item ready for the pull, or take the mark back with `ready: false`. Under the user's policy the runtime starts one tab for the highest-ranked ready item when a place is free; you never pick or start one. The item needs a brief (why, where as file:line, evidence, how to verify, out of scope, or a line `Brief: <committed file>`), a release, nothing it waits on, the size of one tab, and no path that is the user's. What is missing is refused with the reason. Cite grounds for why it should be done now. After two tabs for one item only the user marks it again: read why they ended first.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "minLength": 1, "maxLength": 100, "description": "The item's slug."},
                    "ready": {"type": "boolean"},
                    "reason": {"type": "string", "minLength": 1, "maxLength": 200},
                    "grounds": {"type": "array", "maxItems": 10, "items": {"type": "object", "properties": {"kind": {"type": "string"}, "ref": {"type": "string"}}, "required": ["kind", "ref"]}},
                    "needs": words("Shared resources it uses, by the names the policy limits."),
                    "tags": words("What the policy excludes or holds by name."),
                },
                "required": ["id", "reason"],
                "$schema": "http://json-schema.org/draft-07/schema#",
            },
        }),
        json!({
            "name": "resolve_item",
            "description": "Close an item that a pulled tab worked on, with the commit that finished it. The commit must be on the main checkout's branch and newer than the claim. Items close by themselves when a commit carries `Fixes-Backlog: <slug>`; use this when the merged work lacks that line and you checked that it does what the item asks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": {"type": "string", "minLength": 1, "maxLength": 100},
                    "commit": {"type": "string", "minLength": 7, "maxLength": 64},
                },
                "required": ["id", "commit"],
                "$schema": "http://json-schema.org/draft-07/schema#",
            },
        }),
    ]
}

impl Verbs {
    fn pull_act(&self, verb: &str, slug: &str, done: Result<String, (&str, String)>) -> String {
        let (decision, code, reason) = match &done {
            Ok(said) => ("act", "pull-policy", said.clone()),
            Err((code, why)) => ("refuse", *code, why.clone()),
        };
        self.note(
            verb,
            None,
            decision,
            code,
            &reason,
            json!({"argSummary": slug}),
        );
        match done {
            Ok(said) => format!("{said}."),
            Err((_, why)) => format!("Refused: {why}."),
        }
    }

    pub(super) fn mark_ready(&self, args: &Value) -> String {
        let verb = "mark_ready";
        let slug = trimmed_arg(args, "id");
        let reason = trimmed_arg(args, "reason");
        let (project, work_dir) = (&self.cx.project, &self.cx.work_dir);
        let refuse = |code, why: String| self.pull_act(verb, &slug, Err((code, why)));
        if let Some(hold) = self.act_hold() {
            return refuse(hold.code, hold.reason.into());
        }
        if args["ready"] == false {
            return match self
                .supervisor
                .unmark(project, work_dir, SUPERVISOR, &slug, &reason)
            {
                Ok(true) => format!("\"{slug}\" is not ready any more."),
                Ok(false) => refuse("no-mark", format!("\"{slug}\" is not marked ready")),
                Err(why) => refuse("pulls", why),
            };
        }
        let grounds = self.grounds(args, None);
        let known = |g: &Value| str_of(g, "provenance") != "unresolved";
        if grounds.is_empty() || !grounds.iter().all(known) {
            return refuse(
                "ungrounded",
                "a mark needs grounds that can be found: the charter, a record, a committed file, or the user's message".into(),
            );
        }
        let words = |key: &str| -> Vec<String> {
            args[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|w| w.as_str().map(str::to_string))
                .collect()
        };
        let marked = self.supervisor.mark_ready(
            project,
            work_dir,
            SUPERVISOR,
            &slug,
            words("needs"),
            words("tags"),
            &reason,
            &grounds.into(),
        );
        match marked {
            // The mark has its own line, with the grounds.
            Ok(_) => format!(
                "Marked `{slug}` ready. The runtime starts a tab for it when the policy allows; you start none."
            ),
            Err((code, why)) => refuse(code, why),
        }
    }

    pub(super) fn resolve_item(&self, args: &Value) -> String {
        let slug = trimmed_arg(args, "id");
        let commit = trimmed_arg(args, "commit");
        let done = match self.act_hold() {
            Some(hold) => Err((hold.code, hold.reason.to_string())),
            None => self
                .supervisor
                .resolve_pulled(&self.cx.work_dir, &slug, &commit)
                .map(|()| format!("Closed `{slug}` with the commit {commit}")),
        };
        self.pull_act("resolve_item", &slug, done)
    }
}
