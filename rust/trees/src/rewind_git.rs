//! `rewind-git.ts` (ADR-0144): a checkout's files as a tree object, taken with
//! an index of its own, and put back from one.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use marvin_base::{js, sha1};

use crate::git::Opts;
use crate::paths::{dirname, join};
use crate::{Trees, lock};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub tree: String,
    pub head: String,
    pub excluded: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub deadline: Duration,
    pub max_file_bytes: u64,
    pub max_files: usize,
    pub max_total_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            deadline: Duration::from_secs(15),
            max_file_bytes: 5 * 1024 * 1024,
            max_files: 5_000,
            max_total_bytes: 100 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub mode: String,
    pub oid: String,
}

/// What a path holds on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disk {
    None,
    Other,
    File(Entry),
}

/// Checkouts whose kept index is being written.
#[derive(Default)]
pub struct Indexes {
    warming: Mutex<HashSet<String>>,
}

const PATH_BATCH: usize = 200;
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const GIT_PLACES: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_PREFIX",
];
const SEED_NAME: &str = "marvin-rewind-index";

/// A file that may hold a secret is never put into a snapshot.
pub fn is_secret_path(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    regex::Regex::new(
        r"(?i)^(\.env(\..*)?|.*\.env|.*\.(pem|key|p12|pfx|keystore|jks|tfvars)|id_(rsa|dsa|ecdsa|ed25519)|\.netrc|\.npmrc|\.pypirc|.*credentials.*\.json|secrets?\.(json|ya?ml|toml)|service[-_]?account.*\.json)$",
    )
    .is_ok_and(|r| r.is_match(name))
}

pub fn is_marvin_state_path(rel: &str) -> bool {
    [".marvin", "graphify-out"]
        .iter()
        .any(|d| rel == *d || rel.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
}

/// A point in time a chain of git calls has to end by.
#[derive(Clone, Copy)]
struct Until(Instant);

impl Until {
    fn left(self) -> Result<Duration, String> {
        let left = self.0.saturating_duration_since(Instant::now());
        if left.is_zero() {
            Err("snapshot took too long".into())
        } else {
            Ok(left)
        }
    }
}

fn fields(out: &str) -> impl Iterator<Item = &str> {
    out.split('\0').filter(|f| !f.is_empty())
}

fn nul(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in paths {
        out.extend_from_slice(p.as_bytes());
        out.push(0);
    }
    out
}

struct Call<'a> {
    index: Option<&'a str>,
    input: &'a [u8],
    timeout: Duration,
}

impl Default for Call<'_> {
    fn default() -> Self {
        Self {
            index: None,
            input: &[],
            timeout: CALL_TIMEOUT,
        }
    }
}

/// `path.posix.dirname` chain of a relative path, nearest first.
fn folders(rel: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(rel.rfind('/'), |i| rel[..*i].rfind('/')).map(|i| &rel[..i])
}

/// Whether every folder above `rel` is a folder, not a link or a file.
pub fn plain_parents(root: &str, rel: &str) -> bool {
    folders(rel).all(|dir| fs::symlink_metadata(join(root, dir)).map_or(true, |m| m.is_dir()))
}

/// A relative path that names something inside the checkout and outside git.
pub(crate) fn stays_in_checkout(rel: &str) -> bool {
    !rel.split('/')
        .any(|c| matches!(c, "" | "." | "..") || c.eq_ignore_ascii_case(".git"))
}

impl Trees {
    async fn snap_git(&self, cwd: &str, args: &[&str], call: Call<'_>) -> Result<String, String> {
        let mut all = vec![
            "-C",
            cwd,
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ];
        all.extend_from_slice(args);
        let mut env = vec![("GIT_OPTIONAL_LOCKS", "0"), ("GIT_LITERAL_PATHSPECS", "1")];
        if let Some(index) = call.index {
            env.push(("GIT_INDEX_FILE", index));
        }
        let opts = Opts {
            env: &env,
            env_remove: &GIT_PLACES,
            input: Some(call.input),
            timeout: Some(call.timeout.max(Duration::from_millis(1))),
        };
        let name = args.first().copied().unwrap_or("");
        match self.git().raw(cwd, &all, opts).await {
            Ok(out) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
            Err(e) if e.timed_out => Err(format!("git {name}: took too long")),
            Err(e) => {
                let said = if e.stderr.is_empty() {
                    e.message
                } else {
                    e.stderr
                };
                Err(format!(
                    "git {name}: {}",
                    js::slice_to(js::trim(&said), 300)
                ))
            }
        }
    }

