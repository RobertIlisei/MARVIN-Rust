//! ADR-0104: a merge of the project's line into a tab brings work that was
//! reviewed in the tab that wrote it. Of such a commit the ship review counts
//! what this tab changed and the conflicts it resolved. Whatever cannot be
//! worked out counts in full.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use marvin_base::git::{GitHead, head_commit, ref_id};
use marvin_base::{fsx, js};
use marvin_policy::containment::BRANCH_PREFIX;

use crate::commit::{
    NUMSTAT, Reads, ShipDiff, Stop, batches, commit_dir, fields, from_root, numstat, root_of,
    untracked_lines,
};
use crate::commit_command::CommitCommand;
use crate::posix;
use crate::staging::{Staging, staging};

/// What the ship review counts of a commit while a merge is open.
pub(crate) enum Merge {
    Own {
        diff: ShipDiff,
        line: String,
        /// Files of the commit that the line brought and nobody here touched.
        left_out: usize,
    },
    /// All of it, and why.
    Full(String),
}

/// The commit as the command makes it.
pub(crate) struct Call<'a> {
    pub cwd: &'a str,
    pub command: &'a str,
    pub parsed: &'a CommitCommand,
    /// The line the session's branch was cut from; empty when not on record.
    pub line: &'a str,
}

impl From<Stop> for String {
    fn from(stop: Stop) -> String {
        match stop {
            Stop::Late => "there was no time left to compare its two sides",
            Stop::Git(_) => "git could not compare its two sides",
        }
        .into()
    }
}

/// Nothing when no merge is open where the commit is made. `sealed` is the
/// whole commit.
pub(crate) async fn open_merge(
    reads: Reads<'_>,
    call: &Call<'_>,
    sealed: &ShipDiff,
) -> Option<Merge> {
    let dir = commit_dir(call.cwd, call.parsed);
    // The worktree's own git folder: each has its own open merge.
    let head = head_commit(Path::new(&dir))?;
    let merged = match fs::read_to_string(head.git_dir.join("MERGE_HEAD")) {
        Err(e) if e.kind() == ErrorKind::NotFound => return None,
        read => read.unwrap_or_default(),
    };
    let own = own_part(reads, call, sealed, &dir, &head, &merged).await;
    Some(own.unwrap_or_else(Merge::Full))
}

fn is_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Where the line is now. Another tab's branch is no line, and neither is one
/// that was put somewhere else behind the back of the checkout that has it.
fn tip_of(head: &GitHead, line: &str) -> Result<String, String> {
    if line.is_empty() {
        return Err("this session has no record of the line it was cut from".into());
    }
    if line.starts_with(BRANCH_PREFIX) {
        return Err(format!("`{line}` is a tab's branch"));
    }
    let tip = ref_id(&head.common_dir, &format!("refs/heads/{line}"));
    if !is_id(&tip) {
        return Err(format!("there is no local branch `{line}`"));
    }
    if moved_from_outside(&head.common_dir, line, &tip) {
        return Err(format!(
            "`{line}` was moved from outside the checkout that has it"
        ));
    }
    Ok(tip)
}

/// Git lets nobody else commit on or reset a branch that a checkout has, but
/// `update-ref` moves it from anywhere. Then that checkout's record of where
/// its HEAD was does not end there, or has no word on how it came there.
fn moved_from_outside(common: &Path, line: &str, tip: &str) -> bool {
    let on_line = format!("ref: refs/heads/{line}");
    let linked = fs::read_dir(common.join("worktrees"));
    let linked = linked.into_iter().flatten().flatten().map(|e| e.path());
    // A bare repository has a HEAD and no index.
    let main = Some(common.to_path_buf()).filter(|dir| dir.join("index").exists());
    let mut checkouts = main
        .into_iter()
        .chain(linked)
        .filter(|dir| fsx::read_text(&dir.join("HEAD")).is_ok_and(|h| js::trim(&h) == on_line))
        .peekable();
    checkouts.peek().is_some()
        && !checkouts.any(|dir| {
            let record = fsx::read_text(&dir.join("logs/HEAD")).unwrap_or_default();
            let last = record.lines().last().and_then(|l| l.split_once('\t'));
            last.is_some_and(|(ids, how)| {
                ids.split(' ').nth(1) == Some(tip) && !js::trim(how).is_empty()
            })
        })
}

/// The files that differ from one side, in content or mode: in the index, and
/// in the working tree.
struct Differs {
    index: HashSet<String>,
    tree: HashSet<String>,
}

/// Git in the root of the checkout, as the objects are and not as
/// `refs/replace` shows them.
struct Git<'a> {
    reads: Reads<'a>,
    root: &'a str,
}

