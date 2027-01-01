//! The user's own Claude Code: which one runs, and whether it can. MARVIN holds
//! none and installs none. Every start of the program and the health answer ask
//! [`ClaudeCode::find`], so what is shown is what runs.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_base::{proc, projects, spawn};

use crate::test_net;

pub type Version = [u32; 3];

/// The protocol was recorded from this version and its offline probes ran on it
/// (`PROTOCOL.md`). What an older one leaves out is not known, and a hook or a
/// question that is left out is a tool call nobody checks.
pub const OLDEST: Version = [2, 1, 354];

pub const INSTALL_PAGE: &str = "https://code.claude.com/docs/en/setup";

/// The first start after an update reads a file of 200 MB.
const ANSWER: Duration = Duration::from_secs(10);
/// A program that did not do is asked again after this, also when its file is
/// the same: what it starts may have changed.
const ASK_AGAIN: Duration = Duration::from_secs(30);
/// How long the login shell's `PATH` holds. Its folders are looked at each time.
const SHELL_AGAIN: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The file itself: an update moves the link, not a run that has begun.
    pub program: PathBuf,
    /// Where it was found, as the user knows it.
    pub shown: PathBuf,
    /// The folder whose `claude` is this one.
    pub folder: PathBuf,
    pub version: Version,
}

/// Why no Claude Code can run. It is said as it is, in the chat and in Settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Needed {
    Missing,
    Old(PathBuf, Version),
    Silent(PathBuf),
}

pub fn dotted(version: Version) -> String {
    version.map(|n| n.to_string()).join(".")
}

impl std::fmt::Display for Needed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing => write!(
                f,
                "MARVIN works with Claude Code, and it was not found on this Mac. \
                 Install it as Anthropic describes: {INSTALL_PAGE}"
            ),
            Self::Old(at, version) => write!(
                f,
                "Claude Code {} is too old for MARVIN, which needs {} or newer. Update it in \
                 Terminal with `claude update`, or with `brew upgrade claude-code` if it came \
                 from Homebrew. ({})",
                dotted(*version),
                dotted(OLDEST),
                at.display()
            ),
            Self::Silent(at) => write!(
                f,
                "Claude Code at {} does not tell its version, so MARVIN does not use it. \
                 `claude --version` in Terminal shows why. To install it again: {INSTALL_PAGE}",
                at.display()
            ),
        }
    }
}

/// The first `n.n.n` in the text.
pub fn version(text: &str) -> Option<Version> {
    text.split(|c: char| !c.is_ascii_digit() && c != '.')
        .find_map(|word| {
            let parts: Vec<&str> = word.split('.').collect();
            parts
                .windows(3)
                .find_map(|w| Some([w[0].parse().ok()?, w[1].parse().ok()?, w[2].parse().ok()?]))
        })
}

/// Where to look.
#[derive(Debug)]
pub struct Places {
    /// `MARVIN_RUST_CLAUDE`: this program and no other.
    pub named: Option<PathBuf>,
    pub home: PathBuf,
    /// The engine's `PATH`.
    pub search_path: String,
    /// The folder of MARVIN's `node`, for a `claude` that is a script of it.
    pub node_dir: Option<String>,
    /// The user's login shell.
    pub shell: Option<PathBuf>,
    /// Its projects never say what runs.
    pub data: DataDir,
}

/// Device, number, size and the times of the last change.
type Identity = (u64, u64, u64, (i64, i64), (i64, i64));

#[derive(Debug)]
struct Asked {
    file: Identity,
    version: Option<Version>,
    at: Instant,
}

#[derive(Debug, Default)]
struct Known {
    answers: HashMap<PathBuf, Asked>,
    shell_path: Option<(String, Instant)>,
}

#[derive(Debug)]
pub struct ClaudeCode {
    places: Places,
    known: Mutex<Known>,
    /// Apart from `known`, which is held while a program is asked.
    used: Mutex<HashSet<PathBuf>>,
}

impl ClaudeCode {
    pub fn new(places: Places) -> Self {
        Self {
            places,
            known: Mutex::default(),
            used: Mutex::default(),
        }
    }

    /// A stand-in, for the tests that need no search.
    pub fn stand_in(program: PathBuf, home: PathBuf) -> Self {
        Self::new(Places {
            named: Some(program),
            data: DataDir(home.join(".marvin")),
            home,
            search_path: String::new(),
            node_dir: None,
            shell: None,
        })
    }

    /// The one to run now. Looks at the disk each time; the program itself is
    /// asked only when its file is another one. It can take seconds then.
    pub fn find(&self) -> Result<Found, Needed> {
        let found = self.search()?;
        lock(&self.used).insert(found.program.clone());
        Ok(found)
    }

