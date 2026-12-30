//! `worktree-clone.ts` (ADR-0143): on APFS a new tree starts as a clone of
//! the main checkout's files, and git then makes it exactly what a checkout
//! of the commit would be. Every doubt falls back to a plain checkout.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use icu_normalizer::ComposingNormalizerBorrowed;
use marvin_base::js;

use crate::git::Opts;
use crate::paths::join;
use crate::{Trees, lock};

/// Where the two programs that decide and copy are.
#[derive(Debug, Clone)]
pub struct Tools {
    pub cp: String,
    pub df: String,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            cp: "/bin/cp".into(),
            df: "/bin/df".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    source: String,
    base: String,
    /// In the order of the tree: path, object, executable.
    files: Vec<(String, String, bool)>,
    raw_check: Vec<String>,
    sparse: Vec<String>,
}

const ARGV_BYTES: usize = 128 * 1024;
const PARALLEL_COPIES: usize = 4;
const BACKDATE_MS: i64 = 3000;
const GIT_PLACES: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
];

pub fn is_disk_full(message: &str) -> bool {
    [
        "No space left on device",
        "Disk quota exceeded",
        "ENOSPC",
        "EDQUOT",
    ]
    .iter()
    .any(|s| message.contains(s))
}

async fn run(
    trees: &Trees,
    program: &str,
    args: &[&str],
    cwd: &str,
    input: &str,
) -> Result<String, String> {
    let mut command = trees.git().command(program, cwd);
    command.args(args);
    let opts = Opts {
        env_remove: &GIT_PLACES,
        input: Some(input.as_bytes()),
        timeout: Some(Duration::from_secs(1800)),
        ..Opts::default()
    };
    match trees
        .git()
        .exec(command, program, opts, program == "git")
        .await
    {
        Ok(out) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Err(e) => {
            let said = if e.stderr.is_empty() {
                e.message
            } else {
                e.stderr
            };
            let start = said.len().saturating_sub(2000);
            let start = (start..said.len())
                .find(|i| said.is_char_boundary(*i))
                .unwrap_or(0);
            Err(format!("{program} failed: {}", &said[start..]))
        }
    }
}

fn falsy(value: Option<&String>) -> bool {
    value.is_none_or(|v| matches!(v.to_lowercase().as_str(), "false" | "no" | "off" | "0" | ""))
}

async fn config_skip(trees: &Trees, source: &str) -> Result<Option<String>, String> {
    let raw = run(
        trees,
        "git",
        &["config", "-z", "--get-regexp", "^core\\."],
        source,
        "",
    )
    .await?;
    let core: HashMap<String, String> = raw
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| {
            let (k, v) = e.split_once('\n').unwrap_or((e, "true"));
            (k.to_string(), v.to_string())
        })
        .collect();
    let get = |k: &str| core.get(k);
    let why = if !falsy(get("core.autocrlf")) {
        "core.autocrlf"
    } else if get("core.eol").is_some_and(|v| v.eq_ignore_ascii_case("crlf")) {
        "core.eol=crlf"
    } else if core.contains_key("core.symlinks") && falsy(get("core.symlinks")) {
        "core.symlinks=false"
    } else if !falsy(get("core.ignorestat")) {
        "core.ignorestat"
    } else if !falsy(get("core.sharedrepository"))
        && get("core.sharedrepository").is_some_and(|v| v != "umask")
    {
        "core.sharedrepository"
    } else if !falsy(get("core.sparsecheckout")) {
        "the main checkout is sparse"
    } else {
        return Ok(None);
    };
    Ok(Some(why.into()))
}

/// The path and each of its parents, longest first.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(path), |p| p.rfind('/').map(|i| &p[..i])).filter(|p| !p.is_empty())
}

/// A tree can be built to hold a component that leaves the checkout.
fn leaves_the_tree(path: &str) -> bool {
    path.split('/')
        .any(|c| matches!(c, "" | "." | "..") || c.eq_ignore_ascii_case(".git"))
}

/// `Err` is why the tree is made by git instead.
pub async fn plan(
    trees: &Trees,
    work_dir: &str,
    dest: &str,
    base: &str,
    sparse: &[String],
) -> Result<Plan, String> {
    if !cfg!(target_os = "macos") {
        return Err("not macOS".into());
    }
    match survey(trees, work_dir, dest, base, sparse).await {
        Ok(found) => found,
        Err(why) => Err(format!("could not tell: {}", js::slice_to(&why, 200))),
    }
}

