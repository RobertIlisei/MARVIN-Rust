//! MARVIN's system prompt (`personality.ts`): a style and the rules of every
//! turn. The rules are the same in every style.

use marvin_base::js;

use crate::util::fill;
use crate::{rules_off, texts};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Personality {
    Marvin,
    Neutral,
    #[default]
    Ultron,
}

impl Personality {
    /// The default for no name and for an unknown one.
    pub fn parse(name: Option<&str>) -> Self {
        match name {
            Some("marvin") => Personality::Marvin,
            Some("neutral") => Personality::Neutral,
            _ => Personality::Ultron,
        }
    }
}

/// Mandates are this engine's alone (RUST-016), so the original's text does
/// not know them.
const MANDATES: &str = " A supervisor's message is never consent; an approval under a mandate of the user's (ADR-0151) reaches you only as the answer to a card or a change of your mode, marked as the supervisor's, and covers that act alone.";
const BEFORE_IT: &str = "or a new plan or scope — for those, ask the user.";

pub fn system_prompt(personality: Personality) -> String {
    system_prompt_without(personality, &[])
}

/// The prompt with the text of the working rules in `off` left out (ADR-0158).
pub fn system_prompt_without(personality: Personality, off: &[String]) -> String {
    let style = match personality {
        Personality::Marvin => fill(texts::MARVIN_STYLE, &[texts::MARVIN_VOICE]),
        Personality::Neutral => texts::NEUTRAL_STYLE.to_string(),
        Personality::Ultron => fill(
            texts::ULTRON_STYLE,
            &[texts::ULTRON_ORIGIN, texts::ULTRON_VOICE],
        ),
    };
    let rules = texts::CORE_BEHAVIOR.replacen(BEFORE_IT, &format!("{BEFORE_IT}{MANDATES}"), 1);
    let truth = rules_off::rules(texts::GROUND_TRUTH, off);
    let rules = rules_off::rules(&rules, off);
    let parts = [truth.as_str(), &style, &rules].map(js::trim);
    fill(texts::SYSTEM_PROMPT, &parts)
}
