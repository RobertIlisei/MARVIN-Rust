//! A commit that adds a numbered file whose number is already taken
//! (`numbered-file-collision.ts`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use marvin_base::js;
use marvin_files::nodefs::basename;

use crate::commit::{Reads, Stop};
use crate::posix;
use crate::util::{fancy, re};

/// Pictures, videos and PDFs: a number there says what they show.
const MEDIA: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "heic", "heif", "bmp", "tif", "tiff",
    "ico", "icns", "psd", "mp4", "m4v", "mov", "webm", "avi", "mkv", "pdf",
];

/// The number a file name starts with; a date is none.
pub fn sequence_token(path: &str) -> Option<String> {
    static DATE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}"));
    static TOKEN: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy(
            r"^(?:([A-Za-z]?)([0-9]{3,}(?:[._][0-9]+)*)(?=__|[-_.])|(V)([0-9]+(?:[._][0-9]+)*)(?=__))",
        )
    });
    let name = basename(path);
    let media = name
        .rsplit_once('.')
        .is_some_and(|(_, end)| MEDIA.contains(&end.to_ascii_lowercase().as_str()));
    if media || DATE.is_match(name) {
        return None;
    }
    let m = TOKEN.captures(name).ok().flatten()?;
    let part = |i, or| m.get(i).or(m.get(or)).map_or("", |g| g.as_str());
    Some(format!("{}{}", part(1, 3).to_uppercase(), part(2, 4)))
}

/// The file name without `up` or `down`: the two halves of a migration are one
/// name.
fn pair_name(path: &str) -> String {
    static HALF: LazyLock<regex::Regex> =
        LazyLock::new(|| re(r"(?i-u)[._-](?:up|down)(\.[a-z0-9]+)?$"));
    HALF.replace(basename(path), "$1").into_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbered {
    pub path: String,
    /// `HEAD`, [`MERGED`], or the worktree that holds it.
    pub place: String,
}

/// The place of what the branch being merged has.
pub const MERGED: &str = "MERGE_HEAD";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collision {
    pub mine: String,
    pub theirs: Numbered,
    pub suggestion: String,
}

/// `path.dirname` of a repository-relative name.
fn dir_of(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => "/",
        Some(i) => trimmed.get(..i).unwrap_or("."),
        None if path.starts_with('/') => "/",
        None => ".",
    }
}

fn prefix(token: &str) -> &str {
    match token.as_bytes().first() {
        Some(b) if b.is_ascii_uppercase() => token.get(..1).unwrap_or(""),
        _ => "",
    }
}

fn digits(token: &str) -> &str {
    let rest = token.get(prefix(token).len()..).unwrap_or("");
    rest.split(['.', '_']).next().unwrap_or("")
}

/// Numbers of any length, as text without leading zeros.
fn value(digits: &str) -> (usize, &str) {
    let v = digits.trim_start_matches('0');
    (v.len(), v)
}

fn increment(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for d in out.iter_mut().rev() {
        if *d == b'9' {
            *d = b'0';
        } else {
            *d += 1;
            return String::from_utf8_lossy(&out).into_owned();
        }
    }
    format!("1{}", String::from_utf8_lossy(&out))
}

fn next_token(token: &str, paths: &[&str]) -> String {
    let own = digits(token);
    let mut max = value(own);
    let others: Vec<String> = paths.iter().filter_map(|p| sequence_token(p)).collect();
    for t in &others {
        let d = digits(t);
        if prefix(t) == prefix(token) && !d.is_empty() && value(d) > max {
            max = value(d);
        }
    }
    let next = increment(max.1);
    format!("{}{next:0>width$}", prefix(token), width = own.len())
}

/// Whether the number of `mine` counts in its folder. A padded number and a
/// migration always do. Any other can be a topic: it counts where the folder
/// has three numbers with that letter, and at most one in five stands for more
/// than one name in the same place.
fn in_series(mine: &str, token: &str, added: &[String], others: &[Numbered]) -> bool {
    let letter = prefix(token);
    let migration = matches!(letter, "" | "V")
        && basename(mine)
            .get(token.len()..)
            .is_some_and(|rest| rest.starts_with("__"));
    if migration || digits(token).starts_with('0') {
        return true;
    }
    let dir = dir_of(mine);
    let mut held: BTreeMap<String, HashMap<&str, HashSet<String>>> = BTreeMap::new();
    let all = others
        .iter()
        .map(|o| (o.path.as_str(), o.place.as_str()))
        .chain(added.iter().map(|m| (m.as_str(), "")));
    for (path, place) in all.filter(|(path, _)| dir_of(path) == dir) {
        if let Some(t) = sequence_token(path).filter(|t| prefix(t) == letter) {
            let names = held.entry(t).or_default().entry(place).or_default();
            names.insert(pair_name(path));
        }
    }
    let shared = held
        .values()
        .filter(|places| places.values().any(|names| names.len() > 1))
        .count();
    held.len() >= 3 && shared * 5 <= held.len()
}