/// The outer error is "could not tell".
async fn survey(
    trees: &Trees,
    work_dir: &str,
    dest: &str,
    base: &str,
    sparse: &[String],
) -> Result<Result<Plan, String>, String> {
    let top = run(
        trees,
        "git",
        &["rev-parse", "--show-toplevel"],
        work_dir,
        "",
    )
    .await?;
    let real = |p: &str| fs::canonicalize(p).map_err(|e| e.to_string());
    let source = real(top.strip_suffix('\n').unwrap_or(&top))?
        .to_string_lossy()
        .into_owned();
    let device = |p: &str| fs::metadata(p).map(|m| m.dev()).map_err(|e| e.to_string());
    if device(&source)? != device(dest)? {
        return Ok(Err("another volume".into()));
    }
    let df = lock(&trees.inner.clone_tools).df.clone();
    let volume = run(trees, &df, &["-Y", dest], dest, "").await?;
    let apfs = regex::Regex::new(r"[\s]apfs[\s]+[0-9]").map_err(|e| e.to_string())?;
    if !apfs.is_match(volume.split('\n').nth(1).unwrap_or("")) {
        return Ok(Err("not APFS".into()));
    }
    if let Some(why) = config_skip(trees, &source).await? {
        return Ok(Err(why));
    }

    let listed = run(
        trees,
        "git",
        &["ls-tree", "-r", "-z", "--full-tree", base],
        &source,
        "",
    )
    .await?;
    let nfc = ComposingNormalizerBorrowed::new_nfc();
    let mut files = Vec::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for entry in listed.split('\0').filter(|e| !e.is_empty()) {
        let Some((head, path)) = entry.split_once('\t') else {
            return Ok(Err("an unusual file name".into()));
        };
        let mut head = head.split(' ');
        let (mode, kind, oid) = (head.next(), head.next(), head.next().unwrap_or(""));
        if kind != Some("blob") {
            return Ok(Err("submodules".into()));
        }
        if path.contains('\n')
            || path.contains('\u{FFFD}')
            || path.starts_with('"')
            || leaves_the_tree(path)
        {
            return Ok(Err("an unusual file name".into()));
        }
        for p in parents(path) {
            let key = nfc.normalize(p).to_lowercase();
            match names.get(&key) {
                Some(seen) if seen == p => break,
                Some(_) => return Ok(Err("names that differ only in case or unicode form".into())),
                None => {
                    names.insert(key, p.to_string());
                }
            }
        }
        files.push((path.to_string(), oid.to_string(), mode == Some("100755")));
    }

    let stdin: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    let source_flag = format!("--source={base}");
    let attrs = run(
        trees,
        "git",
        &["check-attr", &source_flag, "-a", "-z", "--stdin"],
        &source,
        &stdin.join("\0"),
    )
    .await?;
    let mut raw_check = Vec::new();
    let mut listed: HashSet<&str> = HashSet::new();
    let fields: Vec<&str> = attrs.split('\0').collect();
    for [path, attr, value] in fields.as_chunks::<3>().0 {
        if matches!(*value, "unset" | "unspecified") {
            continue;
        }
        if matches!(*attr, "filter" | "ident" | "working-tree-encoding") {
            return Ok(Err(format!("the {attr} attribute")));
        }
        if *attr == "eol" && *value == "crlf" {
            return Ok(Err("eol=crlf".into()));
        }
        if matches!(*attr, "text" | "eol" | "crlf") && listed.insert(path) {
            raw_check.push((*path).to_string());
        }
    }
    Ok(Ok(Plan {
        source,
        base: base.into(),
        files,
        raw_check,
        sparse: sparse.to_vec(),
    }))
}

fn batches(paths: &[String]) -> Vec<&[String]> {
    let mut out = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, p) in paths.iter().enumerate() {
        let bytes = p.len() + 1;
        if i > start && size + bytes > ARGV_BYTES {
            out.push(&paths[start..i]);
            (start, size) = (i, 0);
        }
        size += bytes;
    }
    if start < paths.len() {
        out.push(&paths[start..]);
    }
    out
}

#[derive(Default)]
struct Node {
    files: Vec<String>,
    dirs: Vec<String>,
}

