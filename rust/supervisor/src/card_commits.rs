//! The commits a card about branches was made on, compared at the click
//! (ADR-0109). Work that came later was not on the card, so nothing is done
//! with it: the card is made anew and the user is asked again.

use marvin_trees::seen::{Purpose, Seen};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::{MAX_RECOMMENDATION_CHARS, build_raw_act};
use crate::perform::{Failed, failed_as};
use crate::util::{ellipsis, str_of};

fn slugs_of(act: &Value) -> Vec<String> {
    let all = act["slugs"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str).map(str::to_string).collect()
}

/// What is not as the card has it.
fn changes(card: Option<&Seen>, now: &Seen) -> Vec<String> {
    match card {
        Some(card) => card.changes(now),
        None => vec!["the card did not say which commits it is about".into()],
    }
}

impl Supervisor {
    /// The branches the act of a card is about, as they stand now; nothing for
    /// an act that merges and discards none.
    pub(crate) async fn seen_for(
        &self,
        work_dir: &str,
        act: &Value,
    ) -> Result<Option<Seen>, String> {
        let trees = &self.followups.trees;
        let (slugs, purpose) = match (str_of(act, "type"), str_of(act, "op")) {
            ("worktrees", "merge-all") => (None, Purpose::Integrate),
            ("worktrees", "drop") => (Some(slugs_of(act)), Purpose::Discard),
            ("worktrees", _) => (Some(slugs_of(act)), Purpose::Integrate),
            ("close", _) => {
                let purpose = match str_of(act, "worktree") {
                    "merge" => Purpose::Integrate,
                    "discard" => Purpose::Discard,
                    _ => return Ok(None),
                };
                let found = trees.find_session_worktree(work_dir, str_of(act, "sessionId"));
                let slug = found.and_then(|w| w.get("slug")?.as_str().map(str::to_string));
                (Some(slug.into_iter().collect()), purpose)
            }
            _ => return Ok(None),
        };
        let seen = trees.seen(work_dir, slugs.as_deref(), purpose).await?;
        Ok(Some(seen))
    }

    /// What the card shows, if it is so still.
    pub(crate) async fn as_on_card(
        &self,
        work_dir: &str,
        act: &Value,
        card: Option<Seen>,
    ) -> Result<Option<Seen>, Failed> {
        let now = self.seen_for(work_dir, act).await.map_err(|why| {
            let why = format!(
                "git did not say how the branches stand: {why}. Nothing was done; try again."
            );
            failed_as(409, "git", why)
        })?;
        let Some(now) = now else { return Ok(None) };
        let changes = changes(card.as_ref(), &now);
        if changes.is_empty() {
            return Ok(card);
        }
        let why = format!(
            "It changed since the card was made: {}. Nothing was done. The card now shows how it stands.",
            changes.join("; ")
        );
        Err(failed_as(409, "changed", why))
    }

    /// After a click that did nothing, or not all of it: the card shows what a
    /// second click would do now.
    pub(crate) async fn renew_card(&self, project: &str, item: &Value) {
        let Some(work_dir) = self.work_dir(project) else {
            return;
        };
        let act = &item["act"];
        let Ok(Some(now)) = self.seen_for(&work_dir, act).await else {
            return;
        };
        let changes = changes(Seen::read(&act["seen"]).as_ref(), &now);
        if changes.is_empty() {
            return;
        }
        let slugs = slugs_of(act);
        let some = (act["op"] != "merge-all").then_some(slugs.as_slice());
        let preview = if item["preview"].is_null() {
            Value::Null
        } else {
            self.integration_preview(&work_dir, some).await
        };
        self.revise(project, str_of(item, "id"), "updated", |item| {
            item["act"]["seen"] = now.value();
            let mut input = item["rawAct"]["input"].take();
            input["seen"] = now.value();
            item["rawAct"] = build_raw_act(str_of(&item["rawAct"], "toolName"), &input);
            item["preview"] = preview;
            // Its own words, without what an earlier change put before them.
            let words = match &item["act"]["words"] {
                Value::Null => item["recommendation"]["text"].clone(),
                words => words.clone(),
            };
            let own = words.as_str().unwrap_or_default();
            let text = format!("Changed: {}. {own}", changes.join("; "));
            item["recommendation"]["text"] = ellipsis(&text, MAX_RECOMMENDATION_CHARS).into();
            item["act"]["words"] = words;
        });
    }

    /// Whether git would merge the branches, for the card that asks.
    pub(crate) async fn integration_preview(
        &self,
        work_dir: &str,
        slugs: Option<&[String]>,
    ) -> Value {
        let trees = &self.followups.trees;
        let Ok(p) = trees.preview_integration(work_dir, slugs, false).await else {
            return Value::Null;
        };
        let rows = p["rows"].as_array().cloned().unwrap_or_default();
        if p["previewAvailable"] != true || rows.is_empty() {
            return Value::Null;
        }
        let any = |v: &str| rows.iter().any(|r| r["verdict"] == v);
        let number = |r: &Value, key: &str| r[key].as_i64().unwrap_or(0);
        let behind = rows
            .iter()
            .map(|r| number(r, "behind"))
            .max()
            .unwrap_or(0)
            .max(0);
        let verdict = if any("conflict") {
            "conflict"
        } else if any("unknown") {
            "unknown"
        } else if behind > 0 {
            "behind"
        } else {
            "clean"
        };
        let mut files: Vec<&Value> = Vec::new();
        for f in rows
            .iter()
            .flat_map(|r| r["conflicts"].as_array().into_iter().flatten())
        {
            if !files.contains(&f) {
                files.push(f);
            }
        }
        let mut out = json!({"kind": "merge-tree", "verdict": verdict});
        if behind > 0 {
            out["behind"] = behind.into();
        }
        out["added"] = rows.iter().map(|r| number(r, "added")).sum::<i64>().into();
        out["removed"] = rows
            .iter()
            .map(|r| number(r, "removed"))
            .sum::<i64>()
            .into();
        let notes = rows.iter().filter_map(|r| r["mergeNote"].as_str());
        let notes: Vec<&str> = notes.collect();
        if !notes.is_empty() {
            out["mergeNote"] = notes.join(" ").into();
        }
        out["conflictFiles"] = files.into_iter().cloned().collect();
        // Branch by branch: two may change the same file.
        let brings = |r: &Value| json!({"branch": r["branch"], "commits": r["commits"], "filesChanged": r["filesChanged"]});
        out["branches"] = rows.iter().map(brings).collect();
        out
    }
}
