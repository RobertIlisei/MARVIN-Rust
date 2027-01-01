//! The guard of `graphify update`: a refused shrink is seen, retried once when
//! source files are gone, and told to the next graph answer. Also what the
//! graph cannot know yet: source files changed after it was built.

use marvin_base::spawn::StartAsync as _;
use std::collections::HashSet;
use std::fs::File;
use std::future::Future;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use regex::Regex;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::exec::{self, Run};
use crate::gate::Running;
use crate::graphify::{MISSING_HINT, VIZ_LIMIT};
use crate::path::join;
use crate::steps;
use crate::text::{self, Place};
use crate::{Graph, set_background_priority};

/// Output kept per run: the refusal is printed once, near the end.
const CAPTURE_CAP: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Shrink,
    Other,
}

impl Refusal {
    fn name(self) -> &'static str {
        match self {
            Refusal::Shrink => "shrink",
            Refusal::Other => "other",
        }
    }
}

macro_rules! matches_re {
    ($pattern:expr, $text:expr) => {{
        static RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($pattern).ok());
        RE.as_ref().is_some_and(|r| r.is_match($text))
    }};
}

pub fn detect_refusal(text: &str) -> Option<Refusal> {
    if !matches_re!(r"(?i)Refusing to overwrite\s+(—|–|-)", text) {
        return None;
    }
    let shrink = matches_re!(
        r"(?i)new graph has [0-9]+ nodes but existing graph\.json has [0-9]+",
        text
    );
    let semantic = matches_re!(r"(?i)saved semantic", text);
    Some(if shrink && !semantic {
        Refusal::Shrink
    } else {
        Refusal::Other
    })
}

fn is_source(path: &str) -> bool {
    matches_re!(
        r"(?i)\.(?:tsx?|jsx?|mjs|cjs|py|swift|go|rs|java|kts?|rb|php|c|h|cc|cpp|hpp|cs|scala|sql|tf|hcl|vue|svelte|sh|dart|lua|ex|exs|zig)$",
        path
    )
}

fn read_slice(path: &str, from: u64, length: u64) -> String {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(from))?;
        let mut out = Vec::new();
        file.take(length).read_to_end(&mut out)?;
        Ok(out)
    };
    String::from_utf8_lossy(&read().unwrap_or_default()).into_owned()
}

/// The commit the saved graph was built from.
pub fn built_commit(work_dir: &str) -> Option<String> {
    static REPORT: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"Built from commit: `([0-9a-f]{7,40})`").ok());
    static GRAPH: LazyLock<Option<Regex>> = LazyLock::new(|| {
        Regex::new(&format!(
            r#""built_at_commit"{ws}*:{ws}*"([0-9a-f]{{7,40}})""#,
            ws = marvin_base::js::WS
        ))
        .ok()
    });
    let find = |re: &LazyLock<Option<Regex>>, text: String| {
        re.as_ref()?
            .captures(&text)?
            .get(1)
            .map(|m| m.as_str().to_string())
    };
    let out = join(work_dir, "graphify-out");
    if let Some(found) = find(&REPORT, read_slice(&join(&out, "GRAPH_REPORT.md"), 0, 4096)) {
        return Some(found);
    }
    let graph = join(&out, "graph.json");
    let size = std::fs::metadata(&graph).ok()?.len();
    find(&GRAPH, read_slice(&graph, 0, 8192))
        .or_else(|| find(&GRAPH, read_slice(&graph, size.saturating_sub(8192), 8192)))
}