/// The `cp` command lines that bring the tracked files over, the folders that
/// cannot be cloned whole already made.
fn copies(
    plan: &Plan,
    tree: &str,
    mixed: &HashSet<String>,
    excluded: &HashSet<String>,
) -> Result<Vec<Vec<String>>, String> {
    let mut nodes: BTreeMap<String, Node> = BTreeMap::new();
    let mut seen = HashSet::new();
    for (path, _, _) in &plan.files {
        if excluded.contains(path) {
            continue;
        }
        let mut dir = String::new();
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            let sub = if dir.is_empty() {
                part.to_string()
            } else {
                format!("{dir}/{part}")
            };
            if seen.insert(sub.clone()) {
                nodes.entry(dir.clone()).or_default().dirs.push(sub.clone());
            }
            dir = sub;
        }
        nodes.entry(dir).or_default().files.push(path.clone());
    }

    let mut out = Vec::new();
    let mut todo = VecDeque::from([String::new()]);
    while let Some(dir) = todo.pop_front() {
        let Some(node) = nodes.get(&dir) else {
            continue;
        };
        let into = if dir.is_empty() {
            format!("{tree}/")
        } else {
            format!("{}/", join(tree, &dir))
        };
        let kind = |p: &str| fs::symlink_metadata(join(&plan.source, p)).ok();
        let mut sources = Vec::new();
        for sub in &node.dirs {
            if !kind(sub).is_some_and(|m| m.is_dir()) {
                continue;
            }
            if mixed.contains(sub) {
                fs::create_dir(join(tree, sub)).map_err(|e| e.to_string())?;
                todo.push_back(sub.clone());
            } else {
                sources.push(join(&plan.source, sub));
            }
        }
        for f in &node.files {
            if kind(f).is_some_and(|m| m.is_file()) {
                sources.push(join(&plan.source, f));
            }
        }
        if sources.is_empty() {
            continue;
        }
        for share in sources.chunks(sources.len().div_ceil(PARALLEL_COPIES)) {
            for batch in batches(share) {
                let mut args = batch.to_vec();
                args.push(into.clone());
                out.push(args);
            }
        }
    }
    Ok(out)
}

async fn clone_tracked(
    trees: &Trees,
    plan: &Plan,
    tree: &str,
    excluded: &HashSet<String>,
) -> Result<(), String> {
    let others = run(
        trees,
        "git",
        &["ls-files", "-z", "--others", "--directory"],
        &plan.source,
        "",
    )
    .await?;
    let mut mixed = HashSet::new();
    let untracked = others
        .split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| e.strip_suffix('/').unwrap_or(e));
    for path in untracked.chain(excluded.iter().map(String::as_str)) {
        mixed.extend(parents(path).map(str::to_string));
    }
    let queue = Arc::new(Mutex::new(VecDeque::from(copies(
        plan, tree, &mixed, excluded,
    )?)));
    let failed: Arc<Mutex<Option<String>>> = Arc::default();
    let cp = lock(&trees.inner.clone_tools).cp.clone();
    let mut workers = tokio::task::JoinSet::new();
    for _ in 0..PARALLEL_COPIES {
        let (trees, queue, failed) = (trees.clone(), queue.clone(), failed.clone());
        let (cp, source) = (cp.clone(), plan.source.clone());
        workers.spawn(crate::stop::inherit(async move {
            while lock(&failed).is_none() {
                let Some(files) = lock(&queue).pop_front() else {
                    break;
                };
                let mut args = vec!["-cRP"];
                args.extend(files.iter().map(String::as_str));
                if let Err(why) = run(&trees, &cp, &args, &source, "").await {
                    lock(&failed).get_or_insert(why);
                }
            }
        }));
    }
    while let Some(done) = workers.join_next().await {
        done.map_err(|e| e.to_string())?;
    }
    let failed = lock(&failed).take();
    failed.map_or(Ok(()), Err)
}

fn mode_of(path: &str) -> Result<u32, String> {
    fs::metadata(path)
        .map(|m| m.permissions().mode())
        .map_err(|e| e.to_string())
}

