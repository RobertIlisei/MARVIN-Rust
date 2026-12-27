//! MARVIN's system prompt (`personality.ts`): a style and the rules of every
//! turn. The rules are the same in every style.

use marvin_base::js;

use crate::texts;
use crate::util::fill;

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

pub fn system_prompt(personality: Personality) -> String {
    let style = match personality {
        Personality::Marvin => fill(texts::MARVIN_STYLE, &[texts::MARVIN_VOICE]),
        Personality::Neutral => texts::NEUTRAL_STYLE.to_string(),
        Personality::Ultron => fill(
            texts::ULTRON_STYLE,
            &[texts::ULTRON_ORIGIN, texts::ULTRON_VOICE],
        ),
    };
    let parts = [texts::GROUND_TRUTH, &style, texts::CORE_BEHAVIOR].map(js::trim);
    fill(texts::SYSTEM_PROMPT, &parts)
}
