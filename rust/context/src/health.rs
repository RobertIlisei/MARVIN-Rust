//! Which of MARVIN's deliverables a project lacks (`workflow-health.ts`).

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;

use marvin_base::{fsx, js};
use marvin_files::links::LinkGuard;

use crate::texts;
use crate::util::{fill, join};

const SKIP: [&str; 14] = [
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
];
const MAX_FILES: usize = 4000;
/// Folders looked into, the project's own among them.
const MAX_FOLDERS: usize = 20_000;

pub(crate) struct Walk {
    pub files: usize,
    pub newest_ms: f64,
}

/// The files of a project, up to 4000 of them, links followed.
pub(crate) fn walk(root: &str, skip: &[&str]) -> Walk {
    let mut found = Walk {
        files: 0,
        newest_ms: 0.0,
    };
    let mut stack = vec![root.to_string()];
    // Each folder once: links to a folder already walked would otherwise make
    // the walk grow without end.
    let mut seen = HashSet::new();
    let mut folders = 1;
    while found.files < MAX_FILES {
        let Some(dir) = stack.pop() else { break };
        let Ok(mut names) = fsx::read_dir_names(dir.as_ref()) else {
            continue;
        };
        names.sort();
        for name in names {
            if found.files >= MAX_FILES {
                break;
            }
            if skip.contains(&name.as_str()) || (name.starts_with('.') && name != ".github") {
                continue;
            }
            let full = format!("{dir}/{name}");
            let Ok(meta) = fs::metadata(&full) else {
                continue;
            };
            if meta.is_dir() {
                if folders < MAX_FOLDERS && seen.insert((meta.dev(), meta.ino())) {
                    folders += 1;
                    stack.push(full);
                }
            } else if meta.is_file() {
                found.files += 1;
                found.newest_ms = found.newest_ms.max(fsx::mtime_ms(&meta));
            }
        }
    }
    found
}

fn count_adrs(root: &str) -> usize {
    ["docs/adr", "docs/adrs", "docs/decisions"]
        .iter()
        .filter_map(|dir| fsx::read_dir_names(join(root, dir).as_ref()).ok())
        .flatten()
        .filter(|n| n.ends_with(".md") && !n.to_uppercase().starts_with("README"))
        .count()
}

fn non_empty_file(path: &str) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// The block to inject, empty when the project is healthy or too small.
pub(crate) fn block(root: &str, guard: &LinkGuard) -> String {
    let repo = walk(root, &SKIP);
    if repo.files < 4 {
        return String::new();
    }
    let mut gaps: Vec<String> = Vec::new();
    if count_adrs(root) == 0 {
        gaps.push(texts::GAP_ADR.into());
    }
    let memory = join(root, ".marvin/memory.md");
    // Behind a link out of the project it is there, and not ours to open.
    let has_memory = non_empty_file(&memory)
        && (!guard.allows(&memory)
            || fs::read(&memory).is_ok_and(|b| !js::trim(&String::from_utf8_lossy(&b)).is_empty()));
    if !has_memory {
        gaps.push(texts::GAP_MEMORY.into());
    }
    let graph = fs::metadata(join(root, "graphify-out/graph.json"))
        .ok()
        .filter(|m| m.is_file() && m.len() > 0);
    if graph.is_none() {
        gaps.push(texts::GAP_GRAPH.into());
    }
    if let Some(graph) = &graph
        && repo.newest_ms > 0.0
    {
        const DAY: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
        let behind = repo.newest_ms - fsx::mtime_ms(graph);
        if behind > DAY {
            let days = (behind / DAY + 0.5).floor().to_string();
            gaps.push(fill(texts::GAP_STALE, &[&days]));
        }
    }
    if !non_empty_file(&join(root, ".graphifyignore")) {
        gaps.push(
            if graph.is_some() {
                texts::GAP_IGNORE_HAS_GRAPH
            } else {
                texts::GAP_IGNORE_NO_GRAPH
            }
            .into(),
        );
    }
    if gaps.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = gaps.iter().map(|g| format!("- {g}")).collect();
    fill(texts::HEALTH_BLOCK, &[&lines.join("\n")])
}