impl Git<'_> {
    async fn ask(&self, args: &[&str]) -> Result<String, Stop> {
        let mut all = vec!["--no-replace-objects", "--literal-pathspecs"];
        all.extend(args);
        self.reads.git(self.root, &all, 4000).await
    }

    async fn names(&self, which: &[&str]) -> Result<HashSet<String>, Stop> {
        let mut args = vec![
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-relative",
            "--ignore-submodules=none",
        ];
        args.extend(which);
        args.push("--");
        Ok(fields(&self.ask(&args).await?).map(String::from).collect())
    }

    /// The working tree is read only when something of it will be sealed.
    async fn differs(&self, side: &str, stages: bool) -> Result<Differs, Stop> {
        Ok(Differs {
            index: self.names(&["--cached", side]).await?,
            tree: if stages {
                self.names(&[side]).await?
            } else {
                HashSet::new()
            },
        })
    }

    /// The one commit from which both sides come, when what is merged is on
    /// the line.
    async fn parted(&self, theirs: &str, tip: &str, line: &str) -> Result<String, String> {
        let on_line = ["merge-base", "--is-ancestor", theirs, tip];
        match self.ask(&on_line).await {
            Err(Stop::Git(Some(1))) => {
                return Err(format!(
                    "what it merges is not on the local branch `{line}`"
                ));
            }
            other => other?,
        };
        let bases = self.ask(&["merge-base", "--all", "HEAD", theirs]).await?;
        Some(js::trim(&bases).to_string())
            .filter(|base| is_id(base))
            .ok_or_else(|| "its two sides parted at more than one point".into())
    }

    /// The files that were in conflict since this merge began, decided or not.
    async fn conflicts(&self) -> Result<HashSet<String>, Stop> {
        let args = ["ls-files", "-u", "--resolve-undo", "-z"];
        let out = self.ask(&args).await?;
        let names = fields(&out).filter_map(|f| f.split_once('\t'));
        Ok(names.map(|(_, name)| name.to_string()).collect())
    }

    /// Lines changed in `files` beside `side`, and the files git had lines for.
    async fn lines(&self, side: &[&str], files: &[&str]) -> Result<(u64, HashSet<String>), Stop> {
        let mut lines: u64 = 0;
        let mut seen = HashSet::new();
        for batch in batches(files) {
            let mut args = vec!["diff"];
            args.extend(NUMSTAT);
            args.extend(side);
            args.push("--");
            args.extend(batch);
            let part = numstat(&self.ask(&args).await?);
            lines = lines.saturating_add(part.changed_lines);
            seen.extend(part.names());
        }
        Ok((lines, seen))
    }
}

async fn own_part(
    reads: Reads<'_>,
    call: &Call<'_>,
    sealed: &ShipDiff,
    dir: &str,
    head: &GitHead,
    merged: &str,
) -> Result<Merge, String> {
    let theirs = merged_commit(merged)?;
    // The line is one of the session's own project.
    let project = head_commit(Path::new(call.cwd)).map(|own| fs::canonicalize(own.common_dir).ok());
    if project != Some(fs::canonicalize(&head.common_dir).ok()) {
        return Err("it is in another repository than this session's".into());
    }
    let tip = tip_of(head, call.line)?;
    let (root, prefix) = root_of(reads, dir).await?;
    let git = Git { reads, root: &root };
    let base = git.parted(theirs, &tip, call.line).await?;

    let parsed = call.parsed;
    let staging = staging(call.command, call.cwd, prefix.is_empty()).ok_or(
        "the command does more than stage named files and commit; run the commit by itself",
    )?;
    let whole = parsed.add_all || parsed.commit_all;
    let stages = whole || !parsed.add_paths.is_empty();
    let sides = Sides {
        ours: git.differs("HEAD", stages).await?,
        theirs: git.differs(theirs, stages).await?,
        before: git.names(&[&base, "HEAD"]).await?,
        conflicts: git.conflicts().await?,
    };
    let known = sides.files();
    let all: BTreeSet<&String> = known.iter().copied().chain(&sealed.files).collect();
    let named = named(&parsed.add_paths, &all, &root, &prefix)?;

    let mut own = Own::default();
    for f in all {
        if !known.contains(f) {
            own.new.push(f);
            continue;
        }
        let from = match staging {
            _ if !whole && !named.iter().any(|n| lies_in(f, n)) => Sealed::Index,
            Staging::Certain => Sealed::Tree,
            Staging::Likely => Sealed::Either,
        };
        if sides.counts(f, from) {
            own.changed(f, from != Sealed::Index && sides.ours.tree.contains(f));
        } else if sides.ours.has(f, from) {
            own.left_out += 1;
        }
    }
    Ok(Merge::Own {
        line: call.line.into(),
        left_out: own.left_out,
        diff: ShipDiff {
            changed_lines: own.lines(&git, theirs).await?,
            files: own.files(),
            // A moved file is here under both its names.
            moved_from: Vec::new(),
        },
    })
}

