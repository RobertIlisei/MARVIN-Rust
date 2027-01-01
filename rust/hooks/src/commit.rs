//! What a `git commit` call would seal, and which reviews that owes.

use std::collections::HashSet;
use std::io::Read as _;
use std::sync::LazyLock;
use std::time::Duration;

use marvin_base::js;
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::adr::matching_boundary;
use crate::commit_command::CommitCommand;
use crate::util::{fill, plural, re};
use crate::{git, posix, texts};

pub const SHIP_REVIEW_PR_LINES: u64 = 50;
pub const SHIP_REVIEW_PR_FILES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipDiff {
    pub files: Vec<String>,
    pub changed_lines: u64,
    /// Old names of renamed files. Path rules match them; the size rule does
    /// not count them.
    pub moved_from: Vec<String>,
}

impl ShipDiff {
    /// Every name a path rule is matched against.
    pub fn names(&self) -> Vec<String> {
        self.files.iter().chain(&self.moved_from).cloned().collect()
    }
}

/// Lines of a plain file, as `split("\n").length` counts them.
fn count_lines(path: &str) -> u64 {
    let Ok(mut file) = std::fs::File::open(path) else {
        return 0;
    };
    let mut buffer = [0u8; 16 * 1024];
    let mut lines = 1;
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return lines,
            Ok(n) => {
                let read = buffer.get(..n).unwrap_or_default();
                lines += read.iter().filter(|b| **b == b'\n').count() as u64;
            }
            Err(_) => return 0,
        }
    }
}

/// The leading integer of a numstat column; `-` and anything else is 0.
fn leading_int(s: &str) -> u64 {
    let digits: String = js::trim(s)
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().unwrap_or(0)
}

struct Entry<'a> {
    xy: &'a str,
    path: &'a str,
    from: Option<&'a str>,
}

/// The NUL-separated fields of a `-z` answer.
pub(crate) fn fields(out: &str) -> impl Iterator<Item = &str> {
    out.split('\0').filter(|f| !f.is_empty())
}

/// The entries of `status --porcelain -z`; a rename or copy carries its old
/// name as one more field.
fn status_entries(out: &str) -> Vec<Entry<'_>> {
    let mut entries = Vec::new();
    let mut all = fields(out);
    while let Some(field) = all.next() {
        let xy = field.get(..2).unwrap_or(field);
        let path = field.get(3..).unwrap_or_default();
        let from = if xy.contains(['R', 'C']) {
            all.next().filter(|_| xy.contains('R'))
        } else {
            None
        };
        entries.push(Entry { xy, path, from });
    }
    entries
}

/// Names in the order first seen.
#[derive(Default)]
struct Names {
    list: Vec<String>,
    seen: HashSet<String>,
}

impl Names {
    fn add(&mut self, name: &str) {
        if self.seen.insert(name.to_string()) {
            self.list.push(name.to_string());
        }
    }
}

/// How long the hook waits for everything it reads about one commit.
pub(crate) const DEADLINE: Duration = Duration::from_secs(20);
/// Names handed back to git per call, well under any argument limit.
const ARG_BYTES: usize = 100_000;
/// Untracked files are counted by reading them; past these they count as large
/// unread.
const COUNT_FILE_BYTES: u64 = 5 * 1024 * 1024;
const COUNT_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// Why a read gave nothing.
pub(crate) enum Stop {
    /// The deadline of the whole check has passed.
    Late,
    /// Git failed, with its exit code when it answered and said no.
    Git(Option<i32>),
}

/// The reads of one commit check: all under one deadline, or each git call
/// under its own limit.
#[derive(Clone, Copy)]
pub(crate) struct Reads<'a> {
    pub cap: &'a Semaphore,
    pub until: Option<Instant>,
}

impl<'a> Reads<'a> {
    pub fn plain(cap: &'a Semaphore) -> Reads<'a> {
        Reads { cap, until: None }
    }

    /// Runs `work`, but no longer than what is left.
    pub async fn bounded<T>(&self, work: impl Future<Output = T>) -> Result<T, Stop> {
        let Some(until) = self.until else {
            return Ok(work.await);
        };
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Stop::Late);
        }
        tokio::time::timeout(left, work)
            .await
            .map_err(|_| Stop::Late)
    }

    /// Standard output of `git -C dir args`. `plain_ms` is the time limit when
    /// there is no deadline.
    pub async fn git(&self, dir: &str, args: &[&str], plain_ms: u64) -> Result<String, Stop> {
        let limit = match self.until {
            Some(until) => until.saturating_duration_since(Instant::now()),
            None => Duration::from_millis(plain_ms),
        };
        let ran = self
            .bounded(git::status(
                self.cap,
                dir,
                args,
                limit.as_millis() as u64 + 1,
            ))
            .await?;
        ran.map_err(|code| match self.until {
            Some(until) if Instant::now() >= until => Stop::Late,
            _ => Stop::Git(code),
        })
    }
}

