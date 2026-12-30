//! ADR-0030, ADR-0012: the programs a repository names in its own
//! configuration. A project can arrive with its own `.git` folder, so that
//! configuration is foreign text. MARVIN's git runs none of them when it only
//! reads. A program from the user's own configuration, such as Git LFS, stays.
//!
//! [`crate::spawn`] asks here before every git it starts, so no call can be
//! forgotten. What git reads is set by the environment, which its submodules
//! get too, and the arguments stay what the caller wrote.

#![allow(clippy::disallowed_methods)] // The questions to git asked from within `spawn`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use crate::spawn::find_program;

/// The commands that only look, and `update-index`, with which MARVIN keeps an
/// index of its own. `config` is not here, it runs nothing. Nor is
/// `hash-object`: a rewind asks it for the id that a commit gave a file, and
/// both have to use the same filter.
const READS: &[&str] = &[
    "annotate",
    "blame",
    "cat-file",
    "check-attr",
    "describe",
    "diff",
    "diff-files",
    "diff-index",
    "diff-tree",
    "for-each-ref",
    "grep",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "merge-tree",
    "name-rev",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "status",
    "update-index",
];
/// The reads that go into the submodules.
const INTO_SUBMODULES: &[&str] = &["diff", "diff-files", "diff-index", "status"];
/// The settings that name a program for a fetch, which a read starts when an
/// object is missing.
const FETCH_WORDS: &[&str] = &[
    "askpass",
    "credential",
    "gitproxy",
    "protocol",
    "sshcommand",
    "uploadpack",
    "vcs",
];
/// Git says it in milliseconds. It waits for ever when the repository includes a
/// pipe, and the caller, which can be the engine's own thread, waits with it.
const PATIENCE: Duration = Duration::from_secs(3);
const MAX_CONFIG: u64 = 1024 * 1024;
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
const MAX_INDEXES: usize = 256;
/// How long an answer about the same text holds. Only a change in the user's
/// own configuration can come late.
const KEPT: Duration = Duration::from_secs(10);

/// A git command line.
struct Call<'a> {
    program: PathBuf,
    /// The options before the command, as written.
    globals: Vec<&'a OsStr>,
    name: &'a str,
    args: Vec<&'a OsStr>,
}

impl<'a> Call<'a> {
    /// None for anything but git, and for a git without a command.
    fn of(command: &'a Command) -> Option<Self> {
        let mut args = command.get_args();
        let mut program = PathBuf::from(command.get_program());
        if program.ends_with("nice") {
            args.by_ref().find(|a| *a == "git")?;
            let path = set_for(command, "PATH").map(OsStr::to_os_string);
            let path = path.or_else(|| std::env::var_os("PATH"));
            program = find_program("git", path.unwrap_or_default())?;
        } else if !program.ends_with("git") {
            return None;
        }
        let mut globals = Vec::new();
        while let Some(arg) = args.next() {
            if !arg.as_bytes().starts_with(b"-") {
                return Some(Call {
                    program,
                    globals,
                    name: arg.to_str().unwrap_or_default(),
                    args: args.collect(),
                });
            }
            globals.push(arg);
            let takes_the_next = [
                "-C",
                "-c",
                "--git-dir",
                "--work-tree",
                "--namespace",
                "--config-env",
                "--attr-source",
            ];
            if takes_the_next.iter().any(|o| arg == *o) {
                globals.extend(args.next());
            }
        }
        None
    }

    fn reads(&self) -> bool {
        let first = self.args.first().and_then(|a| a.to_str());
        match (self.name, first) {
            // A list of the stashes is a log, and a worktree is looked through
            // before it is removed.
            ("stash", Some("list")) | ("worktree", Some("remove")) => true,
            (name, _) => READS.contains(&name),
        }
    }

