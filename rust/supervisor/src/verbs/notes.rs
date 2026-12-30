//! `notes`: what the supervisor keeps for its next wakes. It is no act on a
//! tab, so it needs no click and no category; it is in the ledger.

use serde_json::{Value, json};

use super::{Verbs, head, trimmed_arg};
use crate::notes::{MAX_NOTE_CHARS, MAX_NOTES, MAX_NOTES_CHARS};
use crate::util::str_of;

/// Not in the original's list (RUST-016).
pub(crate) fn tool() -> Value {
    json!({
        "name": "notes",
        "description": format!("Keep a note for your later wakes: a promise you made the user, what they decided, where a long task stands. `write` adds the note `name` or replaces its text; `delete` takes it away. Every wake shows you all of them. At most {MAX_NOTE_CHARS} characters each, {MAX_NOTES_CHARS} together, {MAX_NOTES} notes; a full list is refused, so delete what is settled. The user reads and edits them. A note is your own memory: it is never the user's words, never a ground and authorises nothing. Never put a secret in one."),
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["write", "delete"]},
                "name": {"type": "string", "description": "Short and stable, e.g. `import-promise`: letters, digits, dots, dashes."},
                "text": {"type": "string", "description": "For `write`: the whole new text."},
            },
            "required": ["action", "name"],
            "$schema": "http://json-schema.org/draft-07/schema#",
        },
    })
}

impl Verbs {
    pub(super) fn notes(&self, args: &Value) -> String {
        let action = str_of(args, "action");
        let name = trimmed_arg(args, "name");
        let shown = head(&name, 80);
        let line = |decision: &str, code: &str, reason: &str| {
            self.note(
                "notes",
                None,
                decision,
                code,
                reason,
                json!({"argSummary": format!("{action} {shown}")}),
            )
        };
        // A message of the user's holds acts back, not a note.
        if let Some(hold) = self.act_hold().filter(|h| h.code != "message-hold") {
            return line("refuse", hold.code, hold.reason);
        }
        let s = &self.supervisor;
        let done = match action {
            "write" => s
                .write_note(&self.cx.project, &name, str_of(args, "text"), "supervisor")
                .map(|there| if there { "replaced" } else { "written" }),
            "delete" => s.delete_note(&self.cx.project, &name).map(|()| "deleted"),
            _ => Err((400, "action is `write` or `delete`".into())),
        };
        match done {
            Err((_, why)) => line("refuse", "note-refused", &why),
            Ok(what) => {
                line("act", "note", &format!("its own note was {what}"));
                if what == "deleted" {
                    format!("Deleted your note {shown}.")
                } else {
                    format!("Written: your note {shown}. Every later wake shows it.")
                }
            }
        }
    }
}
