//! What a model can do, as far as its id says it, and the effort levels the
//! provider's own list gave. One table for every place that asks: the window
//! of a session, the effort of a turn, the choices of a menu.
//!
//! The provider's list comes first. The table by family is for a list that has
//! not arrived, and for a program that uses less of a window than the list says.

use std::collections::HashMap;
use std::sync::{LazyLock, PoisonError, RwLock};

/// Lightest first.
pub const EFFORT_LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// The families with a tier of their own, costliest first.
pub const TIERS: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

const LONG: u64 = 1_000_000;
const STANDARD: u64 = 200_000;

/// A Claude model by its id. A version the id does not carry reads as the
/// newest of the family.
#[derive(Clone, Copy)]
struct Claude {
    family: &'static str,
    version: (u32, u32),
}

fn claude(id: &str) -> Option<Claude> {
    let lower = id.to_lowercase();
    let bare = lower.rsplit('/').next()?.strip_prefix("claude-")?;
    let parts: Vec<&str> = bare
        .split(['[', ':', '@'])
        .next()?
        .split(['-', '.'])
        .collect();
    let (at, family) = parts.iter().enumerate().find_map(|(at, part)| {
        let mut families = TIERS.into_iter().chain(["mythos"]);
        Some((at, families.find(|f| f == part)?))
    })?;
    // A date is no version: a version number has one or two digits.
    let numbers = |parts: &[&str]| -> Vec<u32> {
        parts
            .iter()
            .map_while(|p| p.parse().ok().filter(|_| p.len() <= 2))
            .collect()
    };
    // `claude-3-5-sonnet-…` carries its version before the name.
    let mut found = numbers(&parts[..at]);
    if found.is_empty() {
        found = numbers(&parts[at + 1..]);
    }
    let version = match found[..] {
        [] => (u32::MAX, u32::MAX),
        [major] => (major, 0),
        [major, minor, ..] => (major, minor),
    };
    Some(Claude { family, version })
}

impl Claude {
    /// Has the long window without being asked for it, and every effort level.
    fn is_large(self) -> bool {
        self.version
            >= match self.family {
                "opus" => (4, 7),
                "sonnet" => (5, 0),
                "haiku" => (5, 5),
                _ => (0, 0),
            }
    }
}

/// The window of `id` in tokens. `listed` is what the provider's list gives.
pub fn context_window(id: &str, listed: Option<f64>) -> f64 {
    let lower = id.to_lowercase();
    if ["[1m]", "-1m", "1m]"].iter().any(|m| lower.contains(m)) {
        return listed.unwrap_or(LONG as f64);
    }
    match claude(id) {
        // The program runs these at the standard window unless `[1m]` asks for
        // the long one, whatever the model itself can take.
        Some(model) if !model.is_large() => {
            listed.map_or(STANDARD as f64, |w| w.min(STANDARD as f64))
        }
        Some(_) => listed.unwrap_or(LONG as f64),
        None => listed.unwrap_or(STANDARD as f64),
    }
}

/// The levels the provider's list gave, by model id.
static LISTED: LazyLock<RwLock<HashMap<String, Vec<&'static str>>>> =
    LazyLock::new(RwLock::default);

fn without_marker(id: &str) -> &str {
    id.strip_suffix("[1m]").unwrap_or(id)
}

/// Keeps what the provider's list says of a model. No level is no word on it.
pub fn note_efforts(id: &str, levels: Vec<&'static str>) {
    if !levels.is_empty() {
        let mut listed = LISTED.write().unwrap_or_else(PoisonError::into_inner);
        listed.insert(id.to_string(), levels);
    }
}

/// The effort levels `id` can run at, lightest first.
pub fn efforts(id: &str) -> Vec<&'static str> {
    let listed = LISTED.read().unwrap_or_else(PoisonError::into_inner);
    if let Some(levels) = listed.get(without_marker(id)) {
        return levels.clone();
    }
    match claude(id) {
        Some(model) if model.is_large() => EFFORT_LEVELS.to_vec(),
        Some(Claude {
            family: "opus" | "sonnet",
            version: (4, 6),
        }) => vec!["low", "medium", "high", "max"],
        _ => vec!["low", "medium", "high"],
    }
}

/// `level`, or the highest one below it that `id` can run at.
pub fn effort(level: &'static str, id: &str) -> &'static str {
    let levels = efforts(id);
    let at = EFFORT_LEVELS.iter().position(|l| *l == level);
    EFFORT_LEVELS[..=at.unwrap_or(0)]
        .iter()
        .rev()
        .find(|l| levels.contains(l))
        .or(levels.first())
        .copied()
        .unwrap_or(level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_its_family_and_its_version() {
        let read = |id: &str| claude(id).map(|m| (m.family, m.version));
        assert_eq!(read("claude-opus-4-8"), Some(("opus", (4, 8))));
        assert_eq!(read("claude-opus-4-20250514"), Some(("opus", (4, 0))));
        assert_eq!(read("claude-haiku-4-5-20251001"), Some(("haiku", (4, 5))));
        assert_eq!(read("claude-3-5-sonnet-20241022"), Some(("sonnet", (3, 5))));
        assert_eq!(read("anthropic/claude-fable-5.2"), Some(("fable", (5, 2))));
        assert_eq!(read("claude-opus-4-6[1m]"), Some(("opus", (4, 6))));
        assert_eq!(read("claude-opus"), Some(("opus", (u32::MAX, u32::MAX))));
        assert_eq!(read("vendor/opus-clone"), None);
    }

    #[test]
    fn the_list_comes_before_the_table() {
        assert_eq!(
            context_window("claude-opus-5-6", Some(500_000.0)),
            500_000.0
        );
        assert_eq!(context_window("vendor/model", Some(64_000.0)), 64_000.0);
        assert_eq!(context_window("claude-opus-4-6", Some(1e6)), 200_000.0);
        note_efforts("claude-listed-1", vec!["low", "max"]);
        assert_eq!(efforts("claude-listed-1[1m]"), ["low", "max"]);
        assert_eq!(effort("xhigh", "claude-listed-1"), "low");
    }
}