    /// The folder git starts in.
    fn dir(&self, from: &Path) -> PathBuf {
        let mut dir = from.to_path_buf();
        for pair in self.globals.windows(2) {
            if pair[0] == "-C" {
                dir.push(pair[1]);
            }
        }
        dir
    }

    /// The folder of the repository, where the call names one.
    fn git_dir(&self, command: &Command, dir: &Path) -> Option<PathBuf> {
        let after = |at: usize| self.globals.get(at + 1).copied();
        let named = self.globals.iter().enumerate().find_map(|(at, a)| {
            let joined = a.as_bytes().strip_prefix(b"--git-dir=");
            let joined = joined.map(OsStr::from_bytes);
            joined.or_else(|| (*a == "--git-dir").then(|| after(at)).flatten())
        });
        let named = named.or_else(|| set_for(command, "GIT_DIR"))?;
        Some(dir.join(named))
    }

    /// The caller asked for no hooks: MARVIN's own merges and rewinds.
    fn without_hooks(&self) -> bool {
        self.globals
            .iter()
            .any(|a| *a == "core.hooksPath=/dev/null")
    }

    /// A patch passes through `diff.external`, `diff.<name>.command` and
    /// `diff.<name>.textconv`, which only these two options switch off.
    fn lacks(&self) -> Option<&'static str> {
        let options = || {
            let before_paths = self.args.iter().take_while(|a| **a != "--");
            before_paths.filter_map(|a| a.to_str())
        };
        let starts = |names: &[&str]| options().any(|a| names.iter().any(|n| a.starts_with(n)));
        let patch = starts(&["-p", "-u", "-U", "--patch", "--unified", "--binary"])
            || starts(&[
                "--word-diff",
                "--color-words",
                "--cc",
                "--dd",
                "--remerge-diff",
            ])
            || starts(&["-S", "-G", "-L", "--ext-diff", "--textconv"])
            || options().any(|a| a == "-c");
        let listed = starts(&["--name-", "--numstat", "--shortstat", "--stat", "--raw"])
            || starts(&["--no-patch", "--summary", "--quiet"])
            || options().any(|a| a == "-s");
        let shows = match self.name {
            "diff" | "show" => patch || !listed,
            // These list the names when nothing else is asked for.
            "diff-files" | "diff-index" | "diff-tree" | "log" => patch,
            "annotate" | "blame" => true,
            _ => false,
        };
        let has = |name: &str| options().any(|a| a == name);
        if !shows {
            None
        } else if !has("--no-textconv") {
            Some("--no-textconv")
        } else if !has("--no-ext-diff") && !matches!(self.name, "annotate" | "blame") {
            Some("--no-ext-diff")
        } else {
            None
        }
    }
}

/// What the caller set, which is all that can be seen of an environment.
fn set_for<'a>(command: &'a Command, name: &str) -> Option<&'a OsStr> {
    let set = command.get_envs().find(|(n, _)| *n == name);
    set.and_then(|(_, value)| value)
}

/// What the configuration files of a repository say, in one lower-case text.
/// The names in them cannot be written in another way, so a word that is not
/// there names no setting.
#[derive(Default)]
struct Texts(Vec<u8>);

impl Texts {
    fn add(&mut self, file: &Path) -> io::Result<()> {
        let Ok(meta) = std::fs::metadata(file) else {
            return Ok(());
        };
        if !meta.is_file() || meta.len() > MAX_CONFIG {
            return Err(io::Error::other(format!(
                "{} is no configuration that git can be trusted with",
                file.display()
            )));
        }
        self.0.extend(std::fs::read(file)?.to_ascii_lowercase());
        self.0.push(b'\n');
        Ok(())
    }

    fn count(&self, word: &str) -> usize {
        let (text, word) = (&self.0, word.as_bytes());
        text.windows(word.len()).filter(|w| *w == word).count()
    }

    fn has(&self, word: &str) -> bool {
        self.count(word) > 0
    }

