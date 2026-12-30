//! ADR-0156 rule 5: what a rule would have done in the sessions of the last
//! days. It reads transcripts and writes nothing.

use std::collections::{HashMap, HashSet};
use std::io;
use std::time::{Duration, Instant};

use marvin_practice::{RuleCtx, matches};
use marvin_sessions::listing::list_sessions;
use marvin_sessions::secrets::redact_secrets;
use marvin_settings::brief::normalise_skill_name;
use serde_json::{Value, json};

use crate::extract::{self, Session, Staged};
use crate::run::MAX_TRANSCRIPT_BYTES;
use crate::{Store, text};

pub const TRY_DAYS: i64 = 30;
const TRY_FOR: Duration = Duration::from_secs(10);
const EXAMPLES: usize = 5;
const EXAMPLE_UNITS: usize = 160;
const DAY_MS: i64 = 86_400_000;
/// Reviews hold until the next commit; any other skill for the session.
const REVIEWS: [&str; 2] = ["pr-review", "security-audit"];

struct Hit {
    at: String,
    tool: String,
    what: String,
}

/// One hit for each turn in which the rule would have spoken.
fn replay(
    s: &Session,
    trigger: &Value,
    areas: Option<&std::sync::Arc<marvin_graph::areas::Areas>>,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut staged = Staged::default();
    // The turn a skill last ran in.
    let mut ran: HashMap<String, usize> = HashMap::new();
    for turn in &s.turns {
        let (mut reads, mut graph) = (0.0, 0.0);
        let mut edited: HashSet<&str> = HashSet::new();
        let mut spoke = false;
        for call in extract::own(turn) {
            let command = if call.name == "Bash" {
                extract::str_input(call, "command")
            } else {
                ""
            };
            let path = extract::str_input(call, "file_path");
            let files = || staged.taken(command);
            let ctx = RuleCtx {
                project_id: "",
                tool_name: &call.name,
                input: &call.input,
                counters: [
                    ("sourceFilesRead", reads),
                    ("graphCallCount", graph),
                    ("novelFilesSinceGraph", 0.0),
                    ("editedFiles", edited.len() as f64),
                ],
                has_skill_run: &|skill| ran.contains_key(&normalise_skill_name(skill)),
                boundary_hit: &|| {
                    files().is_some_and(|f| {
                        f.iter()
                            .any(|p| marvin_hooks::matching_boundary(p).is_some())
                    })
                },
                commit_files: &files,
                areas: &|| areas.cloned(),
                measure: false,
            };
            if !spoke && matches(trigger, &ctx) {
                spoke = true;
                let what = if command.is_empty() { path } else { command };
                let what = redact_secrets(what).replace('\n', " ");
                hits.push(Hit {
                    at: turn.started_at.clone(),
                    tool: call.name.clone(),
                    what: marvin_base::js::slice_to(&what, EXAMPLE_UNITS),
                });
            }
            match call.name.as_str() {
                "Skill" => {
                    let name = normalise_skill_name(extract::str_input(call, "skill"));
                    ran.insert(name, turn.index);
                }
                "Edit" | "Write" if !call.is_error => {
                    edited.insert(path);
                    staged.edit(path, s.cwd.as_deref());
                }
                "Bash" => {
                    if !call.is_error && staged.taken(command).is_some() {
                        ran.retain(|name, at| {
                            *at == turn.index || !REVIEWS.contains(&name.as_str())
                        });
                    }
                    staged.ran(command, call.is_error);
                }
                name if marvin_practice::asks_the_graph(name) => graph += 1.0,
                _ => {}
            }
            if extract::is_source_read(call, s.cwd.as_deref()) {
                reads += 1.0;
            }
        }
    }
    hits
}

impl Store {
    /// `rule` carries the trigger; `go_on` says whether anybody still waits.
    pub fn try_rule(
        &self,
        project_id: &str,
        rule: &Value,
        now_ms: i64,
        go_on: &dyn Fn() -> bool,
    ) -> io::Result<Value> {
        let trigger = &rule["trigger"];
        let started = Instant::now();
        let go_on = || started.elapsed() < TRY_FOR && go_on();
        let areas = marvin_base::json::truthy(trigger.get("planShape"))
            .then(|| self.areas(project_id))
            .flatten();
        let since = now_ms - TRY_DAYS * DAY_MS;
        let mut files = list_sessions(&self.data, project_id)
            .map_err(|_| io::Error::other("the sessions cannot be listed"))?;
        files.retain(|f| f.mtime_ms >= since);
        let in_window = files.len();
        let (mut read, mut fired, mut sessions) = (0usize, 0usize, 0usize);
        let mut complete = true;
        let mut examples = Vec::new();
        if trigger.is_object() {
            for file in files {
                let path = self.data.session_file(project_id, &file.session_id);
                let Some(path) = path.filter(|_| file.bytes <= MAX_TRANSCRIPT_BYTES) else {
                    complete = false;
                    continue;
                };
                if !go_on() {
                    complete = false;
                    break;
                }
                let session = match extract::read_session_while(&file.session_id, &path, &go_on) {
                    Ok(Some((session, _))) => session,
                    Ok(None) => {
                        complete = false;
                        break;
                    }
                    Err(_) => {
                        complete = false;
                        continue;
                    }
                };
                read += 1;
                let hits = replay(&session, trigger, areas.as_ref());
                fired += hits.len();
                sessions += usize::from(!hits.is_empty());
                for hit in hits {
                    if examples.len() < EXAMPLES {
                        examples.push(json!({
                            "sessionId": file.session_id, "at": hit.at,
                            "tool": hit.tool, "what": hit.what,
                        }));
                    }
                }
            }
        }
        Ok(json!({
            "days": TRY_DAYS,
            // Advice has no moment, so there is nothing to count.
            "watched": trigger.is_object(),
            "fired": fired,
            "sessions": sessions,
            "read": read,
            "inWindow": in_window,
            "complete": complete,
            // The files of a commit are known only as far as commands name them.
            "estimate": !trigger["paths"].is_null()
                || marvin_base::json::truthy(trigger.get("boundaryPaths")),
            "examples": examples,
        }))
    }

    /// The rule a finding would become, for a try.
    pub fn rule_of_finding(&self, project_id: &str, finding_id: &str) -> Option<Value> {
        let ledger = self.ledger(project_id);
        let f = ledger["findings"].get(finding_id)?;
        let template = &crate::texts::get().templates[text(f, "kind")];
        template.is_object().then(|| template.clone())
    }
}