/// `mine` are the files the commit adds. Those that the branch being merged
/// brings are not the tab's to renumber: there the tab's own file is `mine` in
/// the answer. A clash that the other branch has already, or that is between it
/// and another tab, is not this commit's.
pub fn find_collisions(mine: &[String], others: &[Numbered]) -> Vec<Collision> {
    let merged: HashSet<&str> = others
        .iter()
        .filter(|o| o.place == MERGED)
        .map(|o| o.path.as_str())
        .collect();
    let brought: Vec<Numbered> = mine
        .iter()
        .filter(|m| merged.contains(m.as_str()))
        .map(|m| Numbered {
            path: m.clone(),
            place: MERGED.into(),
        })
        .collect();
    let written = mine.iter().filter(|m| !merged.contains(m.as_str()));
    let kept = others
        .iter()
        .filter(|o| o.place == "HEAD" && !merged.contains(o.path.as_str()))
        .map(|o| (&o.path, false));
    let mut taken: HashMap<(&str, String), Vec<&Numbered>> = HashMap::new();
    for o in brought
        .iter()
        .chain(others.iter().filter(|o| o.place != MERGED))
    {
        if let Some(t) = sequence_token(&o.path) {
            taken.entry((dir_of(&o.path), t)).or_default().push(o);
        }
    }
    let mut out = Vec::new();
    for (m, new) in written.map(|m| (m, true)).chain(kept) {
        let Some(token) = sequence_token(m) else {
            continue;
        };
        let clash = taken
            .get(&(dir_of(m), token.clone()))
            .into_iter()
            .flatten()
            .find(|o| (new || o.place == MERGED) && pair_name(&o.path) != pair_name(m));
        let Some(clash) = clash.filter(|_| in_series(m, &token, mine, others)) else {
            continue;
        };
        let paths: Vec<&str> = others
            .iter()
            .map(|o| o.path.as_str())
            .chain(mine.iter().map(String::as_str))
            .filter(|p| dir_of(p) == dir_of(m))
            .collect();
        out.push(Collision {
            mine: m.clone(),
            theirs: (*clash).clone(),
            suggestion: next_token(&token, &paths),
        });
    }
    out
}

/// `-z` output: names as they are on disk, never quoted.
fn names(out: &str) -> impl Iterator<Item = &str> {
    out.split('\0').filter(|n| !n.is_empty())
}

/// The numbered files of the same directories on HEAD, on the branch being
/// merged and in the other worktrees. `changed` is what the commit touches: a
/// file of HEAD that it removes or renames holds no number. A git call that
/// fails adds nothing; past the deadline it all does.
pub(crate) async fn collect_elsewhere(
    reads: Reads<'_>,
    cwd: &str,
    mine: &[String],
    changed: &[String],
) -> Result<Vec<Numbered>, Stop> {
    let mut dirs: Vec<&str> = Vec::new();
    for m in mine.iter().filter(|m| sequence_token(m).is_some()) {
        if !dirs.contains(&dir_of(m)) {
            dirs.push(dir_of(m));
        }
    }
    let mut out = Vec::new();
    if dirs.is_empty() {
        return Ok(out);
    }
    let call = |dir: String, args: Vec<String>| async move {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match reads.git(&dir, &args, 4000).await {
            Ok(out) => Ok(out),
            Err(Stop::Git(_)) => Ok(String::new()),
            Err(Stop::Late) => Err(Stop::Late),
        }
    };
    let owned = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    let own = call(cwd.into(), owned(&["rev-parse", "--show-toplevel"])).await?;
    let own = js::trim(&own);
    let top = if own.is_empty() { cwd } else { own };
    let gone = |p: &str| {
        changed.iter().any(|c| c == p) && std::fs::symlink_metadata(posix::join(top, p)).is_err()
    };
    for d in &dirs {
        let under = format!("{d}/");
        // Without a merge there is no MERGE_HEAD, and the call adds nothing.
        for place in ["HEAD", MERGED] {
            let args = owned(&["ls-tree", "--name-only", "-z", place, &under]);
            let listed = call(top.into(), args).await?;
            out.extend(
                names(&listed)
                    .filter(|p| place == MERGED || !gone(p))
                    .map(|p| Numbered {
                        path: p.into(),
                        place: place.into(),
                    }),
            );
        }
    }
    let porcelain = call(cwd.into(), owned(&["worktree", "list", "--porcelain"])).await?;
    let trees = porcelain.split("\n\n").filter_map(|block| {
        block
            .split(js::is_line_terminator)
            .find_map(|l| l.strip_prefix("worktree ").filter(|p| !p.is_empty()))
    });
    for tree in trees.filter(|t| *t != own) {
        let head = call(cwd.into(), owned(&["rev-parse", "HEAD"])).await?;
        let base = call(tree.into(), owned(&["merge-base", "HEAD", js::trim(&head)])).await?;
        let base = js::trim(&base);
        let mut found: Vec<String> = Vec::new();
        if !base.is_empty() {
            let mut args = owned(&[
                "--literal-pathspecs",
                "diff",
                "--name-only",
                "--no-renames",
                "-z",
                "--diff-filter=A",
                base,
                "HEAD",
                "--",
            ]);
            args.extend(dirs.iter().map(|d| d.to_string()));
            found.extend(names(&call(tree.into(), args).await?).map(str::to_string));
        }
        // --no-renames: a renumbered file is a new number, and a rename would
        // hide it as `R`.
        let mut args = owned(&[
            "--literal-pathspecs",
            "status",
            "--porcelain",
            "--no-renames",
            "-z",
            "--untracked-files=all",
            "--",
        ]);
        args.extend(dirs.iter().map(|d| d.to_string()));
        let status = call(tree.into(), args).await?;
        found.extend(
            names(&status)
                .filter(|l| l.starts_with("A ") || l.starts_with("??") || l.starts_with("AM"))
                .map(|l| l.get(3..).unwrap_or_default().to_string()),
        );
        out.extend(found.into_iter().map(|path| Numbered {
            path,
            place: tree.to_string(),
        }));
    }
    Ok(out)
}