/// `join(cwd, parsed.dir)`: where the commit's own git command runs.
pub(crate) fn commit_dir(cwd: &str, parsed: &CommitCommand) -> String {
    match parsed.dir.as_deref() {
        Some(d) if d.starts_with('/') => d.to_string(),
        Some(d) if !d.is_empty() => posix::join(cwd, d),
        _ => cwd.to_string(),
    }
}

fn real_path(path: &str) -> String {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_else(|| path.to_string())
}

/// A path the command names, as git names it: relative to the repository root.
pub(crate) fn from_root(path: &str, root: &str, prefix: &str) -> String {
    let clean = if let Some(rest) = path.strip_prefix(":/") {
        rest.to_string()
    } else if path.starts_with('/') {
        posix::relative(&real_path(root), &real_path(path))
    } else {
        format!("{prefix}{path}")
    };
    // `posix.normalize` of a relative name; nothing left is ".".
    let normal = posix::join("", if clean.is_empty() { "." } else { &clean });
    normal.strip_suffix('/').unwrap_or(&normal).to_string()
}

/// The root of the repository around `dir`, and the way from it to `dir`. Git
/// names paths from the root; a command may run below it.
pub(crate) async fn root_of(reads: Reads<'_>, dir: &str) -> Result<(String, String), Stop> {
    let args = ["rev-parse", "--show-cdup", "--show-prefix"];
    let top = reads.git(dir, &args, 4000).await?;
    let mut top = top.split('\n');
    let cdup = top.next().unwrap_or_default();
    let prefix = top.next().unwrap_or_default().to_string();
    let root = if cdup.is_empty() {
        dir.to_string()
    } else {
        posix::join(dir, cdup)
    };
    Ok((root, prefix))
}

/// Lines of the untracked files. Only a plain file is read: a link to a device
/// or a pipe never ends (and git stores a link as one line).
pub(crate) fn untracked_lines(files: &[String]) -> u64 {
    let mut lines = 0;
    let mut read = 0;
    for path in files {
        let Ok(stat) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if !stat.is_file() {
            lines += u64::from(stat.file_type().is_symlink());
        } else if stat.len() > COUNT_FILE_BYTES || read + stat.len() > COUNT_TOTAL_BYTES {
            lines += SHIP_REVIEW_PR_LINES + 1;
        } else {
            read += stat.len();
            lines += count_lines(path);
        }
    }
    lines
}

/// What the commit would seal: the index, plus whatever the same command stages
/// first. `Ok(None)` for any git failure: the gates that read it let the call
/// pass, as in the original.
pub(crate) async fn collect_commit_diff(
    reads: Reads<'_>,
    cwd: &str,
    parsed: &CommitCommand,
) -> Result<Option<ShipDiff>, Stop> {
    if parsed.unread {
        return Ok(None);
    }
    match diff_of(reads, cwd, parsed).await {
        Ok(diff) => Ok(Some(diff)),
        Err(Stop::Git(_)) => Ok(None),
        Err(Stop::Late) => Err(Stop::Late),
    }
}