async fn like_a_fresh_checkout(trees: &Trees, plan: &Plan, tree: &str) -> Result<(), String> {
    let file_mode = mode_of(&join(tree, ".git"))? & 0o666;
    let exec_mode = file_mode | ((file_mode & 0o444) >> 2);
    let dir_mode = mode_of(tree)? & 0o7777;
    let not_git = [".", "-path", "./.git", "-prune", "-o"];
    let exec: HashSet<&str> = plan
        .files
        .iter()
        .filter(|f| f.2)
        .map(|f| f.0.as_str())
        .collect();
    let mut wanted: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (kind, mode) in [("d", dir_mode), ("f", file_mode)] {
        let octal = format!("{mode:o}");
        let mut args = not_git.to_vec();
        args.extend(["-type", kind, "!", "-perm", &octal, "-print0"]);
        let found = run(trees, "/usr/bin/find", &args, tree, "").await?;
        for p in found.split('\0').filter(|p| !p.is_empty()) {
            let want = if kind == "f" && exec.contains(p.get(2..).unwrap_or("")) {
                exec_mode
            } else {
                mode
            };
            wanted.entry(want).or_default().push(p.to_string());
        }
    }
    for (mode, paths) in &wanted {
        let octal = format!("{mode:o}");
        for batch in batches(paths) {
            let mut args = vec![octal.as_str()];
            args.extend(batch.iter().map(String::as_str));
            run(trees, "/bin/chmod", &args, tree, "").await?;
        }
    }
    let stamp = format!(
        "{}Z",
        js::slice_to(&js::iso(js::now_ms() - BACKDATE_MS), 19)
    );
    let mut args = not_git.to_vec();
    args.extend([
        "-exec",
        "/usr/bin/touch",
        "-c",
        "-h",
        "-d",
        &stamp,
        "{}",
        "+",
    ]);
    run(trees, "/usr/bin/find", &args, tree, "").await.map(drop)
}

/// Fills a tree made with `--no-checkout`.
pub async fn populate(trees: &Trees, plan: &Plan, tree: &str) -> Result<(), String> {
    let pointer = crate::paths::read_small(&join(tree, ".git"), crate::paths::MAX_PROJECT_FILE);
    let git_dir = pointer
        .as_deref()
        .and_then(|p| p.lines().find_map(|l| l.strip_prefix("gitdir: ")))
        .filter(|d| !d.is_empty())
        .ok_or_else(|| format!("{tree} is not a linked worktree"))?;
    let git_dir = format!("--git-dir={git_dir}");
    let work_tree = format!("--work-tree={tree}");
    let git = async |args: &[&str], input: &str| {
        let mut all = vec![git_dir.as_str(), work_tree.as_str()];
        all.extend_from_slice(args);
        run(trees, "git", &all, tree, input).await
    };

    git(&["read-tree", &plan.base], "").await?;
    let mut excluded = HashSet::new();
    if !plan.sparse.is_empty() {
        let patterns: Vec<String> = plan.sparse.iter().map(|p| format!("!/{p}/")).collect();
        let mut args = vec!["sparse-checkout", "set", "--no-cone", "--", "/*"];
        args.extend(patterns.iter().map(String::as_str));
        git(&args, "").await?;
        for entry in git(&["ls-files", "-t", "-z"], "").await?.split('\0') {
            if let Some(path) = entry.strip_prefix("S ") {
                excluded.insert(path.to_string());
            }
        }
    }
    clone_tracked(trees, plan, tree, &excluded).await?;
    git(
        &[
            "-c",
            "core.ignorecase=false",
            "-c",
            "core.precomposeunicode=false",
            "clean",
            "-ffdxq",
        ],
        "",
    )
    .await?;
    for (path, _, _) in &plan.files {
        if path == ".gitattributes" || path.ends_with("/.gitattributes") {
            match fs::remove_file(join(tree, path)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
    }
    like_a_fresh_checkout(trees, plan, tree).await?;

    let present: Vec<&str> = plan
        .raw_check
        .iter()
        .map(String::as_str)
        .filter(|p| fs::symlink_metadata(join(tree, p)).is_ok_and(|m| m.is_file()))
        .collect();
    if !present.is_empty() {
        let stdin = format!("{}\n", present.join("\n"));
        let oids = git(&["hash-object", "--no-filters", "--stdin-paths"], &stdin).await?;
        let wanted: HashMap<&str, &str> = plan
            .files
            .iter()
            .map(|f| (f.0.as_str(), f.1.as_str()))
            .collect();
        for (path, oid) in present.iter().zip(oids.split('\n')) {
            if wanted.get(path) != Some(&oid) {
                fs::remove_file(join(tree, path)).map_err(|e| e.to_string())?;
            }
        }
    }

    git(&["update-index", "-q", "--refresh"], "").await?;
    git(&["reset", "-q", "--hard", "--no-recurse-submodules"], "")
        .await
        .map(drop)
}

/// The hook a plain `git worktree add` would have run. Its failure fails the
/// tree, as it fails `git worktree add`.
pub async fn run_post_checkout_hook(trees: &Trees, tree: &str, base: &str) -> Result<(), String> {
    let zero = "0".repeat(base.len());
    let args = [
        "hook",
        "run",
        "--ignore-missing",
        "post-checkout",
        "--",
        &zero,
        base,
        "1",
    ];
    run(trees, "git", &args, tree, "").await.map(drop)
}
