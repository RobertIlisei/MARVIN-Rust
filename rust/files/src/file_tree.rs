//! The project's file tree as the JSON the tree route answers with, written
//! straight to bytes while walking (`file-tree.ts`).

use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};

use marvin_policy::fs_constants::{IGNORE_DIR_NAMES, is_graphify_cache_dir, is_marvin_scratch_dir};
use serde_json::Value;

use crate::{collate, nodefs};

pub struct TreeOptions {
    /// Any number, `NaN` included: then no level is too deep.
    pub depth: f64,
    pub max_entries: f64,
}

struct Walk<'a> {
    opts: &'a TreeOptions,
    cancel: &'a AtomicBool,
    text: String,
    count: u64,
}

fn quoted(text: &mut String, s: &str) {
    text.push_str(&Value::from(s).to_string());
}

impl Walk<'_> {
    fn full(&self) -> bool {
        self.count as f64 >= self.opts.max_entries
    }

    fn walk(&mut self, dir: &str, d: u32) {
        if f64::from(d) > self.opts.depth || self.full() || self.cancel.load(Ordering::SeqCst) {
            return;
        }
        let Ok(read) = fs::read_dir(dir) else {
            return;
        };
        let mut entries = Vec::new();
        for entry in read {
            // A failure part of the way through fails the whole listing.
            let Ok(entry) = entry else {
                return;
            };
            let Ok(kind) = entry.file_type() else {
                return;
            };
            entries.push((entry.file_name().to_string_lossy().into_owned(), kind));
        }
        // libuv's order, then a stable sort on top of it.
        entries.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
        entries.sort_by(|a, b| {
            b.1.is_dir()
                .cmp(&a.1.is_dir())
                .then_with(|| collate::compare(&a.0, &b.0))
        });
        let parent = nodefs::basename(dir);
        let mut first = true;
        for (name, kind) in entries {
            if self.full() {
                break;
            }
            if IGNORE_DIR_NAMES.contains(&name.as_str()) {
                continue;
            }
            if kind.is_dir()
                && (is_graphify_cache_dir(parent, &name) || is_marvin_scratch_dir(parent, &name))
            {
                continue;
            }
            // Links are skipped, as the sandbox rejects them.
            if kind.is_symlink() {
                continue;
            }
            self.count += 1;
            let is_dir = kind.is_dir();
            if !is_dir && !kind.is_file() {
                continue;
            }
            let full = nodefs::join(dir, &name);
            self.text
                .push_str(if first { "{\"name\":" } else { ",{\"name\":" });
            quoted(&mut self.text, &name);
            self.text.push_str(",\"path\":");
            quoted(&mut self.text, &full);
            self.text.push_str(if is_dir {
                ",\"type\":\"dir\""
            } else {
                ",\"type\":\"file\""
            });
            first = false;
            if is_dir {
                self.text.push_str(",\"children\":[");
                self.walk(&full, d + 1);
                self.text.push(']');
            }
            self.text.push('}');
        }
    }
}

/// `{ root, tree, truncated, count }`, directories first, each level sorted.
/// Blocking; gives up quietly once `cancel` is set.
pub fn file_tree_json(root: &str, opts: &TreeOptions, cancel: &AtomicBool) -> Vec<u8> {
    let mut walk = Walk {
        opts,
        cancel,
        text: String::from("{\"root\":"),
        count: 0,
    };
    quoted(&mut walk.text, root);
    walk.text.push_str(",\"tree\":[");
    walk.walk(root, 0);
    let truncated = walk.full();
    let count = walk.count;
    walk.text
        .push_str(&format!("],\"truncated\":{truncated},\"count\":{count}}}"));
    walk.text.into_bytes()
}