    /// The checkout's root and the repository's common folder.
    pub async fn repo_info(&self, cwd: &str) -> Option<(String, String)> {
        let out = self
            .snap_git(
                cwd,
                &["rev-parse", "--show-toplevel", "--git-common-dir"],
                Call::default(),
            )
            .await
            .ok()?;
        let mut lines = js::trim(&out).split('\n');
        let (root, common) = (lines.next()?, lines.next()?);
        if root.is_empty() || common.is_empty() {
            return None;
        }
        Some((root.to_string(), marvin_files::nodefs::resolve(cwd, common)))
    }

    pub(crate) async fn head_sha(&self, root: &str, timeout: Duration) -> String {
        let call = Call {
            timeout,
            ..Call::default()
        };
        self.snap_git(root, &["rev-parse", "--verify", "--quiet", "HEAD"], call)
            .await
            .map(|out| js::trim(&out).to_string())
            .unwrap_or_default()
    }

    /// Starts the scratch index from the checkout's own, kept refreshed beside
    /// it so that unchanged files are not read again.
    async fn seed_index(&self, root: &str, index: &str, until: Until) -> Result<(), String> {
        let call = Call {
            timeout: until.left()?,
            ..Call::default()
        };
        let out = self
            .snap_git(
                root,
                &["rev-parse", "--git-path", "index", "--git-path", SEED_NAME],
                call,
            )
            .await?;
        let mut lines = js::trim(&out)
            .split('\n')
            .map(|p| marvin_files::nodefs::resolve(root, p));
        let (Some(real), Some(kept)) = (lines.next(), lines.next()) else {
            return Ok(());
        };
        let identity = |path: &str| {
            let m = fs::metadata(path).ok()?;
            let at = |s: i64, n: i64| i128::from(s) * 1_000_000_000 + i128::from(n);
            let said = format!(
                "{} {} {} {}",
                m.ino(),
                m.size(),
                at(m.mtime(), m.mtime_nsec()),
                at(m.ctime(), m.ctime_nsec())
            );
            Some(sha1::hex(said.as_bytes())[..16].to_string())
        };
        let Some(id) = identity(&real) else {
            return Ok(());
        }; // no index yet
        let seed = format!("{kept}.{id}");
        if copy_older(&seed, index).is_err() {
            copy_older(&real, index).map_err(|e| e.to_string())?;
        }
        let stamp = |path: &str| {
            let m = fs::metadata(path).map_err(|e| e.to_string())?;
            Ok::<_, String>((
                m.ino(),
                m.mtime(),
                m.mtime_nsec(),
                m.modified().map_err(|e| e.to_string())?,
            ))
        };
        let before = stamp(index)?;
        let call = Call {
            index: Some(index),
            timeout: until.left()?,
            ..Call::default()
        };
        self.snap_git(
            root,
            &["update-index", "-q", "--unmerged", "--refresh"],
            call,
        )
        .await?;
        let after = stamp(index)?;
        if (after.0, after.1, after.2) == (before.0, before.1, before.2)
            || identity(&real).as_ref() != Some(&id)
        {
            return Ok(());
        }
        let tmp = format!("{seed}.{}.tmp", uuid::Uuid::new_v4());
        let written = fs::copy(index, &tmp)
            .and_then(|_| set_time(&tmp, after.3))
            .and_then(|()| fs::rename(&tmp, &seed));
        if written.is_err() {
            let _ = fs::remove_file(&tmp); // only a speed-up
            return Ok(());
        }
        let prefix = format!("{}.", crate::paths::basename(&kept));
        let folder = dirname(&kept);
        for name in marvin_base::fsx::read_dir_names(folder.as_ref()).unwrap_or_default() {
            if name.starts_with(&prefix) && name != crate::paths::basename(&seed) {
                let _ = fs::remove_file(join(folder, &name));
            }
        }
        Ok(())
    }

    /// A folder of this call's own for an index; removed with the value.
    fn scratch(&self) -> Result<(tempfile::TempDir, String), String> {
        let dir = tempfile::Builder::new()
            .prefix("marvin-rewind-")
            .tempdir_in(self.git().tmpdir())
            .map_err(|e| e.to_string())?;
        let index = dir.path().join("index").to_string_lossy().into_owned();
        Ok((dir, index))
    }

    /// Writes the kept index in the background so the next snapshot is fast.
    pub fn warm_snapshot_index(&self, root: &str) {
        if !lock(&self.inner.snapshot_index.warming).insert(root.to_string()) {
            return;
        }
        let (trees, root) = (self.clone(), root.to_string());
        tokio::spawn(async move {
            if let Ok((_dir, index)) = trees.scratch() {
                let until = Until(Instant::now() + Duration::from_secs(60));
                let _ = trees.seed_index(&root, &index, until).await;
            }
            lock(&trees.inner.snapshot_index.warming).remove(&root);
        });
    }

