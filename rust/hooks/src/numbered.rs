//! A commit that adds a numbered file whose number is already taken
//! (`numbered-file-collision.ts`).

use std::sync::LazyLock;

use marvin_base::js;
use marvin_files::nodefs::basename;

use crate::commit::{Reads, Stop};
use crate::util::{fancy, re};

/// The number a file name starts with; a date is none.
pub fn sequence_token(path: &str) -> Option<String> {
    static DATE: LazyLock<regex::Regex> = LazyLock::new(|| re(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}"));
    static TOKEN: LazyLock<fancy_regex::Regex> =
        LazyLock::new(|| fancy(r"^([A-Za-z]?)([0-9]{3,}(?:[._][0-9]+)*)(?=__|[-_.])"));
    let name = basename(path);
    if DATE.is_match(name) {
        return None;
    }
    let m = TOKEN.captures(name).ok().flatten()?;
    let part = |i| m.get(i).map_or("", |g| g.as_str());
    Some(format!("{}{}", part(1).to_uppercase(), part(2)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Numbered {
    pub path: String,
    /// `HEAD`, or the worktree that holds it.
    pub place: String,
}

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

pub fn find_collisions(mine: &[String], others: &[Numbered]) -> Vec<Collision> {
    let mut out = Vec::new();
    for m in mine {
        let Some(token) = sequence_token(m) else {
            continue;
        };
        let dir = dir_of(m);
        let same: Vec<(&Numbered, String)> = others
            .iter()
            .filter(|o| dir_of(&o.path) == dir)
            .filter_map(|o| sequence_token(&o.path).map(|t| (o, t)))
            .collect();
        let Some((clash, _)) = same
            .iter()
            .find(|(o, t)| *t == token && basename(&o.path) != basename(m))
        else {
            continue;
        };
        let mut paths: Vec<&str> = same.iter().map(|(o, _)| o.path.as_str()).collect();
        paths.push(m);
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

/// The numbered files of the same directories on HEAD and in the other
/// worktrees. A git call that fails adds nothing; past the deadline it all does.
pub(crate) async fn collect_elsewhere(
    reads: Reads<'_>,
    cwd: &str,
    mine: &[String],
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
    for d in &dirs {
        let under = format!("{d}/");
        let listed = call(
            top.into(),
            owned(&["ls-tree", "--name-only", "-z", "HEAD", &under]),
        )
        .await?;
        out.extend(names(&listed).map(|p| Numbered {
            path: p.into(),
            place: "HEAD".into(),
        }));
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
