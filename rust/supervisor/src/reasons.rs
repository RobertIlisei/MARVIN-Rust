//! What may wake the supervisor beside a turn's end and a card (step 2.2 of
//! the mandate plan), and what already did. All of it is decided here, by code
//! and from what is stored; no model looks for work.
//!
//! One file per project, `wakes.json`: the state each reason last had, when
//! each source woke it, and what still waits. So a restart repeats no wake,
//! starts no hour anew and loses nothing that was queued or cut off.

use std::sync::Arc;
use std::time::Duration;

use marvin_base::{fsx, json};
use marvin_policy::read_git::READ_GIT_ARGS;
use marvin_trees::git::Opts;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::util::{lock, str_of, warn, write_private};

const FILE: &str = "wakes.json";
const HOUR_MS: i64 = 3_600_000;
/// Longer than a status of a large tree takes, shorter than anyone waits.
const LOOK_LIMIT: Duration = Duration::from_secs(10);
const MAX_NAMES: usize = 20;
/// How long a tab may be silent over uncommitted work.
pub const SILENT_MS: u64 = 30 * 60_000;

/// One source of wakes with its own limits.
#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    pub trigger: &'static str,
    pub per_hour: usize,
    /// Between two wakes about the same tab or branch.
    pub cooldown_ms: i64,
}

pub const SOURCES: [Source; 5] = [
    Source {
        trigger: "silent",
        per_hour: 6,
        cooldown_ms: HOUR_MS,
    },
    Source {
        trigger: "unqueued",
        per_hour: 6,
        cooldown_ms: HOUR_MS,
    },
    Source {
        trigger: "merge-failed",
        per_hour: 6,
        cooldown_ms: 10 * 60_000,
    },
    Source {
        trigger: "job-ended",
        per_hour: 12,
        cooldown_ms: 5 * 60_000,
    },
    Source {
        trigger: "command-ended",
        per_hour: 6,
        cooldown_ms: 5 * 60_000,
    },
];

impl Source {
    pub fn of(trigger: &str) -> Option<&'static Source> {
        SOURCES.iter().find(|s| s.trigger == trigger)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Admit {
    Now,
    /// It woke the supervisor with this very state before.
    Seen,
    /// Over a limit until then.
    Later(i64),
}

fn empty() -> Value {
    json!({"version": 1, "seen": {}, "last": {}, "times": {}, "refs": [], "questions": [],
        // What the first call of its present session had to read.
        "session": {"base": 0}})
}

fn times(book: &Value, trigger: &str, now: i64) -> Vec<i64> {
    book["times"][trigger]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .filter(|at| *at > now - HOUR_MS)
        .collect()
}

impl Supervisor {
    /// Reads or changes the project's book. What changed is on the disk before
    /// this returns; a write that fails is said and what is held stays right.
    fn book<T>(&self, project: &str, f: impl FnOnce(&mut Value) -> T) -> T {
        let mut books = lock(&self.books);
        let book = books.entry(project.into()).or_insert_with(|| {
            let read = self.dir(project).map(|d| fsx::read_text(&d.join(FILE)));
            let mut book = empty();
            if let Some(Value::Object(kept)) =
                read.and_then(Result::ok).and_then(|t| json::parse(&t))
            {
                for (key, value) in kept {
                    // A field of another shape is as good as none.
                    if std::mem::discriminant(&book[&key]) == std::mem::discriminant(&value) {
                        book[&key] = value;
                    }
                }
            }
            book
        });
        let before = book.clone();
        let out = f(book);
        if *book != before {
            let saved = self
                .ensure_dir(project)
                .and_then(|dir| write_private(&dir.join(FILE), book, Value::is_object));
            if let Err(why) = saved {
                warn(&format!(
                    "[supervisor] what woke it could not be saved: {why}"
                ));
            }
        }
        out
    }

    /// Whether this state of a reason may wake the supervisor now. `Now` counts
    /// it, against the source's hour and the tab's own pause.
    pub(crate) fn admit(
        &self,
        project: &str,
        source: &Source,
        key: &str,
        signature: &str,
    ) -> Admit {
        let now = self.now_ms();
        self.book(project, |book| {
            if book["seen"][key] == signature {
                return Admit::Seen;
            }
            let cooled = book["last"][key]
                .as_i64()
                // A clock that went back must not hold a reason for ever.
                .filter(|at| *at <= now)
                .map_or(0, |at| at + source.cooldown_ms);
            let mut woke = times(book, source.trigger, now);
            woke.sort_unstable();
            let full = match woke.len().checked_sub(source.per_hour) {
                Some(over) => woke.get(over).map_or(0, |at| at + HOUR_MS),
                None => 0,
            };
            let free = cooled.max(full);
            if free > now {
                return Admit::Later(free);
            }
            woke.push(now);
            book["times"][source.trigger] = woke.into();
            book["last"][key] = now.into();
            book["seen"][key] = signature.into();
            Admit::Now
        })
    }

