//! The user's switch for another program that answers cards (ADR-0151, step
//! 3.6). It is a mandate of its own kind: given on a card by the user's own
//! hand, for one category of cards, a number a day, until a time. The same
//! rule reads each card, so what no mandate covers it does not cover either.
//! The engine cannot tell one program from another; the name is the user's.

use marvin_claude::PermissionResult;
use marvin_turns::answer::{AnsweredBy, Decision, Hand};
use serde_json::json;

use crate::Supervisor;
use crate::inbox::raw_act;
use crate::mandate::Raw;
use crate::ordinary::{Tree, Why, why};
use crate::util::lock;

impl Supervisor {
    /// Allows a card, as it stands, for a request that is not the user's. False:
    /// there is no such card any more.
    pub fn allow_for_program(&self, turn: &str, tool_use: &str) -> Result<bool, Why> {
        let _held = lock(&self.mandate_file);
        let gone = || why("card", "gone", "no such card is open");
        let engine = self.engine().ok_or_else(gone)?;
        let owner = engine.turns.by_turn_id(turn).ok_or_else(gone)?;
        let (Some((tool, rule)), Some(input)) = (
            engine.confirms.raised(turn, tool_use),
            engine.confirms.original_input(turn, tool_use),
        ) else {
            return Err(gone());
        };
        let (project, session) = (&owner.project, &owner.session);
        if self.is_supervisor_session(session) {
            return Err(why(
                "tab",
                "the supervisor's",
                "this card is the supervisor's own",
            ));
        }
        let (cwd, mode) = self.tree_of_turn(&engine, turn);
        let raw = Raw::Card {
            rule,
            tool: &tool,
            input: &input,
            tree: Tree {
                cwd: &cwd,
                mode: mode.as_deref(),
            },
        };
        let switch = self
            .standing_program(project, raw.classify()?)
            .map_err(|text| why("none", "no switch", text))?;
        let id = uuid::Uuid::new_v4().to_string();
        let foreign = engine.confirms.from_foreign_server(turn, tool_use);
        let shown = raw_act(&tool, &input, foreign);
        let mut line = json!({"id": id, "verb": "confirm", "by": "external", "tab": session,
            "wakeId": null, "turnId": turn, "toolUseId": tool_use, "argSummary": shown["summary"],
            "rawAct": shown, "grounds": [], "reasonCode": "program",
            "mandateId": switch.id, "category": switch.category.as_str(),
            "reason": "about to: another program allows this card under your switch"});
        self.begin_held(project, &switch, &line)?;
        let decision = Decision {
            turn,
            tool_use,
            allow: true,
            by: AnsweredBy::Request(Hand::External),
            ledger_id: Some(&id),
            mandate: Some(&switch.id),
            ..Decision::default()
        };
        let allow = PermissionResult::Allow {
            updated_input: Some(input),
            updated_permissions: None,
        };
        let done = engine.decide(decision, allow);
        line["kind"] = PROGRAM.into();
        line["decision"] = if done { "act" } else { "refuse" }.into();
        line["reason"] = if done {
            "another program allowed this card under your switch"
        } else {
            "the card was answered a moment ago"
        }
        .into();
        self.followups.ledger.append(project, &line);
        Ok(done)
    }
}

/// The ledger's lines of another program: none of the supervisor's acts.
pub const PROGRAM: &str = "program";
