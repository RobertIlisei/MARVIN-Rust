//! `own-consequence-close.ts` (ADR-0121 addendum): the parked items that name
//! something this branch changed, at a scope-met close.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use marvin_base::js;
use marvin_base::paths::DataDir;
use marvin_hooks::{OwnConsequence, partition_own_consequences};
use marvin_notes::backlog::{UpdateFields, update_backlog_item};
use marvin_sessions::meta::{read_session_meta, update_session_meta};
use serde_json::{Map, Value, json};

use crate::{lock, telemetry};

const NOTE_REASON_MAX: usize = 300;

/// The counts of refusals, kept here too for a tab whose record cannot be
/// written.
#[derive(Default)]
pub struct OwnBlocks {
    memory: Mutex<HashMap<String, HashMap<String, u32>>>,
}

pub struct Close<'a> {
    pub work_dir: &'a str,
    pub project: &'a str,
    pub session: &'a str,
    pub final_text: &'a str,
    pub own: &'a [OwnConsequence],
    pub max_blocks: u32,
}

fn note(work_dir: &str, id: &str, text: String) -> Result<(), String> {
    let fields = UpdateFields {
        note: Some(text),
        ..UpdateFields::default()
    };
    update_backlog_item(Path::new(work_dir), id, &fields, js::now_ms())
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
}

impl OwnBlocks {
    /// Which of the items the tab must still be asked about. What cannot be
    /// recorded stays asked about, never silently passed.
    pub fn settle(&self, data: &DataDir, close: &Close) -> Vec<OwnConsequence> {
        let Close {
            work_dir,
            project,
            session,
            final_text,
            own,
            max_blocks,
        } = *close;
        if own.is_empty() {
            return Vec::new();
        }
        let key = format!("{project}:{session}");
        let mut blocks: HashMap<String, u32> = read_session_meta(data, project, session)
            .ok()
            .flatten()
            .and_then(|m| m.get("ownConsequenceBlocks")?.as_object().cloned())
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k, u32::try_from(v.as_u64()?).ok()?)))
            .collect();
        for (id, n) in lock(&self.memory).get(&key).into_iter().flatten() {
            let held = blocks.entry(id.clone()).or_insert(0);
            *held = (*held).max(*n);
        }

        let part = partition_own_consequences(own, final_text, &blocks, max_blocks);
        let mut ask = part.ask;
        let tab = js::slice_to(session, 8);
        for (item, handover) in part.handed_over {
            let text = format!(
                "handed over to {}: {} (tab {tab}; still provisional, the user decides keep or dismiss)",
                handover.who,
                js::slice_to(&handover.reason, NOTE_REASON_MAX)
            );
            match note(work_dir, &item.id, text) {
                Ok(()) => telemetry(json!({
                    "kind": "own.consequence.handover",
                    "sessionId": session,
                    "item": item.id,
                    "who": handover.who,
                })),
                Err(why) => {
                    telemetry(json!({
                        "kind": "own.consequence.handover.failed",
                        "sessionId": session,
                        "item": item.id,
                        "error": js::slice_to(&why, 160),
                    }));
                    ask.push(item);
                }
            }
        }
        for item in part.bypassed {
            let text = format!(
                "close allowed after {max_blocks} refusals with this item unresolved (tab {tab}); still provisional, for the user to review"
            );
            let _ = note(work_dir, &item.id, text);
            telemetry(json!({
                "kind": "own.consequence.bypass",
                "sessionId": session,
                "item": item.id,
                "blocks": blocks.get(&item.id).copied().unwrap_or(max_blocks),
            }));
        }

        if !ask.is_empty() {
            for item in &ask {
                *blocks.entry(item.id.clone()).or_insert(0) += 1;
            }
            lock(&self.memory).insert(key, blocks.clone());
            for item in &ask {
                telemetry(json!({
                    "kind": "own.consequence.block",
                    "sessionId": session,
                    "item": item.id,
                    "blocks": blocks.get(&item.id),
                }));
            }
            let all: Map<String, Value> = blocks
                .iter()
                .map(|(k, v)| (k.clone(), (*v).into()))
                .collect();
            let _ = update_session_meta(
                data,
                project,
                session,
                &[("ownConsequenceBlocks", Some(Value::Object(all)))],
                js::now_ms(),
            );
        }
        ask
    }
}
