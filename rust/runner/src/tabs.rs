//! The other tabs, for the notice of a resolved backlog item.

use std::sync::Weak;

use marvin_notes::backlog::notify::{OpenSession, Tabs};
use marvin_sessions::meta;
use marvin_turns::engine::Engine;

pub struct EngineTabs(pub Weak<Engine>);

impl Tabs for EngineTabs {
    fn open_sessions(&self, project_id: &str) -> Vec<OpenSession> {
        let Some(engine) = self.0.upgrade() else {
            return Vec::new();
        };
        meta::list_session_metas(&engine.data, project_id)
            .unwrap_or_default()
            .iter()
            .filter(|m| {
                m.get("closedAt")
                    .is_none_or(|v| v.is_null() || v == "" || v == 0)
            })
            .filter_map(|m| {
                let tree = m.get("tree").filter(|t| t["mode"] == "worktree");
                let text = |key: &str| tree.and_then(|t| t[key].as_str()).map(str::to_string);
                Some(OpenSession {
                    marvin_session_id: m.get("marvinSessionId")?.as_str()?.to_string(),
                    branch: text("branch"),
                    base: text("base"),
                })
            })
            .collect()
    }

    /// Not the user's words: another tab's turn wrote them. Noted before the
    /// turn has them, for it may end without reading them.
    fn inject(&self, _project_id: &str, session_id: &str, text: &str) -> bool {
        self.0
            .upgrade()
            .and_then(|e| e.turns.get(session_id))
            .is_some_and(|turn| {
                if turn.ended() {
                    return false;
                }
                turn.note_external(text);
                turn.inject(text)
            })
    }

    /// Marked in the same way.
    fn enqueue(&self, project_id: &str, session_id: &str, text: &str) -> bool {
        self.0.upgrade().is_some_and(|e| {
            e.pending
                .enqueue_from(
                    project_id,
                    session_id,
                    text,
                    marvin_base::js::now_ms(),
                    false,
                    true,
                )
                .is_ok()
        })
    }
}