    pub async fn capture_snapshot(&self, root: &str, limits: Limits) -> Result<Snapshot, String> {
        let until = Until(Instant::now() + limits.deadline);
        let head = self.head_sha(root, until.left()?).await;
        let (_dir, index) = self.scratch()?;
        self.seed_index(root, &index, until).await?;
        let run = async |args: &[&str], input: &[u8]| {
            let call = Call {
                index: Some(&index),
                input,
                timeout: until.left()?,
            };
            self.snap_git(root, args, call).await
        };
        let listed = run(
            &[
                "ls-files",
                "-z",
                "--modified",
                "--deleted",
                "--others",
                "--exclude-standard",
            ],
            &[],
        )
        .await?;
        let foreign = self.under_a_foreign_filter(root, &listed, until).await?;
        let mut seen = HashSet::new();
        let (mut take, mut gone, mut excluded) = (Vec::new(), Vec::new(), Vec::new());
        let mut total = 0;
        for rel in fields(&listed).filter(|r| seen.insert(*r)) {
            until.left()?;
            if rel.ends_with('/') || is_marvin_state_path(rel) {
                continue;
            }
            if is_secret_path(rel) || foreign.contains(rel) {
                excluded.push(rel.to_string());
                continue;
            }
            let meta = plain_parents(root, rel)
                .then(|| fs::symlink_metadata(join(root, rel)).ok())
                .flatten();
            let Some(meta) = meta.filter(|m| !m.is_dir()) else {
                gone.push(rel.to_string());
                continue;
            };
            if !meta.file_type().is_symlink() {
                if !meta.is_file() || meta.len() > limits.max_file_bytes {
                    excluded.push(rel.to_string());
                    continue;
                }
                total += meta.len();
            }
            take.push(rel.to_string());
            if take.len() > limits.max_files || total > limits.max_total_bytes {
                return Err("too much to snapshot".into());
            }
        }
        if !gone.is_empty() {
            run(
                &["update-index", "--force-remove", "-z", "--stdin"],
                &nul(&gone),
            )
            .await?;
        }
        if !take.is_empty() {
            run(
                &["update-index", "--add", "--replace", "-z", "--stdin"],
                &nul(&take),
            )
            .await?;
        }
        let tree = js::trim(&run(&["write-tree"], &[]).await?).to_string();
        Ok(Snapshot {
            tree,
            head,
            excluded,
        })
    }

    /// The files of `listed` under a filter that only the repository names. No
    /// snapshot is a reason to run it, and without it git would keep a file in a
    /// form that the user's git never stores.
    async fn under_a_foreign_filter(
        &self,
        root: &str,
        listed: &str,
        until: Until,
    ) -> Result<HashSet<String>, String> {
        let mut command = self.git().command("git", root);
        command.arg("update-index");
        for name in GIT_PLACES {
            command.env_remove(name);
        }
        let filters = marvin_base::repo_programs::filters_left_out(command.as_std())
            .map_err(|e| e.to_string())?;
        if filters.is_empty() {
            return Ok(HashSet::new());
        }
        let call = Call {
            input: listed.as_bytes(),
            timeout: until.left()?,
            ..Call::default()
        };
        let said = self
            .snap_git(root, &["check-attr", "-z", "--stdin", "filter"], call)
            .await?;
        let said: Vec<&str> = said.split('\0').collect();
        Ok(said
            .as_chunks()
            .0
            .iter()
            .filter(|[_, _, filter]| filters.contains(*filter))
            .map(|[path, ..]| path.to_string())
            .collect())
    }

    async fn update_refs(&self, root: &str, input: String) -> Result<(), String> {
        let call = Call {
            input: input.as_bytes(),
            ..Call::default()
        };
        self.snap_git(root, &["update-ref", "--stdin"], call)
            .await
            .map(drop)
    }

    pub(crate) async fn set_refs(
        &self,
        root: &str,
        refs: &[(String, String)],
    ) -> Result<(), String> {
        if refs.is_empty() {
            return Ok(());
        }
        let input = refs
            .iter()
            .map(|(name, oid)| format!("update {name} {oid}\n"))
            .collect();
        self.update_refs(root, input).await
    }