/// Tracked source files deleted or renamed away since the graph was built.
pub async fn deleted_sources(env: &[(String, String)], work_dir: &str) -> Vec<String> {
    let base = built_commit(work_dir);
    let run = |reference: String| async move {
        // `-z`: a quoted non-ASCII name would not look like a source file (the
        // original's fault).
        let args = [
            "-C",
            work_dir,
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--diff-filter=DR",
            &reference,
        ]
        .map(String::from);
        exec::run(Run {
            timeout: Duration::from_secs(15),
            max_buffer: 4 * 1024 * 1024,
            ..Run::new("git", &args, env)
        })
        .await
        .map(|o| o.stdout)
    };
    let out = match run(base.clone().unwrap_or_else(|| "HEAD".into())).await {
        Ok(out) => out,
        // The recorded commit may be gone: the working tree against HEAD.
        Err(_) if base.is_some() => run("HEAD".into()).await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let mut fields = out.split('\0');
    let mut gone = Vec::new();
    while let Some(status) = fields.next().filter(|s| !s.is_empty()) {
        let Some(path) = fields.next() else { break };
        if status.starts_with('R') {
            fields.next();
        }
        if (status.starts_with('D') || status.starts_with('R')) && is_source(path) {
            gone.push(path.to_string());
        }
    }
    gone
}

const EDITED_SHOWN: usize = 5;

/// Says which source files of `tree` changed after the graph of `graph_root`
/// was written; nothing when it is up to date or that cannot be told.
pub async fn edited_note(env: &[(String, String)], graph_root: &str, tree: &str) -> Option<String> {
    let _step = steps::time("edited-note");
    let written = std::fs::metadata(join(graph_root, "graphify-out/graph.json"))
        .and_then(|m| m.modified())
        .ok()?;
    // A new checkout gives every file a new time: only what differs from the
    // commit the graph was built from can be unknown to it.
    let changed = match built_commit(graph_root) {
        Some(commit) => {
            let args = [
                "diff",
                "--name-only",
                "--relative",
                "-z",
                &commit,
                "--",
                ".",
            ]
            .map(String::from);
            let run = Run {
                cwd: Some(tree),
                timeout: Duration::from_secs(10),
                max_buffer: 16 * 1024 * 1024,
                ..Run::new("git", &args, env)
            };
            match exec::run(run).await {
                Ok(out) => Some(
                    out.stdout
                        .split('\0')
                        .map(str::to_string)
                        .collect::<HashSet<_>>(),
                ),
                // The commit is gone from the history: the times alone.
                Err(_) => None,
            }
        }
        None => None,
    };
    let args = ["ls-files", "-z", "-o", "--exclude-standard"].map(String::from);
    let new: HashSet<String> = match &changed {
        None => HashSet::new(),
        Some(_) => exec::run(Run {
            cwd: Some(tree),
            timeout: Duration::from_secs(10),
            max_buffer: 16 * 1024 * 1024,
            ..Run::new("git", &args, env)
        })
        .await
        .map(|out| out.stdout.split('\0').map(str::to_string).collect())
        .unwrap_or_default(),
    };
    let files = text::files(env, tree).await;
    let real_tree = std::fs::canonicalize(tree).ok()?;
    let mut edited: Vec<&str> = files
        .iter()
        .filter(|f| {
            changed
                .as_ref()
                .is_none_or(|c| c.contains(*f) || new.contains(*f))
        })
        .filter(|f| is_source(f))
        .filter(|f| match text::place(&real_tree, f) {
            Place::Here(_, meta) => meta.modified().map_or(true, |at| at > written),
            // The graph still lists its symbols.
            Place::Gone => true,
            Place::Elsewhere => false,
        })
        .map(String::as_str)
        .collect();
    if edited.is_empty() {
        return None;
    }
    edited.sort_unstable();
    let shown = edited[..edited.len().min(EDITED_SHOWN)].join(", ");
    let more = if edited.len() > EDITED_SHOWN {
        format!(" and {} more", edited.len() - EDITED_SHOWN)
    } else {
        String::new()
    };
    Some(format!(
        "(the graph is older than {} changed source file(s): {shown}{more}; symbols added, moved or removed there may be missing or at another line)",
        edited.len()
    ))
}

fn note_text(kind: Refusal, deleted: bool) -> &'static str {
    if kind == Refusal::Shrink && !deleted {
        "(graph may be stale: the last `graphify update` refused to overwrite graph.json because the rebuild had fewer nodes and git shows no deleted source files; callers or symbols that no longer exist may still be listed)"
    } else {
        "(graph may be stale: the last `graphify update` refused to overwrite graph.json; it keeps the previous build, so recent deletions are still listed — a full rebuild is `graphify update . --force`)"
    }
}

