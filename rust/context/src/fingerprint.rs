//! The blocks about what a project is made of (`fingerprint.ts`). The tags come
//! from `marvin-settings`.

use marvin_base::js;
use marvin_files::links::LinkGuard;
use marvin_settings::fingerprint::{Fingerprint, detect_with};

use crate::health::walk;
use crate::texts;
use crate::util::{fill, join};

const SKIP: [&str; 15] = [
    "node_modules",
    ".git",
    ".next",
    ".turbo",
    "dist",
    "build",
    "target",
    "out",
    "venv",
    ".venv",
    "__pycache__",
    "coverage",
    ".cache",
    "graphify-out",
    "vendor",
];

/// The fingerprint block and the skill audit block; empty when there is nothing
/// to say.
pub(crate) fn blocks(root: &str, guard: &LinkGuard) -> (String, String) {
    let none = (String::new(), String::new());
    let Ok(found) = detect_with(std::path::Path::new(root), guard) else {
        return none;
    };
    if found.tags.is_empty() || walk(root, &SKIP).files < 4 {
        return none;
    }
    let audit = if std::fs::metadata(join(root, ".marvin/skills.md")).is_ok() {
        String::new()
    } else {
        texts::SKILL_AUDIT_BLOCK.to_string()
    };
    (fingerprint_block(&found), audit)
}

fn fingerprint_block(found: &Fingerprint) -> String {
    let mut groups: Vec<(&str, Vec<&str>)> = found
        .by_namespace
        .iter()
        .map(|(name, tags)| {
            let tags = tags.as_array().map(Vec::as_slice).unwrap_or_default();
            let skip = name.len() + 1;
            let short = tags
                .iter()
                .filter_map(|t| t.as_str())
                .map(|t| t.get(skip..).unwrap_or_default())
                .collect();
            (name.as_str(), short)
        })
        .collect();
    // The original sorts the entries as text: the name, a comma, the tags.
    groups.sort_by(|a, b| js::cmp_utf16(&format!("{},", a.0), &format!("{},", b.0)));
    let lines: Vec<String> = groups
        .iter()
        .map(|(name, tags)| fill(texts::FINGERPRINT_GROUP, &[name, &tags.join(", ")]))
        .collect();
    fill(texts::FINGERPRINT_BLOCK, &[&lines.join("\n")])
}