    /// Only git can say what a file that includes another means, or which name
    /// a program has.
    fn asks_git(&self) -> bool {
        ["include", "driver", "program", "defaultkey", "lfs"]
            .iter()
            .any(|w| self.has(w))
            || self.count("filter") > self.count("partialclonefilter")
            || self.count("hook") > self.count("hookspath")
    }

    fn names_a_fetch_program(&self) -> bool {
        FETCH_WORDS.iter().any(|w| self.has(w))
    }
}

/// What to set for a call: configuration in order, and whether it may fetch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Settings {
    config: Vec<(String, String)>,
    no_fetch: bool,
}

/// `(is the repository's, name, value)`, in the order git reads them.
type Entries = Vec<(bool, String, String)>;

/// The rest of a call that a question to git is asked with.
struct Asker<'a> {
    program: &'a Path,
    globals: Vec<&'a OsStr>,
    env: Vec<(&'a OsStr, Option<&'a OsStr>)>,
    dir: PathBuf,
}

impl<'a> Asker<'a> {
    /// The same for a submodule, which is a repository of its own.
    fn within(&self, dir: &Path) -> Asker<'a> {
        const OF_THE_CALL: [&str; 4] = [
            "GIT_COMMON_DIR",
            "GIT_DIR",
            "GIT_INDEX_FILE",
            "GIT_WORK_TREE",
        ];
        let env = self.env.iter().copied();
        Asker {
            program: self.program,
            globals: Vec::new(),
            env: env
                .filter(|(name, _)| OF_THE_CALL.iter().all(|n| name != n))
                .collect(),
            dir: dir.to_path_buf(),
        }
    }

    fn ask(&self, args: &[&OsStr]) -> io::Result<Vec<u8>> {
        let mut command = Command::new(self.program);
        command
            .arg0("git")
            .current_dir(&self.dir)
            .args(&self.globals)
            .args(["-c", "core.fsmonitor=false"])
            .args(args);
        for (name, value) in &self.env {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = {
            let _alone = crate::spawn::alone();
            command.spawn()?
        };
        let (send, receive) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut kept = Vec::new();
                let read = out.take(MAX_ANSWER).read_to_end(&mut kept);
                let _ = send.send(read.map(|_| kept));
            });
        }
        let answer = receive.recv_timeout(PATIENCE);
        if answer.is_err() {
            let _ = child.kill();
        }
        let ended = child.wait()?;
        match answer {
            Ok(answer) if ended.success() => answer,
            _ => Err(no_answer()),
        }
    }

    /// The configuration as `(is the repository's, name, value)`.
    fn config(&self) -> io::Result<Entries> {
        let list = ["config", "--list", "--show-scope", "--includes", "-z"];
        let said = self.ask(&list.map(OsStr::new))?;
        let mut fields = said.split(|b| *b == 0);
        let mut out = Vec::new();
        while let (Some(scope), Some(entry)) = (fields.next(), fields.next()) {
            let foreign = matches!(scope, b"local" | b"worktree");
            let mut parts = entry.splitn(2, |b| *b == b'\n');
            let name = parts.next().unwrap_or_default();
            // A name that cannot be repeated cannot be switched off.
            let name = match std::str::from_utf8(name) {
                Ok(name) => name.to_string(),
                Err(_) if !foreign => continue,
                Err(e) => return Err(io::Error::new(io::ErrorKind::InvalidData, e)),
            };
            let value = String::from_utf8_lossy(parts.next().unwrap_or(b"true"));
            out.push((foreign, name, value.into_owned()));
        }
        Ok(out)
    }
}

/// `filter.lfs.clean` as section, name and setting.
fn parts(key: &str) -> Option<(&str, &str, &str)> {
    let (section, rest) = key.split_once('.')?;
    let (name, setting) = rest.rsplit_once('.').unwrap_or(("", rest));
    Some((section, name, setting))
}