    /// Deletes `only`, or every ref under `prefix`; never one outside it.
    pub(crate) async fn delete_refs(
        &self,
        cwd: &str,
        prefix: &str,
        only: Option<Vec<String>>,
    ) -> Result<(), String> {
        let refs = match only {
            Some(refs) => refs,
            None => {
                let out = self
                    .snap_git(
                        cwd,
                        &["for-each-ref", "--format=%(refname)", prefix],
                        Call::default(),
                    )
                    .await?;
                out.split('\n')
                    .filter(|r| !r.is_empty())
                    .map(str::to_string)
                    .collect()
            }
        };
        let input: String = refs
            .iter()
            .filter(|r| r.starts_with(prefix) && !r.contains(char::is_whitespace))
            .map(|r| format!("delete {r}\n"))
            .collect();
        if input.is_empty() {
            return Ok(());
        }
        self.update_refs(cwd, input).await
    }

    pub(crate) async fn changed_paths(
        &self,
        root: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<String>, String> {
        if from == to {
            return Ok(Vec::new());
        }
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--name-only",
            "--no-renames",
            from,
            to,
        ];
        let out = self.snap_git(root, &args, Call::default()).await?;
        Ok(fields(&out).map(str::to_string).collect())
    }

    pub(crate) async fn tree_entries(
        &self,
        root: &str,
        tree: &str,
        paths: &[String],
    ) -> Result<HashMap<String, Entry>, String> {
        let mut out = HashMap::new();
        for batch in paths.chunks(PATH_BATCH) {
            let mut args = vec!["ls-tree", "-r", "-z", "--full-tree", tree, "--"];
            args.extend(batch.iter().map(String::as_str));
            let listed = self.snap_git(root, &args, Call::default()).await?;
            for record in fields(&listed) {
                let Some((head, path)) = record.split_once('\t') else {
                    continue;
                };
                let mut head = head.split(' ');
                let mode = head.next().unwrap_or("").to_string();
                let oid = head.nth(1).unwrap_or("").to_string();
                out.insert(path.to_string(), Entry { mode, oid });
            }
        }
        Ok(out)
    }

    pub(crate) async fn disk_entry(&self, root: &str, rel: &str) -> Result<Disk, String> {
        let abs = join(root, rel);
        let Ok(meta) = fs::symlink_metadata(&abs) else {
            return Ok(Disk::None);
        };
        let (mode, out) = if meta.file_type().is_symlink() {
            let target = fs::read_link(&abs).map_err(|e| e.to_string())?;
            let target = target.to_string_lossy().into_owned();
            let call = Call {
                input: target.as_bytes(),
                ..Call::default()
            };
            (
                "120000",
                self.snap_git(root, &["hash-object", "--stdin"], call)
                    .await?,
            )
        } else if meta.is_file() {
            let mode = if meta.permissions().mode() & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            };
            (
                mode,
                self.snap_git(root, &["hash-object", "--", rel], Call::default())
                    .await?,
            )
        } else {
            return Ok(Disk::Other);
        };
        Ok(Disk::File(Entry {
            mode: mode.into(),
            oid: js::trim(&out).to_string(),
        }))
    }

    /// Removes `remove` and writes `write` as `tree` has them.
    pub(crate) async fn restore_files(
        &self,
        root: &str,
        tree: &str,
        write: &[String],
        remove: &[String],
    ) -> Result<(), String> {
        for rel in remove.iter().filter(|r| stays_in_checkout(r)) {
            if !plain_parents(root, rel) {
                continue;
            }
            let _ = fs::remove_file(join(root, rel));
            // `remove_dir` takes only an empty folder.
            for dir in folders(rel) {
                if fs::remove_dir(join(root, dir)).is_err() {
                    break;
                }
            }
        }
        if write.is_empty() {
            return Ok(());
        }
        let (_dir, index) = self.scratch()?;
        let call = Call {
            index: Some(&index),
            ..Call::default()
        };
        self.snap_git(root, &["read-tree", tree], call).await?;
        let input = nul(write);
        let call = Call {
            index: Some(&index),
            input: &input,
            ..Call::default()
        };
        self.snap_git(root, &["checkout-index", "-f", "-z", "--stdin"], call)
            .await
            .map(drop)
    }
}

fn set_time(path: &str, at: SystemTime) -> std::io::Result<()> {
    let file = fs::File::options().write(true).open(path)?;
    file.set_times(fs::FileTimes::new().set_accessed(at).set_modified(at))
}

/// A copy a second older than its source, so that git looks at files changed
/// within that second again.
fn copy_older(from: &str, to: &str) -> std::io::Result<()> {
    let at = fs::metadata(Path::new(from))?.modified()?;
    fs::copy(from, to)?;
    set_time(to, at.checked_sub(Duration::from_secs(1)).unwrap_or(at))
}