async fn diff_of(reads: Reads<'_>, cwd: &str, parsed: &CommitCommand) -> Result<ShipDiff, Stop> {
    let (root, prefix) = root_of(reads, &commit_dir(cwd, parsed)).await?;
    let dir = root.as_str();
    let git = async |args: &[&str]| reads.git(dir, args, 4000).await;

    let mut files = Names::default();
    let mut moved = Names::default();
    // Status, name; a rename or copy is status, old name, new name.
    let cached = git(&["diff", "--cached", "--name-status", "-z"]).await?;
    let mut staged = fields(&cached);
    while let Some(status) = staged.next() {
        let mut name = staged.next().unwrap_or_default();
        if status.starts_with(['R', 'C']) {
            if status.starts_with('R') {
                moved.add(name);
            }
            name = staged.next().unwrap_or_default();
        }
        files.add(name);
    }
    let mut untracked = Names::default();
    if parsed.add_all || parsed.commit_all || !parsed.add_paths.is_empty() {
        let status = git(&["status", "--porcelain", "-z", "--untracked-files=all"]).await?;
        let entries = status_entries(&status);
        let mut take = |files: &mut Names, moved: &mut Names, e: &Entry| {
            files.add(e.path);
            if let Some(from) = e.from {
                moved.add(from);
            }
            if e.xy.starts_with("??") {
                untracked.add(e.path);
            }
        };
        if parsed.add_all {
            for e in &entries {
                take(&mut files, &mut moved, e);
            }
        } else if parsed.commit_all {
            for e in entries.iter().filter(|e| !e.xy.starts_with("??")) {
                take(&mut files, &mut moved, e);
            }
        }
        // One pass over the entries for all the named paths, in the order named.
        let mut taken: HashSet<String> = HashSet::new();
        for p in &parsed.add_paths {
            let norm = from_root(p, dir, &prefix);
            if !taken.insert(norm.clone()) {
                continue;
            }
            let under = format!("{norm}/");
            for e in &entries {
                if norm == "." || e.path == norm || e.path.starts_with(&under) {
                    take(&mut files, &mut moved, e);
                }
            }
        }
    }
    if files.list.is_empty() {
        return Ok(ShipDiff {
            files: Vec::new(),
            changed_lines: 0,
            moved_from: Vec::new(),
        });
    }
    let mut changed: u64 = 0;
    let tracked: Vec<&str> = files
        .list
        .iter()
        .filter(|f| !untracked.seen.contains(*f))
        .map(String::as_str)
        .collect();
    if !tracked.is_empty() {
        // A branch with no commit yet has no HEAD to diff: compare with the
        // empty tree, or the first commit passes unreviewed.
        let against = match git(&["rev-parse", "--verify", "--quiet", "HEAD"]).await {
            Ok(_) => "HEAD".to_string(),
            Err(Stop::Git(Some(1))) => {
                git(&["symbolic-ref", "-q", "HEAD"]).await?;
                js::trim(&git(&["hash-object", "-t", "tree", "/dev/null"]).await?).to_string()
            }
            Err(stop) => return Err(stop),
        };
        for batch in batches(&tracked) {
            let mut args = vec![
                "--literal-pathspecs",
                "diff",
                against.as_str(),
                "--numstat",
                "--",
            ];
            args.extend(batch);
            for line in git(&args).await?.split('\n') {
                let mut columns = line.split('\t');
                let a = columns.next().map_or(0, leading_int);
                let d = columns.next().map_or(0, leading_int);
                changed = changed.saturating_add(a.saturating_add(d));
            }
        }
    }
    let new_files: Vec<String> = untracked.list.iter().map(|f| posix::join(dir, f)).collect();
    let counted = reads
        .bounded(tokio::task::spawn_blocking(move || {
            untracked_lines(&new_files)
        }))
        .await?
        .unwrap_or(0);
    let mut moved_from = moved.list;
    moved_from.retain(|f| !files.seen.contains(f));
    Ok(ShipDiff {
        files: files.list,
        changed_lines: changed.saturating_add(counted),
        moved_from,
    })
}

/// How git lists changes for `numstat`, whatever the repository's config says.
pub(crate) const NUMSTAT: [&str; 5] = ["--numstat", "-z", "-M", "--no-ext-diff", "--no-relative"];

/// The changes of a `--numstat -z` answer, of one commit or of many: for each
/// file `added<tab>deleted<tab>name`, and a rename has its two names after it.
pub(crate) fn numstat(out: &str) -> ShipDiff {
    let mut files = Names::default();
    let mut moved = Names::default();
    let mut changed_lines: u64 = 0;
    let mut all = fields(out);
    while let Some(field) = all.next() {
        let mut columns = field.splitn(3, '\t');
        for _ in 0..2 {
            let n = columns.next().map_or(0, leading_int);
            changed_lines = changed_lines.saturating_add(n);
        }
        match columns.next().unwrap_or_default() {
            "" => {
                moved.add(all.next().unwrap_or_default());
                files.add(all.next().unwrap_or_default());
            }
            name => files.add(name),
        }
    }
    let mut moved_from = moved.list;
    moved_from.retain(|f| !files.seen.contains(f));
    ShipDiff {
        files: files.list,
        changed_lines,
        moved_from,
    }
}

/// What `tip` as a whole changes beside `target`.
pub(crate) async fn beside(
    reads: Reads<'_>,
    dir: &str,
    target: &str,
    tip: &str,
) -> Result<ShipDiff, Stop> {
    let range = format!("{target}...{tip}");
    let mut args = vec!["diff"];
    args.extend(NUMSTAT);
    args.extend([range.as_str(), "--"]);
    Ok(numstat(&reads.git(dir, &args, 4000).await?))
}