    fn search(&self) -> Result<Found, Needed> {
        let mut known = lock(&self.known);
        if let Some(named) = &self.places.named {
            return self
                .look(&mut known, named, &[])
                .unwrap_or(Err(Needed::Missing));
        }
        let projects = self.projects();
        let mut why = None;
        // Opened from the Dock, MARVIN does not have the PATH that a version
        // manager sets in the shell's own files. So the shell is asked, last.
        for shell in [false, true] {
            let mut paths = if shell {
                Vec::new()
            } else {
                self.fixed().to_vec()
            };
            paths.extend(claudes(&match shell {
                true => self.shell_path(&mut known),
                false => self.places.search_path.clone(),
            }));
            for path in paths {
                match self.look(&mut known, &path, &projects) {
                    Some(Ok(found)) => return Ok(found),
                    Some(Err(needed)) => drop(why.get_or_insert(needed)),
                    None => {}
                }
            }
        }
        Err(why.unwrap_or(Needed::Missing))
    }

    /// The `PATH` for what runs a found program outside a turn.
    pub fn path_with(&self, folder: &Path) -> String {
        let folder = folder.display().to_string();
        let mut all = vec![folder.as_str()];
        all.extend(self.places.node_dir.as_deref());
        all.push(&self.places.search_path);
        all.join(":")
    }

    /// Every file that was found since MARVIN started: a run that has begun
    /// keeps the one it began with.
    pub fn programs(&self) -> Vec<PathBuf> {
        lock(&self.used).iter().cloned().collect()
    }

    /// Where the installers put it: Anthropic's own first, which keeps itself up
    /// to date.
    fn fixed(&self) -> [PathBuf; 4] {
        [
            self.places.home.join(".local/bin/claude"),
            "/opt/homebrew/bin/claude".into(),
            "/usr/local/bin/claude".into(),
            self.places.home.join(".claude/local/claude"),
        ]
    }

    /// The folders of the projects. One that holds the whole home folder is not
    /// a repository that somebody cloned.
    fn projects(&self) -> Vec<PathBuf> {
        let home = real(&self.places.home);
        projects::work_dirs(&self.places.data)
            .iter()
            .map(|dir| real(Path::new(dir)))
            .filter(|dir| !home.starts_with(dir))
            .collect()
    }

    /// Nothing: there is no program at this path that MARVIN may look at.
    fn look(
        &self,
        known: &mut Known,
        path: &Path,
        projects: &[PathBuf],
    ) -> Option<Result<Found, Needed>> {
        let program = path.canonicalize().ok()?;
        let file = std::fs::metadata(&program).ok()?;
        if !file.is_file() || file.permissions().mode() & 0o111 == 0 {
            return None;
        }
        let place = real(path.parent()?);
        let foreign = |p: &Path| projects.iter().any(|project| p.starts_with(project));
        if foreign(&place) || foreign(&program) || !test_net::may_start(&program) {
            return None;
        }
        let of_its_own = program.parent()?;
        let same = of_its_own.join("claude").canonicalize().ok().as_ref() == Some(&program);
        let folder = if same {
            of_its_own.to_path_buf()
        } else {
            place
        };
        Some(match self.version_of(known, &program, &file, &folder) {
            None => Err(Needed::Silent(path.to_path_buf())),
            Some(version) if version < OLDEST => Err(Needed::Old(path.to_path_buf(), version)),
            Some(version) => Ok(Found {
                program,
                shown: path.to_path_buf(),
                folder,
                version,
            }),
        })
    }

    fn version_of(
        &self,
        known: &mut Known,
        program: &Path,
        file: &std::fs::Metadata,
        folder: &Path,
    ) -> Option<Version> {
        let file = (
            file.dev(),
            file.ino(),
            file.size(),
            (file.mtime(), file.mtime_nsec()),
            (file.ctime(), file.ctime_nsec()),
        );
        if let Some(asked) = known.answers.get(program)
            && asked.file == file
            && (asked.version >= Some(OLDEST) || asked.at.elapsed() < ASK_AGAIN)
        {
            return asked.version;
        }
        let mut command = spawn::command(program, None);
        command
            .arg("--version")
            .env("PATH", self.path_with(folder))
            .current_dir(&self.places.home);
        let said = proc::output(command, ANSWER, 64 * 1024).ok();
        let asked = Asked {
            file,
            version: said.as_deref().and_then(version),
            at: Instant::now(),
        };
        let version = asked.version;
        known.answers.insert(program.to_path_buf(), asked);
        version
    }

    fn shell_path(&self, known: &mut Known) -> String {
        if let Some((path, at)) = &known.shell_path
            && at.elapsed() < SHELL_AGAIN
        {
            return path.clone();
        }
        let path = self.places.shell.as_ref().and_then(|shell| {
            let mut command = spawn::command(shell, None);
            command
                .args(["-l", "-i", "-c", "/usr/bin/printenv PATH"])
                .current_dir(&self.places.home);
            let said = proc::output(command, ANSWER, 1 << 20).ok()?;
            // What the shell's own files print comes before it.
            Some(said.lines().next_back()?.to_string())
        });
        let path = path.unwrap_or_default();
        known.shell_path = Some((path.clone(), Instant::now()));
        path
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn real(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// `claude` in each folder of a `PATH`. An entry that is not a full path is
/// passed over: what it holds depends on the folder one is in.
fn claudes(path: &str) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("claude"))
        .collect()
}