    /// Notes the state a reason has now. False: it had it already.
    pub(crate) fn first_seen(&self, project: &str, key: &str, signature: &str) -> bool {
        self.book(project, |book| {
            let new = book["seen"][key] != signature;
            book["seen"][key] = signature.into();
            new
        })
    }

    /// It did not reach a wake after all, so it may come again.
    pub(crate) fn unsee(&self, project: &str, key: &str) {
        self.book(project, |book| {
            if let Some(seen) = book["seen"].as_object_mut() {
                seen.shift_remove(key);
            }
        });
    }

    /// Whether the reason was counted with this state.
    pub(crate) fn seen(&self, project: &str, key: &str, signature: &str) -> bool {
        self.book(project, |book| book["seen"][key] == signature)
    }

    /// What waits for a wake or is in one now. `waiting` runs under the book's
    /// lock, so an older answer never overwrites a newer one; none changes
    /// nothing.
    pub(crate) fn keep_waiting(&self, project: &str, waiting: impl FnOnce() -> Option<Vec<Value>>) {
        self.book(project, |book| {
            if let Some(refs) = waiting() {
                book["refs"] = refs.into();
            }
        });
    }

    pub(crate) fn kept_waiting(&self, project: &str) -> Vec<Value> {
        self.book(project, |book| {
            book["refs"].as_array().cloned().unwrap_or_default()
        })
    }

    /// The questions tabs wait on. The engine holds them only in memory, so
    /// after a restart this is all that is left of them.
    pub(crate) fn keep_question(&self, project: &str, question: Value) {
        self.book(project, |book| {
            if let Some(all) = book["questions"].as_array_mut() {
                all.retain(|q| q["toolUse"] != question["toolUse"]);
                all.push(question);
            }
        });
    }

    pub(crate) fn drop_questions(&self, project: &str, gone: impl Fn(&Value) -> bool) {
        self.book(project, |book| {
            if let Some(all) = book["questions"].as_array_mut() {
                all.retain(|q| !gone(q));
            }
        });
    }

    pub(crate) fn kept_questions(&self, project: &str) -> Vec<Value> {
        self.book(project, |book| {
            book["questions"].as_array().cloned().unwrap_or_default()
        })
    }

    pub(crate) fn session_base(&self, project: &str) -> u64 {
        self.book(project, |book| {
            book["session"]["base"].as_u64().unwrap_or(0)
        })
    }

    pub(crate) fn keep_session_base(&self, project: &str, tokens: u64) {
        self.book(project, |book| book["session"] = json!({"base": tokens}));
    }

    /// Forgets what is about tabs and branches that are gone.
    pub(crate) fn prune_reasons(&self, project: &str) {
        let merge = self.read_merge(project);
        let commands = self.commands(project);
        let live = |key: &str| {
            let (kind, id) = key.split_once(':').unwrap_or_default();
            if kind == "merge" || kind == "conflict" {
                let all = |key: &str| merge[key].as_array().into_iter().flatten();
                return all("branches").any(|b| b["branch"] == id)
                    || all("known").any(|k| k["target"] == id);
            }
            if kind == "command" {
                return commands.iter().any(|(c, _)| c.id == id);
            }
            self.meta(project, id)
                .is_some_and(|m| !json::truthy(m.get("closedAt")))
        };
        self.book(project, |book| {
            for part in ["seen", "last"] {
                let kept: Map<String, Value> = book[part]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| live(key))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                book[part] = kept.into();
            }
        });
    }

    /// One look at a tree: one git call that takes no lock, with an end.
    async fn look(&self, cwd: &str, args: &[&str]) -> Result<String, String> {
        let mut all = READ_GIT_ARGS.to_vec();
        all.extend_from_slice(args);
        let opts = Opts {
            timeout: Some(LOOK_LIMIT),
            env: &[("GIT_OPTIONAL_LOCKS", "0")],
            ..Opts::default()
        };
        // The wait for a turn at git counts too.
        let git = self.followups.trees.git();
        let run = tokio::time::timeout(LOOK_LIMIT * 2, git.raw(cwd, &all, opts));
        match run.await {
            Ok(Ok(out)) => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
            Ok(Err(why)) if why.timed_out => Err("git did not answer in time".into()),
            Ok(Err(why)) => Err(why.message),
            Err(_) => Err("git did not answer in time".into()),
        }
    }

