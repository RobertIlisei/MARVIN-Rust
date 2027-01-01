//! `marvin-followups` as the runner holds it: what a turn arms its follow-ups
//! through, and the counts that outlive it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use marvin_claude::McpServer;
use marvin_followups::Followups;
use marvin_followups::control::{ControlCtx, OnChainCap};
use marvin_followups::graph_usage::Counts;
use marvin_followups::own_consequence::Close;
use marvin_hooks::{OWN_CONSEQUENCE_MAX_BLOCKS, OwnConsequence, ParkedItem};
use marvin_notes::backlog::list_backlog;
use marvin_runner::parts::{After, Closing, FollowUp, GraphCounts};
use marvin_turns::host::{BoxFuture, RunInput};
use serde_json::Value;

/// How long after a close the corrective turn starts.
const RECONCILE_SECONDS: i64 = 60;
/// What that turn is for, as the user reads it when it is refused.
const LEFT_OPEN: &str = "go through what the last turn left open";

pub struct Arms(pub Arc<Followups>);

struct Armed {
    followups: Arc<Followups>,
    ctx: ControlCtx,
    turn: String,
    tree: Option<Value>,
}

impl After for Arms {
    fn turn(&self, input: &RunInput, capped: OnChainCap) -> Option<Arc<dyn FollowUp>> {
        if input.project_id.is_empty() || input.marvin_session_id.is_empty() {
            return None;
        }
        let (followups, live) = (self.0.clone(), input.turn.clone());
        let marks = move || {
            followups
                .engine()
                .map(|e| e.follow_up_marks(&live.project, &live.session, &live.turn))
                .unwrap_or_default()
        };
        Some(Arc::new(Armed {
            followups: self.0.clone(),
            ctx: ControlCtx::of(input, Some(capped), Some(Arc::new(marks))),
            turn: input.turn_id.clone(),
            tree: input.session_tree.clone(),
        }))
    }

    fn graph_calls(&self, project: &str, session: &str) -> u64 {
        self.0
            .graph_usage
            .session(project, session)
            .and_then(|usage| usage["graphCalls"].as_u64())
            .unwrap_or(0)
    }

    fn count_live(
        &self,
        project: &str,
        session: &str,
        read: Box<dyn Fn() -> GraphCounts + Send + Sync>,
    ) {
        self.0
            .graph_usage
            .register_live(project, session, Arc::new(move || counts(read())));
    }

    fn fold_turn(&self, project: &str, session: &str, turn: GraphCounts) {
        self.0.graph_usage.fold_turn(project, session, counts(turn));
    }
}

fn counts(c: GraphCounts) -> Counts {
    Counts {
        graph_calls: c.graph_calls,
        file_reads: c.file_reads,
        bash_reads: c.bash_reads,
    }
}

impl FollowUp for Armed {
    fn server(&self, skills: Option<&Path>) -> Option<McpServer> {
        let ctx = ControlCtx {
            skills: skills.map(|dir| dir.display().to_string()),
            ..self.ctx.clone()
        };
        Some(self.followups.control().server(ctx))
    }

    fn check_back(&self, closing: &Closing) {
        self.followups.arm_check_back(
            &self.ctx,
            &self.turn,
            &closing.final_text,
            closing.armed_wakeup,
            closing.armed_job,
        );
    }

    fn reconcile(&self, reason: &str, prompt: &str) -> Result<String, String> {
        let request = self.ctx.request(RECONCILE_SECONDS, reason, prompt);
        match self.followups.wakeups.schedule(&request) {
            Ok(record) => Ok(record.text("id").unwrap_or_default().to_string()),
            Err(refusal) => {
                self.ctx.told_of(&refusal, false, LEFT_OPEN);
                Err(refusal.error)
            }
        }
    }

    fn own_consequences<'a>(&'a self, closing: &'a Closing) -> BoxFuture<'a, Vec<OwnConsequence>> {
        Box::pin(async move {
            let session = &self.ctx.marvin_session_id;
            let cwd = &self.ctx.cwd;
            let work_dir = self.ctx.work_dir.clone().unwrap_or_else(|| cwd.clone());
            let parked: Vec<ParkedItem> = list_backlog(&PathBuf::from(&work_dir), None)
                .into_iter()
                .filter(|i| i.filed_by(session) && i.proposed.is_empty())
                .map(|i| ParkedItem {
                    id: i.id,
                    title: i.title,
                    body: i.body,
                })
                .collect();
            if parked.is_empty() {
                return Vec::new();
            }
            let tree = self.tree.as_ref().filter(|t| t["mode"] == "worktree");
            let (files, branch) = if let Some(tree) = tree {
                let text = |key: &str| tree[key].as_str().unwrap_or_default();
                let own = self
                    .followups
                    .trees
                    .session_own_changes(text("path"), text("base"), text("baseRef"))
                    .await;
                (own.files, own.branch)
            } else {
                let below = format!("{cwd}/");
                let files = closing
                    .edited_paths
                    .iter()
                    .map(|p| p.strip_prefix(&below).unwrap_or(p).to_string())
                    .collect();
                (files, String::new())
            };
            let branch = Some(branch.as_str()).filter(|b| !b.is_empty());
            let own = marvin_hooks::own_change_consequences(&parked, &files, branch);
            self.followups.own_blocks.settle(
                &self.followups.data,
                &Close {
                    work_dir: &work_dir,
                    project: &self.ctx.project_id,
                    session,
                    final_text: &closing.final_text,
                    own: &own,
                    max_blocks: OWN_CONSEQUENCE_MAX_BLOCKS,
                },
            )
        })
    }
}
