//! Which commits a shell command brings into the branch it runs on: `git
//! merge`, `pull`, `rebase`, `cherry-pick`, `reset`, and `checkout -B` or
//! `switch -C`. Whose they are is git's to say (`merge.rs` of the trees).

use crate::js::{self, Unreadable, js_re};
use crate::vcs_command::{SUBST, VcsTool, vcs_invocations};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A revision, in the repository at this path when one is named.
    Here {
        revision: String,
        at: Option<String>,
    },
    /// A branch of a remote.
    Remote(String),
    /// What the shell puts there is not in the command.
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenIn {
    /// `git merge`.
    pub verb: String,
    /// The `-C` folders in front of it.
    pub dirs: Vec<String>,
    /// The command may change to another checkout first.
    pub elsewhere: bool,
    pub source: Source,
}

/// The options of each command that take a value as the next word.
fn takes_in(sub: &str) -> Option<&'static [&'static str]> {
    Some(match sub {
        "merge" => &[
            "-m",
            "-F",
            "--file",
            "-s",
            "--strategy",
            "-X",
            "--strategy-option",
            "--into-name",
            "--cleanup",
        ],
        "pull" => &[
            "-s",
            "--strategy",
            "-X",
            "--strategy-option",
            "--depth",
            "--deepen",
            "--shallow-since",
            "--shallow-exclude",
            "--upload-pack",
            "-o",
            "--server-option",
            "--negotiation-tip",
            "--refmap",
            "--cleanup",
        ],
        "rebase" => &[
            "-s",
            "--strategy",
            "-X",
            "--strategy-option",
            "-x",
            "--exec",
            "--onto",
        ],
        "cherry-pick" => &[
            "-m",
            "--mainline",
            "--strategy",
            "-X",
            "--strategy-option",
            "--cleanup",
        ],
        "reset" => &["--pathspec-from-file"],
        "checkout" | "switch" => &["-B", "-C", "--force-create"],
        _ => return None,
    })
}

/// Everything the command takes in. An invocation that cannot be read at all is
/// asked about by the rule for CI minutes.
pub fn taken_in(command: &str) -> Result<Vec<TakenIn>, Unreadable> {
    let mut out = Vec::new();
    if !js_re!(r"\b(?:merge|pull|rebase|cherry-pick|reset|checkout|switch)\b").is_match(command) {
        return Ok(out);
    }
    let moves = js_re!(r"\b(?:cd|pushd)\s|--git-dir|--work-tree|GIT_DIR=").is_match(command);
    // The point where this branch left another is a commit it already has.
    let left_at = js_re!(r"\$\(\s*git\s+merge-base\s[^()$`]*\bHEAD\b[^()$`]*\)").is_match(command);
    for inv in vcs_invocations(command)? {
        let Some(sub) = inv.args.first().filter(|_| inv.tool == VcsTool::Git) else {
            continue;
        };
        let Some(valued) = takes_in(sub) else {
            continue;
        };
        let (words, onto) = positionals(&inv.args[1..], valued);
        if inv.args.iter().any(|a| {
            // Nothing new, or only help.
            matches!(
                a.as_str(),
                "--abort" | "--quit" | "--continue" | "--skip" | "--edit-todo" | "--help" | "-h"
            )
        }) {
            continue;
        }
        let dirs = inv.globals.windows(2).filter(|g| g[0] == "-C");
        let dirs: Vec<String> = dirs.map(|g| g[1].clone()).collect();
        let sources = match sub.as_str() {
            "pull" => pulled(&words),
            "rebase" => vec![revision(
                onto.or(words.first().copied()).unwrap_or("@{upstream}"),
                None,
            )],
            "merge" if words.is_empty() => vec![revision("@{upstream}", None)],
            // `git reset <paths>` takes nothing in; a path names no commit.
            "reset" => words.iter().take(1).map(|w| revision(w, None)).collect(),
            // The branch is made again at the last word.
            "checkout" | "switch" => {
                let again = js_re!(r"^(?:-[a-zA-Z]*[BC]|--force-create)");
                let again = inv.args.iter().any(|a| again.is_match(a));
                let start = words.last().filter(|_| again);
                start.map(|w| revision(w, None)).into_iter().collect()
            }
            _ => words
                .iter()
                .filter(|w| !w.starts_with('^'))
                .map(|w| revision(w, None))
                .collect(),
        };
        let known = |s: &Source| matches!(s, Source::Unknown(w) if left_at && w.contains(SUBST));
        out.extend(
            sources
                .into_iter()
                .filter(|s| !known(s))
                .map(|source| TakenIn {
                    verb: format!("git {sub}"),
                    dirs: dirs.clone(),
                    elsewhere: moves || !dirs.is_empty(),
                    source,
                }),
        );
    }
    Ok(out)
}

/// The words that are no option, up to `--`, and the value of `--onto`.
fn positionals<'a>(args: &'a [String], valued: &[&str]) -> (Vec<&'a str>, Option<&'a str>) {
    let mut words = Vec::new();
    let mut onto = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(w) = args.next() {
        // A redirection ends what git is given.
        if w == "--" || js_re!(r"^(?:\d*|&)[<>]").is_match(w) {
            break;
        }
        if let Some(value) = w.strip_prefix("--onto=") {
            onto = Some(value);
        } else if valued.contains(&w) {
            let value = args.next();
            if w == "--onto" {
                onto = value;
            }
        } else if w == "-" || !w.starts_with('-') {
            words.push(w);
        }
    }
    (words, onto)
}

/// `git pull [<repository> [<refspec>…]]`.
fn pulled(words: &[&str]) -> Vec<Source> {
    let Some((repository, refs)) = words.split_first() else {
        return vec![revision("@{upstream}", None)];
    };
    if unknown(repository) {
        return vec![Source::Unknown((*repository).into())];
    }
    let names = refs.iter().map(|r| {
        let from = r.trim_start_matches('+');
        from.split_once(':').map_or(from, |(from, _)| from)
    });
    let here = *repository == "." || repository.starts_with(['/', '~']) || {
        let first = repository.split('/').next().unwrap_or_default();
        matches!(first, "." | ".." | ".marvin")
    };
    if here {
        let at = (*repository != ".").then_some(*repository);
        if refs.is_empty() {
            return vec![revision("HEAD", at)];
        }
        return names.map(|n| revision(n, at)).collect();
    }
    names
        .map(|n| {
            if unknown(n) {
                Source::Unknown(n.into())
            } else {
                Source::Remote(n.trim_start_matches("refs/heads/").into())
            }
        })
        .collect()
}

fn unknown(word: &str) -> bool {
    word.contains(['$', '`', '*', '?']) || word.contains("{}") || word.contains(SUBST)
}

/// One word as git reads a revision: of a range, the side that is taken.
fn revision(word: &str, at: Option<&str>) -> Source {
    if unknown(word) {
        return Source::Unknown(word.into());
    }
    let word = word.rsplit("..").next().unwrap_or(word);
    let word = match word.trim_start_matches('.') {
        "" => "HEAD",
        "-" => "@{-1}",
        word => word,
    };
    Source::Here {
        revision: js::trim(word).into(),
        at: at.map(Into::into),
    }
}