/// The settings that keep a reading git from the programs in `config`: the
/// user's own value where there is one, and otherwise none.
fn without_programs(config: &Entries, reads: bool) -> Settings {
    let users = |key: &str| {
        let mut own = config.iter().rev().filter(|(foreign, ..)| !foreign);
        own.find(|(_, k, _)| k == key).map(|(.., v)| v.clone())
    };
    let mut set: BTreeMap<String, String> = BTreeMap::new();
    let mut no_fetch = false;
    let mut lfs_is_changed = false;
    for (_, key, _) in config.iter().filter(|(foreign, ..)| *foreign) {
        let Some((section, name, setting)) = parts(key) else {
            continue;
        };
        if section == "hook" {
            set.insert(format!("hook.{name}.enabled"), "false".into());
        }
        if !reads {
            continue;
        }
        no_fetch |= FETCH_WORDS.iter().any(|w| section == *w || setting == *w);
        match (section, setting) {
            ("filter", "clean" | "smudge" | "process" | "required") => {
                let own = |s: &str| users(&format!("filter.{name}.{s}")).unwrap_or_default();
                // Empty is no filter; one that is required would then fail.
                // An empty `process` is no filter either, also where the user
                // has a `clean`: a setting cannot be taken back.
                let process = format!("filter.{name}.process");
                let named = config
                    .iter()
                    .any(|(foreign, k, _)| *foreign && *k == process);
                let off = named && own("process").is_empty();
                let required = match own("required") {
                    its if !off && !its.is_empty() => its,
                    _ => "false".into(),
                };
                set.insert(key.clone(), own(setting));
                set.insert(format!("filter.{name}.required"), required);
            }
            // A driver that fails leaves a conflict, which is the user's.
            ("merge", "driver") => {
                set.insert(key.clone(), users(key).unwrap_or_else(|| "false".into()));
            }
            ("gpg", "program" | "defaultkeycommand") => {
                set.insert(key.clone(), users(key).unwrap_or_else(|| "false".into()));
            }
            // Git LFS starts these by itself.
            ("lfs", "clean" | "smudge" | "path" | "standalonetransferagent") => {
                lfs_is_changed = true;
            }
            _ => {}
        }
    }
    if lfs_is_changed {
        for (_, key, value) in config {
            if let Some(("filter", name, "clean" | "smudge" | "process")) = parts(key)
                && value.contains("git-lfs")
            {
                set.insert(key.clone(), String::new());
                set.insert(format!("filter.{name}.required"), "false".into());
            }
        }
    }
    Settings {
        config: set.into_iter().collect(),
        no_fetch,
    }
}

/// The submodules in the index of the checkout `top`, whether they are checked
/// out or not. An entry of one holds the mode 160000; an index in two files
/// keeps some in the other one.
fn submodules(asker: &Asker, top: &Path, index: &Path) -> io::Result<Vec<PathBuf>> {
    type Stamp = (u64, u64, i64, i64, u64);
    type Seen = HashMap<PathBuf, (Stamp, Vec<PathBuf>)>;
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Mutex::default);
    let Ok(meta) = std::fs::metadata(index) else {
        return Ok(Vec::new());
    };
    if !meta.is_file() {
        return Err(io::Error::other("the index is no file"));
    }
    let stamp = (
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.len(),
    );
    let seen = || SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, found)) = seen().get(index)
        && *at == stamp
    {
        return Ok(found.clone());
    }
    let bytes = std::fs::read(index)?;
    let marks = [*b"\x00\x00\xe0\x00", *b"link"];
    let mut found = Vec::new();
    if bytes.windows(4).any(|w| marks.iter().any(|m| w == m)) {
        let list = ["ls-files", "--stage", "-z"].map(OsStr::new);
        let listed = asker.ask(&[&[OsStr::new("-C"), top.as_os_str()], &list[..]].concat())?;
        for entry in listed.split(|b| *b == 0) {
            if let Some(entry) = entry.strip_prefix(b"160000 ")
                && let Some(tab) = entry.iter().position(|b| *b == b'\t')
            {
                found.push(top.join(OsStr::from_bytes(&entry[tab + 1..])));
            }
        }
    }
    let mut seen = seen();
    // A checkpoint has an index of its own, each time another.
    if seen.len() >= MAX_INDEXES {
        seen.clear();
    }
    seen.insert(index.to_path_buf(), (stamp, found.clone()));
    Ok(found)
}