async fn drain(pipe: Option<impl AsyncRead + Unpin>, into: Arc<Mutex<Vec<u8>>>) {
    let Some(mut pipe) = pipe else { return };
    let mut chunk = [0u8; 4096];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        let mut held = into.lock().unwrap_or_else(|e| e.into_inner());
        held.extend_from_slice(&chunk[..n]);
        let over = held.len().saturating_sub(CAPTURE_CAP);
        held.drain(..over);
    }
}

/// How one `graphify update` is started.
#[derive(Debug, Clone)]
pub struct Update {
    pub bin: String,
    pub work_dir: String,
    /// The watchdog's run: its own process group, a low priority.
    pub background: bool,
}

struct Ran {
    output: String,
}

/// The program could not be started.
struct NotStarted {
    missing: bool,
}

impl Graph {
    fn spawn_update(
        &self,
        update: &Update,
        force: bool,
    ) -> Result<impl Future<Output = Ran> + Send + use<>, NotStarted> {
        let mut env = self.graphify_env();
        // graph.html takes time and is read by nobody until the app's pane asks
        // for it: `routes::html` has it made then.
        env.retain(|(k, _)| k != VIZ_LIMIT);
        env.push((VIZ_LIMIT.into(), "0".into()));
        if force {
            env.retain(|(k, _)| k != "GRAPHIFY_FORCE");
            env.push(("GRAPHIFY_FORCE".into(), "1".into()));
        }
        let args = ["update".to_string(), update.work_dir.clone()];
        let mut command = exec::command(&update.bin, &args, &env);
        command
            .current_dir(&update.work_dir)
            .stdin(std::process::Stdio::null());
        if update.background {
            command.process_group(0);
        }
        let mut child = command.start().map_err(|e| NotStarted {
            missing: e.kind() == std::io::ErrorKind::NotFound,
        })?;
        if update.background {
            set_background_priority(child.id());
        }
        let out: Arc<Mutex<Vec<u8>>> = Arc::default();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        Ok(async move {
            tokio::join!(drain(stdout, out.clone()), drain(stderr, out.clone()));
            let _ = child.wait().await;
            let held = out.lock().unwrap_or_else(|e| e.into_inner());
            Ran {
                output: String::from_utf8_lossy(&held).into_owned(),
            }
        })
    }

    fn missing_hint(&self, missing: bool, who: &str) {
        if missing && self.warn_once("missing-graphify") {
            eprintln!("[{who}] {MISSING_HINT}");
        }
    }

    /// Start `graphify update`; what is returned ends after the forced retry,
    /// so the gate keeps its slot for both.
    pub fn guarded_update(self: &Arc<Self>, update: Update, who: &'static str) -> Option<Running> {
        let first = match self.spawn_update(&update, false) {
            Ok(first) => first,
            Err(error) => {
                self.missing_hint(error.missing, who);
                return None;
            }
        };
        let graph = self.clone();
        Some(Box::pin(async move {
            let ran = first.await;
            let dir = update.work_dir.clone();
            let Some(kind) = detect_refusal(&ran.output) else {
                graph.clear_stale_note(&dir);
                return;
            };
            let gone = if kind == Refusal::Shrink {
                deleted_sources(&graph.env, &dir).await
            } else {
                Vec::new()
            };
            if kind == Refusal::Shrink && !gone.is_empty() {
                eprintln!(
                    "[graphify-refresh] update refused to shrink graph.json; {} tracked source file(s) deleted or renamed (e.g. {}) — retrying once with GRAPHIFY_FORCE=1 in {dir}",
                    gone.len(),
                    gone[0]
                );
                if let Ok(second) = graph.spawn_update(&update, true)
                    && detect_refusal(&second.await.output).is_none()
                {
                    graph.clear_stale_note(&dir);
                    return;
                }
            }
            eprintln!(
                "[graphify-refresh] update refused to overwrite graph.json in {dir}; graph stays at the previous build ({}, deleted sources: {})",
                kind.name(),
                gone.len()
            );
            graph.set_stale_note(&dir, note_text(kind, !gone.is_empty()));
        }))
    }
}
