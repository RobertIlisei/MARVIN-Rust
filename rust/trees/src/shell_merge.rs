//! ADR-0081: what a shell command takes into the branch, and whose it is. The
//! same decision as `merge_is_the_users` for the tool, by another way.

use marvin_base::js;
use marvin_policy::containment::BRANCH_PREFIX;
use marvin_policy::taken_in::{Source, TakenIn, taken_in};
use marvin_policy::vcs_command::SUBST;

use crate::Trees;
use crate::paths::join;
use crate::worktrees::{ARCHIVE_REF_PREFIX, Record, is_session, list_worktrees, text};

/// The commits of the user's own branches, here and on a remote.
const USERS_BRANCHES: [&str; 4] = [
    "--exclude=marvin/*",
    "--branches",
    "--exclude=*/marvin/*",
    "--remotes",
];
const UNSEEN: &str =
    "It may take in the work of another tab, or of a worktree this tab did not make.";

/// The branch of a worktree MARVIN made that a ref stands for: here, on a
/// remote, or kept after its removal.
fn marvins_branch(name: &str) -> Option<&str> {
    let branch = if let Some(head) = name.strip_prefix("refs/heads/") {
        head
    } else if let Some(remote) = name.strip_prefix("refs/remotes/") {
        &remote[remote.find("/marvin/")? + 1..]
    } else {
        return name.starts_with(ARCHIVE_REF_PREFIX).then_some(name);
    };
    branch.starts_with(BRANCH_PREFIX).then_some(branch)
}

fn within(dir: &str, path: &str) -> String {
    if path.starts_with('/') {
        path.into()
    } else {
        join(dir, path)
    }
}

/// The trees as one tab sees them.
struct Seen<'a> {
    command: &'a str,
    records: &'a [Record],
    session: &'a str,
    /// The refs of the trees that are not its own.
    theirs: Vec<&'a str>,
}

impl Seen<'_> {
    fn own(&self, w: &Record) -> bool {
        let by = if is_session(w) { "sessionId" } else { "madeBy" };
        !self.session.is_empty() && text(w, by) == self.session
    }

    fn own_branch(&self, branch: &str) -> bool {
        let mut all = self.records.iter();
        all.any(|w| self.own(w) && text(w, "branch") == branch)
    }

    /// The command says the name of a tree that is not this tab's.
    fn mentions(&self) -> bool {
        let mut branches = self.theirs.iter().filter_map(|r| marvins_branch(r));
        branches.any(|b| self.command.contains(b))
            || self.records.iter().filter(|w| !self.own(w)).any(|w| {
                let name = text(w, "path").rsplit('/').next().unwrap_or_default();
                !name.is_empty() && self.command.contains(&format!("worktrees/{name}"))
            })
    }
}

impl Trees {
    /// Why what this command takes in is the user's decision: a tree that this
    /// tab did not make holds commits of it that are neither here nor on a
    /// branch of the user.
    pub async fn shell_merge_is_the_users(
        &self,
        work_dir: &str,
        cwd: &str,
        command: &str,
        session: &str,
    ) -> Option<String> {
        let Ok(taken) = taken_in(command) else {
            return Some("Run this? Whose commits it takes in could not be read.".into());
        };
        if taken.is_empty() {
            return None;
        }
        let git = self.git();
        let list = ["for-each-ref", "--format=%(refname)"];
        let Ok(refs) = git.read(cwd, &list).await else {
            // Without a repository git takes nothing in.
            let repository = git.read_ok(cwd, &["rev-parse", "--git-dir"]).await;
            return repository
                .then(|| "Run this? git could not say whose commits it takes.".into());
        };
        let records = list_worktrees(work_dir);
        let mut seen = Seen {
            command,
            records: &records,
            session,
            theirs: Vec::new(),
        };
        let all = refs.lines();
        seen.theirs = all
            .filter(|r| marvins_branch(r).is_some_and(|b| !seen.own_branch(b)))
            .collect();
        for one in &taken {
            if let Some((what, why)) = self.takes_theirs(cwd, one, &seen).await {
                return Some(format!("Run `{} {what}`? {why}", one.verb));
            }
        }
        None
    }

    /// What is taken in, and why the user is asked about it.
    async fn takes_theirs(
        &self,
        cwd: &str,
        one: &TakenIn,
        seen: &Seen<'_>,
    ) -> Option<(String, String)> {
        let git = self.git();
        let dir = one
            .dirs
            .iter()
            .fold(cwd.to_string(), |at, d| within(&at, d));
        let count = async |revisions: &[&str], but: &[&str]| -> Option<u64> {
            let mut args = vec!["rev-list", "--count"];
            args.extend(revisions);
            args.extend(["--not", "HEAD"]);
            args.extend(USERS_BRANCHES);
            args.extend(but);
            js::trim(&git.read(&dir, &args).await.ok()?).parse().ok()
        };
        let (revision, at) = match &one.source {
            Source::Remote(branch) => {
                let theirs = branch.starts_with(BRANCH_PREFIX) && !seen.own_branch(branch);
                return theirs.then(|| (branch.clone(), UNSEEN.into()));
            }
            Source::Unknown(word) => {
                if count(&seen.theirs, &[]).await == Some(0) {
                    return None;
                }
                let why = "Which commits that is does not stand in the command, and a worktree that this tab did not make has work that is not in this branch.";
                return Some((word.replace(SUBST, "$(…)"), why.into()));
            }
            Source::Here { revision, at } => (revision, at),
        };
        let asks = |why: &str| Some((revision.clone(), why.to_string()));
        // A tab's own branch is new only in another checkout.
        let mut own = seen.records.iter().filter(|w| is_session(w) && seen.own(w));
        let short = revision.strip_prefix("refs/heads/").unwrap_or(revision);
        if one.elsewhere && own.any(|w| text(w, "branch") == short) {
            return asks("It is the work of a chat tab.");
        }
        let from = at
            .as_ref()
            .map_or_else(|| dir.clone(), |at| within(&dir, at));
        let commit = format!("{revision}^{{commit}}");
        let read = git
            .read(&from, &["rev-parse", "--verify", "--quiet", &commit])
            .await;
        // The command itself may make this name, or fetch what it stands for.
        let later = read.is_err() || matches!(revision.as_str(), "FETCH_HEAD" | "@{upstream}");
        if later && seen.mentions() {
            return asks(UNSEEN);
        }
        let commit = read.ok()?;
        let commit = js::trim(&commit);
        let all = count(&[commit], &[]).await;
        if all == Some(0) {
            return None;
        }
        let (Some(all), Some(others)) = (all, count(&[commit], &seen.theirs).await) else {
            return asks("git could not say whose commits it holds.");
        };
        (all > others).then(|| {
            let why = format!(
                "It takes in {} commit(s) of another tab, or of a worktree this tab did not make; the newest it brings is {}.",
                all - others,
                js::slice_to(commit, 10)
            );
            (revision.clone(), why)
        })
    }
}
