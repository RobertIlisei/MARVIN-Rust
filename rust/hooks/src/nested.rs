//! A subdirectory's instructions, shown once per session when work reaches it
//! (`nested-instructions.ts`).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use marvin_base::js;
use marvin_policy::fs_constants::{IGNORE_DIR_NAMES, MARVIN_DIR};
use serde_json::Value;

use crate::posix;
use crate::texts;
use crate::util::fill;
use marvin_context::instructions::{
    Rule, resolve_instruction_files, resolve_scoped_rules, rule_matches,
};

#[derive(Default)]
struct Session {
    surfaced: HashSet<String>,
    scoped: Option<Arc<Vec<Rule>>>,
}

/// What each session has been shown. One per engine.
#[derive(Default)]
pub struct Nested(Mutex<HashMap<String, Session>>);

impl Nested {
    /// After a compaction the model has lost what it was shown.
    pub fn reset(&self, session_key: &str) {
        let mut sessions = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.remove(session_key);
    }

    /// The text to add after a call on a file, if any.
    pub(crate) fn surface(
        &self,
        session_key: &str,
        cwd: &str,
        tool: &str,
        input: &Value,
    ) -> Option<String> {
        let key = match tool {
            "Read" | "Edit" | "Write" => "file_path",
            "NotebookEdit" => "notebook_path",
            _ => return None,
        };
        let file = input
            .get(key)
            .and_then(Value::as_str)
            .filter(|f| !f.is_empty())?;
        let abs = posix::resolve(cwd, file);
        let rel = posix::relative(cwd, &abs);
        if rel.is_empty() || rel.starts_with("..") {
            return None;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        let ignored = |p: &&str| IGNORE_DIR_NAMES.contains(p) || *p == MARVIN_DIR;
        let mut sessions = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let session = sessions.entry(session_key.to_string()).or_default();
        let mut blocks = Vec::new();
        let folders = parts.get(..parts.len() - 1).unwrap_or_default();
        if !folders.iter().any(ignored) {
            for i in 0..folders.len() {
                let dir = posix::join(cwd, &folders.get(..=i).unwrap_or_default().join("/"));
                if !session.surfaced.insert(dir.clone()) {
                    continue;
                }
                for s in resolve_instruction_files(&dir, cwd) {
                    blocks.push(fill(
                        texts::NESTED_DIR,
                        &[
                            &posix::relative(cwd, &dir),
                            &posix::relative(cwd, &s.path),
                            js::trim(&s.text),
                        ],
                    ));
                }
            }
        }
        if !parts.iter().any(ignored) {
            let rules = session
                .scoped
                .get_or_insert_with(|| Arc::new(resolve_scoped_rules(cwd)))
                .clone();
            for r in rules.iter() {
                let key = format!("rule:{}", r.path);
                if session.surfaced.contains(&key) || !rule_matches(&r.patterns, &rel) {
                    continue;
                }
                session.surfaced.insert(key);
                let patterns: Vec<String> = r.patterns.iter().map(|p| format!("`{p}`")).collect();
                blocks.push(fill(
                    texts::NESTED_RULE,
                    &[
                        &posix::relative(cwd, &r.path),
                        &patterns.join(", "),
                        js::trim(&r.text),
                    ],
                ));
            }
        }
        (!blocks.is_empty()).then(|| blocks.join("\n\n"))
    }
}