/// A pointer that git follows, read as git reads it.
fn pointed(from: &Path, prefix: &[u8]) -> Option<PathBuf> {
    let text = std::fs::read(from).ok()?;
    let mut named = text.strip_prefix(prefix)?;
    while let [rest @ .., b'\n' | b'\r'] = named {
        named = rest;
    }
    Some(from.parent()?.join(OsStr::from_bytes(named)))
}

/// The folder of the repository checked out at `at` and the one it shares with
/// its other checkouts.
fn repository(at: &Path) -> Option<(PathBuf, PathBuf)> {
    let git = at.join(".git");
    let meta = std::fs::metadata(&git).ok()?;
    let own = if meta.is_file() {
        pointed(&git, b"gitdir: ")?
    } else {
        git
    };
    let common = shared(&own);
    Some((own, common))
}

fn shared(own: &Path) -> PathBuf {
    let file = own.join("commondir");
    let is = std::fs::metadata(&file).is_ok_and(|m| m.is_file());
    let common = is.then(|| pointed(&file, b"")).flatten();
    common.unwrap_or_else(|| own.to_path_buf())
}

/// The folders whose configuration git may use when it starts in `dir`, as
/// `(checkout, its own folder, the shared one)`: each checkout or bare
/// repository on the way up, since git passes over a `.git` that is none.
fn places(dir: &Path) -> Vec<(PathBuf, PathBuf, PathBuf)> {
    // Git goes up from where it really is.
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let found = dir.ancestors().filter_map(|at| {
        let bare = || {
            let is = at.join("HEAD").is_file() && at.join("objects").is_dir();
            is.then(|| (at.to_path_buf(), shared(at)))
        };
        let (own, common) = repository(at).or_else(bare)?;
        Some((at.to_path_buf(), own, common))
    });
    found.collect()
}

/// What git said, or could not say, about a configuration text.
struct Answer {
    at: Instant,
    text: Vec<u8>,
    entries: Option<Entries>,
}

/// [`Asker::config`], kept for a while under the text it came from. So is that
/// git did not say it in time: the caller waits here, and not once per call.
fn configuration(asker: &Asker, texts: &Texts) -> io::Result<Entries> {
    static ANSWERS: LazyLock<Mutex<HashMap<PathBuf, Answer>>> = LazyLock::new(Mutex::default);
    let answers = || ANSWERS.lock().unwrap_or_else(PoisonError::into_inner);
    let of = |entries: &Option<Entries>| entries.clone().ok_or_else(no_answer);
    if let Some(answer) = answers().get(&asker.dir)
        && answer.at.elapsed() < KEPT
        && answer.text == texts.0
    {
        return of(&answer.entries);
    }
    let entries = asker.config().ok();
    let said = of(&entries);
    // What an included file says can change by itself.
    if entries.is_none() || !texts.has("include") {
        let mut answers = answers();
        answers.retain(|_, answer| answer.at.elapsed() < KEPT);
        let answer = Answer {
            at: Instant::now(),
            text: texts.0.clone(),
            entries,
        };
        answers.insert(asker.dir.clone(), answer);
    }
    said
}

fn no_answer() -> io::Error {
    io::Error::other("git could not say what this repository's configuration names")
}

