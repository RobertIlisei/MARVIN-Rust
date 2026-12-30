//! What a card about branches was made on (ADR-0109): the commit of each
//! branch and of the branch that takes them, or for work that would be thrown
//! away its files as well. The click counts for that and for nothing else.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;

use marvin_base::js;
use serde_json::{Value, json};

use crate::git::{Opts, nul_fields, status_path};
use crate::merge::skip_reason;
use crate::worktrees::{git_reason, list_worktrees, text};
use crate::{Trees, paths};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Bring branches into the current one.
    Integrate,
    /// Throw branches away, with what is not committed in their folders.
    Discard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenBranch {
    pub branch: String,
    /// Empty when the branch does not exist.
    pub tip: String,
    /// Stands for the uncommitted files of its folder, ignored ones left out;
    /// only where the work would be thrown away.
    pub work: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// The branch that takes the work, and its commit; empty for `Discard`.
    pub target: String,
    pub head: String,
    /// By the slug of the worktree.
    pub branches: BTreeMap<String, SeenBranch>,
}

fn short(commit: &str) -> &str {
    if commit.is_empty() {
        return "no commit";
    }
    commit.get(..10).unwrap_or(commit)
}

impl Seen {
    pub fn read(v: &Value) -> Option<Self> {
        let text = |v: &Value| v.as_str().map(str::to_string);
        let branches = v["branches"].as_object()?.iter().map(|(slug, b)| {
            let one = SeenBranch {
                branch: text(&b["branch"])?,
                tip: text(&b["tip"])?,
                work: text(&b["work"]),
            };
            Some((slug.clone(), one))
        });
        Some(Self {
            target: text(&v["target"])?,
            head: text(&v["head"])?,
            branches: branches.collect::<Option<_>>()?,
        })
    }

    pub fn value(&self) -> Value {
        let mut branches = json!({});
        for (slug, b) in &self.branches {
            let mut one = json!({"branch": b.branch, "tip": b.tip});
            if let Some(work) = &b.work {
                one["work"] = work.as_str().into();
            }
            branches[slug] = one;
        }
        json!({"target": self.target, "head": self.head, "branches": branches})
    }

    /// The part about one worktree.
    #[must_use]
    pub fn of(&self, slug: &str) -> Self {
        let mut one = self.clone();
        one.branches.retain(|s, _| s == slug);
        one
    }

    /// What is not as it was, in words; nothing when all of it is.
    pub fn changes(&self, now: &Self) -> Vec<String> {
        let mut out = Vec::new();
        if self.target != now.target {
            out.push(format!(
                "the checkout is on {} and not on {}",
                now.target, self.target
            ));
        } else if self.head != now.head {
            out.push(moved(&self.target, &self.head, &now.head));
        }
        for (slug, was) in &self.branches {
            match now.branches.get(slug) {
                None => out.push(format!("{} is not there to take any more", was.branch)),
                Some(is) if is.tip != was.tip => out.push(moved(&was.branch, &was.tip, &is.tip)),
                Some(is) if is.work != was.work => {
                    out.push(format!("the uncommitted files of {} changed", was.branch));
                }
                Some(_) => {}
            }
        }
        for (slug, is) in &now.branches {
            if !self.branches.contains_key(slug) {
                out.push(format!("{} is new", is.branch));
            }
        }
        out
    }

    /// The commits in words, for the line a card shows.
    pub fn commits(&self) -> String {
        const SHOWN: usize = 4;
        let mut all: Vec<String> = self
            .branches
            .values()
            .take(SHOWN)
            .map(|b| format!("{} at {}", b.branch, short(&b.tip)))
            .collect();
        if self.branches.len() > SHOWN {
            all.push(format!("{} more", self.branches.len() - SHOWN));
        }
        if !self.target.is_empty() {
            all.push(format!("into {} at {}", self.target, short(&self.head)));
        }
        all.join(", ")
    }
}

fn moved(branch: &str, from: &str, to: &str) -> String {
    if to.is_empty() {
        return format!("{branch} does not exist any more");
    }
    format!("{branch} moved from {} to {}", short(from), short(to))
}

impl Trees {
    /// How the branches stand now. `slugs`: these, or every finished one.
    /// Fails when git does not answer: that is not "nothing changed".
    pub async fn seen(
        &self,
        work_dir: &str,
        slugs: Option<&[String]>,
        purpose: Purpose,
    ) -> Result<Seen, String> {
        let records = match slugs {
            Some(slugs) => {
                let mut all = list_worktrees(work_dir);
                all.retain(|w| slugs.iter().any(|s| s == text(w, "slug")));
                all
            }
            None => {
                let mut all = self.reconcile(work_dir, js::now_ms()).await?;
                all.retain(|w| skip_reason(w).is_none());
                all
            }
        };
        let mut seen = Seen {
            target: String::new(),
            head: String::new(),
            branches: BTreeMap::new(),
        };
        if purpose == Purpose::Integrate {
            let args = ["rev-parse", "--abbrev-ref", "HEAD"];
            let target = self.git().read(work_dir, &args).await;
            seen.target = js::trim(&target.map_err(|e| git_reason(&e))?).to_string();
            seen.head = self.commit_of(work_dir, "HEAD").await?;
        }
        for w in &records {
            let branch = text(w, "branch").to_string();
            let tip = self
                .commit_of(work_dir, &format!("refs/heads/{branch}"))
                .await?;
            let work = match purpose {
                Purpose::Integrate => None,
                Purpose::Discard => Some(self.open_work(text(w, "path")).await?),
            };
            let one = SeenBranch { branch, tip, work };
            seen.branches.insert(text(w, "slug").to_string(), one);
        }
        Ok(seen)
    }

    /// Empty when there is no such commit.
    async fn commit_of(&self, work_dir: &str, name: &str) -> Result<String, String> {
        let name = format!("{name}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", &name];
        match self.git().read(work_dir, &args).await {
            Ok(commit) => Ok(js::trim(&commit).to_string()),
            Err(e) if e.code == Some(1) => Ok(String::new()),
            Err(e) => Err(git_reason(&e)),
        }
    }

    /// The uncommitted files with their size and time, as one word.
    async fn open_work(&self, path: &str) -> Result<String, String> {
        if !paths::exists(path) {
            return Ok("gone".into());
        }
        let args = [
            "status",
            "--porcelain",
            "--no-renames",
            "-z",
            "--untracked-files=all",
        ];
        let status = self.git().read(path, &args).await;
        let status = status.map_err(|e| git_reason(&e))?;
        let mut all = String::new();
        for entry in nul_fields(status.as_bytes()) {
            let file = std::path::Path::new(path).join(status_path(&entry));
            let stands = std::fs::symlink_metadata(file)
                .map(|m| format!("{} {}.{}", m.len(), m.mtime(), m.mtime_nsec()));
            all += &format!("{entry}\0{}\0", stands.unwrap_or_default());
        }
        let opts = Opts {
            input: Some(all.as_bytes()),
            ..Opts::default()
        };
        let word = self
            .git()
            .raw(path, &["hash-object", "--stdin"], opts)
            .await;
        let word = word.map_err(|e| git_reason(&e))?;
        Ok(js::trim(&String::from_utf8_lossy(&word.stdout)).to_string())
    }
}