fn merged_commit(merged: &str) -> Result<&str, String> {
    let mut ids = merged.lines();
    let first = ids.next().filter(|id| is_id(id));
    let first = first.ok_or("MERGE_HEAD cannot be read")?;
    if ids.next().is_some() {
        return Err("several branches are merged at once".into());
    }
    Ok(first)
}

/// The paths the command names, when git has a change under each.
fn named(
    paths: &[String],
    all: &BTreeSet<&String>,
    root: &str,
    prefix: &str,
) -> Result<Vec<String>, String> {
    let read = |p: &String| {
        let path = from_root(p, root, prefix);
        let pattern = p.starts_with(':') || p.contains(['*', '?', '[', '{', '$', '~', '\\', '`']);
        let known = !pattern && all.iter().any(|f| lies_in(f, &path));
        known.then_some(path).ok_or_else(|| {
            format!("the command stages `{p}`, and git lists no change of that name")
        })
    };
    paths.iter().map(read).collect()
}

/// Where the content that will be sealed is now.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sealed {
    Index,
    Tree,
    /// It is not sure which.
    Either,
}

impl Differs {
    fn has(&self, file: &str, from: Sealed) -> bool {
        (from != Sealed::Tree && self.index.contains(file))
            || (from != Sealed::Index && self.tree.contains(file))
    }
}

struct Sides {
    /// What is unlike this tab's last commit.
    ours: Differs,
    /// What is unlike the line.
    theirs: Differs,
    /// What this tab had changed before the merge.
    before: HashSet<String>,
    conflicts: HashSet<String>,
}

impl Sides {
    fn files(&self) -> BTreeSet<&String> {
        let (ours, theirs) = (&self.ours, &self.theirs);
        [&ours.index, &ours.tree, &theirs.index, &theirs.tree]
            .into_iter()
            .flatten()
            .collect()
    }

    fn counts(&self, file: &str, from: Sealed) -> bool {
        let conflict = self.conflicts.contains(file);
        match (self.ours.has(file, from), self.theirs.has(file, from)) {
            (true, true) => true,
            // As it is on the line: it counts when work of this tab went.
            (true, false) => conflict || self.before.contains(file),
            // As this tab had it: it counts when work of the line went.
            (false, true) => conflict || !self.before.contains(file),
            (false, false) => false,
        }
    }
}

/// What counts: files that will be sealed from the index, from the working
/// tree, and new ones that git does not know yet.
#[derive(Default)]
struct Own<'a> {
    index: Vec<&'a str>,
    tree: Vec<&'a str>,
    new: Vec<&'a str>,
    left_out: usize,
}

impl<'a> Own<'a> {
    fn changed(&mut self, file: &'a str, in_tree: bool) {
        let from = if in_tree {
            &mut self.tree
        } else {
            &mut self.index
        };
        from.push(file);
    }

    fn files(&self) -> Vec<String> {
        let all = [&self.index, &self.tree, &self.new].into_iter().flatten();
        all.map(|f| f.to_string()).collect()
    }

    /// Beside this tab's last commit, and for a file that is as it was there
    /// beside the line.
    async fn lines(&self, git: &Git<'_>, theirs: &str) -> Result<u64, Stop> {
        let mut lines: u64 = 0;
        for (from, files) in [(&["--cached"][..], &self.index), (&[][..], &self.tree)] {
            let side = |side| [from, &[side][..]].concat();
            let (changed, seen) = git.lines(&side("HEAD"), files).await?;
            let same = files.iter().copied().filter(|f| !seen.contains(*f));
            let (dropped, _) = git.lines(&side(theirs), &same.collect::<Vec<_>>()).await?;
            lines = lines.saturating_add(changed).saturating_add(dropped);
        }
        let paths: Vec<String> = self.new.iter().map(|f| posix::join(git.root, f)).collect();
        let read = tokio::task::spawn_blocking(move || untracked_lines(&paths));
        Ok(lines.saturating_add(git.reads.bounded(read).await?.unwrap_or(0)))
    }
}

/// Whether a file is this path, or lies under it.
fn lies_in(file: &str, path: &str) -> bool {
    let rest = file.strip_prefix(path);
    path == "." || rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}
