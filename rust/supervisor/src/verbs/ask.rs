//! `mandate`: the supervisor asks the user for a mandate, or gives one back
//! (ADR-0151, decision 3). Asking raises a card and allows nothing.

use marvin_base::js;
use serde_json::{Value, json};

use super::{Verbs, head, trimmed_arg};
use crate::mandate::{Category, MAX_DAYS, MAX_PER_DAY, RULES};
use crate::util::str_of;

/// Not in the original's list (RUST-016).
pub(crate) fn tool() -> Value {
    let categories = Category::ALL.map(Category::as_str);
    json!({
        "name": "mandate",
        "description": "Ask the user for a mandate, or give one back. A mandate lets you approve one category of acts by yourself, under conditions, until a time; a wake packet lists those you have. `propose` only raises a card that says in the engine's words what it would allow: nothing is allowed before the user clicks it, and no text is that click. A category starts in `shadow`, where it only records what it would have done; ask for `on` when the comparison supports it. One open request per category; one the user dismissed is not asked again for a week. `give-back` ends one at once: do it when you no longer need it or it led to a wrong act.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": ["propose", "give-back"]},
                "id": {"type": "string", "description": "For `give-back`: the mandate's id."},
                "category": {"type": "string", "enum": categories},
                "mode": {"type": "string", "enum": ["shadow", "on"]},
                "tabs": {"type": "string", "enum": ["opened", "watched"], "description": "Only the tabs you opened, or every tab you watch. Not for `open`."},
                "perDay": {"type": "integer", "minimum": 1, "maximum": MAX_PER_DAY},
                "rules": {"type": "array", "items": {"type": "string", "enum": RULES}, "description": "For `confirms` only."},
                "days": {"type": "integer", "minimum": 1, "maximum": MAX_DAYS, "description": "How long it would count."},
                "reason": {"type": "string", "description": "Why you ask, in a sentence or two; the card shows it as your words."},
            },
            "required": ["action"],
            "$schema": "http://json-schema.org/draft-07/schema#",
        },
    })
}

impl Verbs {
    pub(super) fn mandate(&self, args: &Value) -> String {
        let project = &self.cx.project;
        let s = &self.supervisor;
        let action = str_of(args, "action");
        let what = trimmed_arg(
            args,
            if action == "propose" {
                "category"
            } else {
                "id"
            },
        );
        let line = |decision: &str, code: &str, reason: &str| {
            let extra = json!({"argSummary": format!("{action} {}", head(&what, 80))});
            self.note("mandate", None, decision, code, reason, extra)
        };
        // Giving one back is never held up.
        if action == "propose"
            && let Some(hold) = self.act_hold().filter(|h| h.code != "message-hold")
        {
            return line("refuse", hold.code, hold.reason);
        }
        match action {
            "give-back" => match s.give_back(project, &what) {
                Ok(label) => {
                    line("act", "mandate-back", &format!("gave back \"{label}\""));
                    format!("Given back: \"{label}\" is the user's again.")
                }
                Err(why) => line("refuse", "mandate-refused", &why),
            },
            "propose" => {
                let days = args["days"]
                    .as_i64()
                    .unwrap_or_default()
                    .clamp(0, MAX_DAYS + 1);
                let mut wanted = args.clone();
                // Only the user ticks this.
                if let Some(wanted) = wanted.as_object_mut() {
                    wanted.shift_remove("ownWords");
                }
                wanted["expiresAt"] = js::iso(s.now_ms() + days * 24 * 60 * 60_000).into();
                let why = head(&trimmed_arg(args, "reason"), 500);
                match s.ask_for_mandate(project, &wanted, &why) {
                    Ok(item) => {
                        let id = str_of(&item, "id");
                        line("escalate", "human-only", "a mandate is the user's to give");
                        format!(
                            "Asked: the card {id} is in the user's inbox. Until they click it nothing is allowed."
                        )
                    }
                    Err(why) => line("refuse", "mandate-refused", &why),
                }
            }
            _ => line(
                "refuse",
                "mandate-refused",
                "action is `propose` or `give-back`",
            ),
        }
    }
}
