//! The part of `supervisor-touch.ts` the turn core does not hold: whether only
//! the user may answer a card. The marks themselves are the engine's.

use marvin_turns::supervisor::TouchBy;

use crate::Supervisor;

impl Supervisor {
    pub fn mark_turn_touched(&self, project: &str, session: &str, turn: &str, by: TouchBy) {
        if let Some(engine) = self.engine() {
            engine.mark_turn_touched(project, session, turn, by);
        }
    }

    /// Without an engine nothing can be answered, so the card is the user's.
    pub fn is_user_only_confirm(&self, turn: &str, tool_use: &str) -> bool {
        self.engine()
            .is_none_or(|e| e.is_user_only_confirm(turn, tool_use))
    }
}