/// Looks through the configuration of the repository and its submodules.
fn look(command: &Command, call: &Call) -> io::Result<Settings> {
    let asker = Asker {
        program: &call.program,
        globals: call.globals.clone(),
        env: command.get_envs().collect(),
        dir: match command.get_current_dir() {
            Some(dir) => dir.to_path_buf(),
            None => std::env::current_dir()?,
        },
    };
    let start = call.dir(&asker.dir);
    let mut found = places(&start);
    if let Some(own) = call.git_dir(command, &start) {
        let common = shared(&own);
        found.push((start, own, common));
    }
    let named_index = set_for(command, "GIT_INDEX_FILE");
    let mut entries = Vec::new();
    let mut no_fetch = false;
    let mut seen = HashSet::new();
    let mut waiting = vec![(asker, found)];
    while let Some((asker, found)) = waiting.pop() {
        let mut texts = Texts::default();
        for (top, own, common) in &found {
            texts.add(&common.join("config"))?;
            texts.add(&own.join("config.worktree"))?;
            if !INTO_SUBMODULES.contains(&call.name) {
                continue;
            }
            let index = match named_index.filter(|_| seen.is_empty()) {
                Some(named) => top.join(named),
                None => own.join("index"),
            };
            for sub in submodules(&asker, top, &index)? {
                if seen.insert(sub.clone())
                    && let Some((own, common)) = repository(&sub)
                {
                    waiting.push((asker.within(&sub), vec![(sub, own, common)]));
                }
            }
        }
        no_fetch |= texts.names_a_fetch_program();
        if texts.asks_git() {
            entries.extend(configuration(&asker, &texts)?);
        }
    }
    let mut settings = without_programs(&entries, call.reads());
    settings.no_fetch |= no_fetch;
    Ok(settings)
}

/// The file filters that `command`, a read, does without: only the repository
/// names them. What such a read would store of a file under one of them is not
/// what the user's git stores.
pub fn filters_left_out(command: &Command) -> io::Result<HashSet<String>> {
    let Some(call) = Call::of(command) else {
        return Ok(HashSet::new());
    };
    let set = look(command, &call)?.config;
    let off = set.iter().filter(|(_, value)| value.is_empty());
    let names = off.filter_map(|(key, _)| match parts(key) {
        Some(("filter", name, "clean" | "process")) => Some(name.to_string()),
        _ => None,
    });
    Ok(names.collect())
}

/// What every git gets before it starts. An error means that it must not.
pub(crate) fn keep_out(command: &mut Command) -> io::Result<()> {
    let Some(call) = Call::of(command) else {
        return Ok(());
    };
    let reads = call.reads();
    if let Some(option) = call.lacks().filter(|_| reads) {
        let name = call.name;
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("git {name} without {option} could run a program the repository names"),
        ));
    }
    let mut set = Settings::default();
    if reads || call.without_hooks() {
        set = look(command, &call)?;
    }
    if reads && set.no_fetch {
        command.env("GIT_NO_LAZY_FETCH", "1");
    }
    if reads && !set.config.is_empty() {
        // What a look without the filters finds is not to be kept.
        command.env("GIT_OPTIONAL_LOCKS", "0");
    }
    // A program too, for every look at the files, also before a commit.
    set.config.push(("core.fsmonitor".into(), "false".into()));
    if reads {
        set.config
            .push(("core.hooksPath".into(), "/dev/null".into()));
        set.config
            .push(("log.showSignature".into(), "false".into()));
        // Otherwise a patch starts a git of its own in the submodule, which
        // does not get the two options.
        set.config.push(("diff.submodule".into(), "short".into()));
    }
    let given = set_for(command, "GIT_CONFIG_COUNT")
        .and_then(|count| count.to_str()?.parse::<usize>().ok())
        .unwrap_or(0);
    command.env("GIT_CONFIG_COUNT", (given + set.config.len()).to_string());
    for (at, (name, value)) in (given..).zip(set.config) {
        command.env(format!("GIT_CONFIG_KEY_{at}"), name);
        command.env(format!("GIT_CONFIG_VALUE_{at}"), value);
    }
    Ok(())
}