/// What the commits up to `tip` bring that `seen` did not have. A commit that
/// was only moved, as a rebase does, brings nothing, and neither does what the
/// refs in `known` have. Of a merge only what was changed by hand counts.
pub(crate) async fn since(
    reads: Reads<'_>,
    dir: &str,
    seen: &str,
    tip: &str,
    known: &[String],
) -> Result<ShipDiff, Stop> {
    let parents = async |of: &str| {
        let of = format!("{of}^{{commit}}");
        reads
            .git(dir, &["log", "-1", "--format=%P", &of, "--"], 4000)
            .await
    };
    // The one before can be gone, or there was none: then everything is new.
    let before = match seen {
        "" => None,
        seen => match parents(seen).await {
            Ok(before) => Some(before),
            Err(Stop::Git(Some(_))) => None,
            Err(stop) => return Err(stop),
        },
    };
    let mut args = vec!["-c", "log.showRoot=true"];
    let range;
    if before.is_some() && before == Some(parents(tip).await?) {
        // The same commit, amended.
        args.push("diff");
        args.extend(NUMSTAT);
        args.extend([seen, tip]);
    } else {
        range = match before {
            Some(_) => format!("{seen}...{tip}"),
            None => tip.to_string(),
        };
        args.push("log");
        args.extend(NUMSTAT);
        args.extend([
            "--format=",
            "--no-show-signature",
            "--diff-merges=remerge",
            "--ignore-missing",
        ]);
        if before.is_some() {
            args.extend(["--cherry-pick", "--right-only"]);
        }
        args.push(&range);
        if !known.is_empty() {
            args.push("--not");
            args.extend(known.iter().map(String::as_str));
        }
    }
    args.push("--");
    Ok(numstat(&reads.git(dir, &args, 4000).await?))
}

/// Runs of names that fit on one command line.
pub(crate) fn batches<'a>(names: &'a [&'a str]) -> impl Iterator<Item = &'a [&'a str]> {
    let mut rest = names;
    std::iter::from_fn(move || {
        let mut used = 0;
        let fit = rest
            .iter()
            .take_while(|p| {
                used += p.len() + 1;
                used <= ARG_BYTES
            })
            .count();
        let (batch, left) = rest.split_at_checked(fit.max(1))?;
        rest = left;
        Some(batch)
    })
}

pub(crate) fn is_doc_only(path: &str) -> bool {
    static DOCS: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"(?i-u)\.(md|mdx|markdown|txt|rst|adoc)$"));
    DOCS.is_match(path)
}

fn is_lockfile(path: &str) -> bool {
    static LOCK: LazyLock<regex::Regex> = LazyLock::new(|| {
        re(
            r"(^|/)(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|Cargo\.lock|Package\.resolved|poetry\.lock|Gemfile\.lock|composer\.lock|go\.sum)$",
        )
    });
    LOCK.is_match(path)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    PrReview,
    SecurityAudit,
}

impl Review {
    pub fn name(self) -> &'static str {
        match self {
            Review::PrReview => "pr-review",
            Review::SecurityAudit => "security-audit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub skill: Review,
    pub reason: String,
    pub boundary: bool,
}

pub fn classify_ship_diff(diff: &ShipDiff) -> Vec<Need> {
    let files = &diff.files;
    let names = diff.names();
    if files.is_empty()
        || names.iter().all(|f| is_doc_only(f))
        || names.iter().all(|f| is_lockfile(f))
    {
        return Vec::new();
    }
    let boundary: Vec<(&String, &str)> = names
        .iter()
        .filter_map(|f| matching_boundary(f).map(|label| (f, label)))
        .collect();
    if !boundary.is_empty() {
        let named: Vec<String> = boundary
            .iter()
            .take(4)
            .map(|(f, label)| format!("{f} ({label})"))
            .collect();
        let more = if boundary.len() > 4 {
            fill(texts::SHIP_MORE, &[&(boundary.len() - 4).to_string()])
        } else {
            String::new()
        };
        let reason = fill(texts::SHIP_TOUCHES, &[&named.join(", "), &more]);
        return [Review::SecurityAudit, Review::PrReview]
            .into_iter()
            .map(|skill| Need {
                skill,
                reason: reason.clone(),
                boundary: true,
            })
            .collect();
    }
    if files.len() > SHIP_REVIEW_PR_FILES || diff.changed_lines > SHIP_REVIEW_PR_LINES {
        let reason = fill(
            texts::SHIP_PR_REASON,
            &[
                &files.len().to_string(),
                plural(files.len()),
                &diff.changed_lines.to_string(),
                if diff.changed_lines == 1 { "" } else { "s" },
                &SHIP_REVIEW_PR_FILES.to_string(),
                &SHIP_REVIEW_PR_LINES.to_string(),
            ],
        );
        return vec![Need {
            skill: Review::PrReview,
            reason,
            boundary: false,
        }];
    }
    Vec::new()
}