    /// The uncommitted work in a tab's tree: what it is like as one word, the
    /// first names and how many. `None`: the tree is clean.
    pub(crate) async fn uncommitted(
        &self,
        cwd: &str,
    ) -> Result<Option<(String, Vec<String>, usize)>, String> {
        let said = self
            .look(cwd, &["status", "--porcelain=v2", "--branch"])
            .await?;
        let changed: Vec<&str> = said
            .lines()
            .filter(|l| !l.starts_with("# ") && !l.starts_with("? .marvin/"))
            .collect();
        if changed.is_empty() {
            return Ok(None);
        }
        let head = said.lines().find(|l| l.starts_with("# branch.oid "));
        let state = json!([head, changed]);
        let names = changed.iter().take(MAX_NAMES).map(|l| name_in(l));
        Ok(Some((
            marvin_followups::supervisor::ledger::digest_args(&state),
            names.collect(),
            changed.len(),
        )))
    }

    /// A branch's commits that are on no other branch: the newest and how many.
    /// `None`: there are none, so it is merged or empty.
    pub(crate) async fn own_commits(
        &self,
        work_dir: &str,
        branch: &str,
    ) -> Result<Option<(String, usize)>, String> {
        let (own, reference) = (
            format!("--exclude={branch}"),
            format!("refs/heads/{branch}"),
        );
        let args = [
            "rev-list",
            "--max-count=100",
            &reference,
            "--not",
            &own,
            "--branches",
        ];
        let said = self.look(work_dir, &args).await?;
        let newest = said.lines().next().filter(|l| !l.is_empty());
        Ok(newest.map(|sha| (sha.to_string(), said.lines().count())))
    }

    /// Nothing will merge this branch by itself: no pass has it, holds it or
    /// has answered for it.
    pub(crate) fn unqueued(&self, project: &str, branch: &str) -> bool {
        if self.loops.running(project).contains(&"merge") {
            return false;
        }
        let merge = self.read_merge(project);
        let record = merge["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|b| b["branch"] == branch);
        let Some(record) = record else { return true };
        match str_of(record, "status") {
            // The next pass takes it up, while the user's yes still holds.
            "waiting" => self.active_authorisation(project).is_none(),
            // Told as a merge that failed.
            "skipped" => record["code"] != "conflict",
            // What came after the merge is git's to say.
            "merged" => true,
            _ => false,
        }
    }

    /// The merges that failed in the last day, newest last: the branch, when,
    /// and what was said. A target that is red by itself is one, as its own.
    pub(crate) fn failed_merges(&self, project: &str) -> Vec<Value> {
        let day = marvin_base::js::iso(self.now_ms() - 24 * HOUR_MS);
        let merge = self.read_merge(project);
        let all = |key: &str| merge[key].as_array().cloned().unwrap_or_default();
        let red = all("known").into_iter().filter(|k| k["ok"] == false);
        let red = red.map(|k| {
            json!({"branch": k["target"], "code": "target-red", "reason": k["reason"],
                "report": k["report"], "at": k["at"], "status": "failed"})
        });
        all("branches")
            .into_iter()
            .chain(red)
            .filter(|b| b["status"] == "failed" || b["code"] == "conflict")
            .filter(|b| str_of(b, "at") > day.as_str())
            .collect()
    }

    /// The open tab that works on `branch`.
    pub(crate) fn tab_of_branch(&self, project: &str, branch: &str) -> Option<String> {
        marvin_sessions::meta::list_session_metas(&self.data, project)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| !json::truthy(m.get("closedAt")))
            .find(|m| m.get("tree").is_some_and(|t| t["branch"] == branch))
            .and_then(|m| m.get("marvinSessionId")?.as_str().map(str::to_string))
    }

    /// The report a tab's last turn began with, when that was one of a
    /// background job. Reads the end of the transcript only.
    pub(crate) fn job_told(self: &Arc<Self>, project: &str, session: &str) -> Option<String> {
        use std::io::{Read, Seek, SeekFrom};
        const END: u64 = 8 * 1024 * 1024;
        let path = self.data.session_file(project, session)?;
        let mut file = std::fs::File::open(path).ok()?;
        let long = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(long.saturating_sub(END))).ok()?;
        let mut end = Vec::new();
        file.take(END).read_to_end(&mut end).ok()?;
        String::from_utf8_lossy(&end)
            .split('\n')
            .rev()
            .filter(|l| l.contains("\"turn.user\""))
            .filter_map(json::parse)
            .find(|l| l["type"] == "turn.user")
            .and_then(|l| marvin_followups::jobs::report_in(l["message"].as_str()?))
    }
}

/// The path in a line of `status --porcelain=v2`.
fn name_in(line: &str) -> String {
    let before = match line.split(' ').next() {
        Some("1") => 8,
        Some("2") => 9,
        Some("u") => 10,
        _ => 1,
    };
    let name = line.splitn(before + 1, ' ').last().unwrap_or(line);
    name.split('\t').next().unwrap_or(name).to_string()
}
