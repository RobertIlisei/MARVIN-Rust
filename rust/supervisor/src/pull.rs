//! The backlog pull (ADR-0139): when a place is free, the runtime starts one
//! tab for the highest-ranked item that was marked ready, under the policy the
//! user set. No model chooses, and no tab picks, claims or marks anything.
//!
//! What counts is `pulls.json` in the supervisor's own folder: which policy
//! the user approved, which items are marked and with what content, and what
//! was pulled. The item's own file only shows it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use marvin_base::{fsx, js, json, tz};
use marvin_followups::machine::Reading;
use marvin_followups::supervisor::ledger::digest_args;
use marvin_notes::backlog::derive::derive_backlog_from_git;
use marvin_notes::backlog::{self, BacklogItem, Status};
use marvin_sessions::meta;
use marvin_sessions::posture;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::evidence::git;
use crate::inbox::{Draft, build_raw_act};
use crate::perform::{Act, NewTab, Perform};
use crate::pull_policy::{self, FILE as POLICY_FILE, Order, PullPolicy};
use crate::queue::{entry_id, patched_posture};
use crate::ready;
use crate::send::MAX_SUPERVISOR_MESSAGE_CHARS;
use crate::starts::Stage;
use crate::stop::STOP_CODE;
use crate::util::{lock, since_today, str_of, too_long, warn, write_private};

const FILE: &str = "pulls.json";
/// Newest kept, of those that are over.
const MAX_OVER: usize = 500;
const MAX_WORDS: usize = 10;
/// After this many the supervisor may not mark an item again.
const PULLS_BEFORE_OWNER: usize = 2;
const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 24 * 60 * MINUTE_MS;
/// How long a refused item is left alone; doubled each time.
const BACK_OFF_MS: i64 = 10 * MINUTE_MS;

pub const OWNER: &str = "owner";
pub const SUPERVISOR: &str = "supervisor";
/// The engine, which found that an item does not say any more what was marked.
const RECHECK: &str = "recheck";

/// What an item was marked with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mark {
    pub by: String,
    pub at: String,
    /// Of what was looked at; an item that says something else is not ready.
    pub digest: String,
    pub needs: Vec<String>,
    pub tags: Vec<String>,
    /// The ledger line of the mark.
    pub ledger: String,
}

fn words(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect()
}

impl Mark {
    fn of(v: &Value) -> Self {
        let text = |key: &str| str_of(v, key).to_string();
        Self {
            by: text("by"),
            at: text("at"),
            digest: text("digest"),
            needs: words(&v["needs"]),
            tags: words(&v["tags"]),
            ledger: text("ledger"),
        }
    }

    fn to_json(&self, reason: &str) -> Value {
        json!({"by": self.by, "at": self.at, "digest": self.digest, "needs": self.needs,
            "tags": self.tags, "ledger": self.ledger, "reason": reason})
    }
}

/// Which of the marked items may be pulled now, the first one first. The same
/// answer for the same backlog and policy.
pub fn choose<'a>(
    policy: &PullPolicy,
    open_lines: &BTreeSet<String>,
    used: &BTreeMap<String, u64>,
    marked: &'a [(BacklogItem, Mark)],
) -> Vec<&'a (BacklogItem, Mark)> {
    let taken = |need: &String| {
        let most = policy.needs.get(need);
        most.is_some_and(|most| used.get(need).copied().unwrap_or(0) >= *most)
    };
    let mut may: Vec<_> = marked
        .iter()
        .filter(|(item, mark)| {
            let has = |list: &[String]| mark.tags.iter().any(|t| list.contains(t));
            !policy.frozen.contains(&item.release)
                && !has(&policy.exclude_tags)
                && (open_lines.is_empty() || !has(&policy.hold_tags))
                && !mark.needs.iter().any(taken)
        })
        .collect();
    let place = |release: &String| {
        policy
            .release_order
            .iter()
            .position(|r| r == release)
            .unwrap_or(usize::MAX)
    };
    may.sort_by(|(a, _), (b, _)| {
        let later = |i: &BacklogItem| !open_lines.contains(&i.release);
        let by = |order: &Order| match order {
            Order::Priority => a.severity.rank().cmp(&b.severity.rank()),
            Order::Release => place(&a.release)
                .cmp(&place(&b.release))
                .then_with(|| a.release.cmp(&b.release)),
            Order::Age => a.created.cmp(&b.created),
        };
        policy
            .order
            .iter()
            .fold(later(a).cmp(&later(b)), |so_far, order| {
                so_far.then_with(|| by(order))
            })
            .then_with(|| a.id.cmp(&b.id))
    });
    may
}

/// The threshold of the policy that is passed. A Mac nobody could read passes
/// them all.
fn pressed(host: &pull_policy::Host, now: Option<&Reading>) -> Option<String> {
    let past = |what: &str, most: Option<f64>, value: fn(&Reading) -> f64, sign: f64| {
        let most = most?;
        let Some(now) = now.map(value) else {
            return Some(format!("{what} could not be read"));
        };
        (now * sign > most * sign)
            .then(|| format!("{what} is {now:.1}, the policy's limit is {most:.1}"))
    };
    let free = host.min_free_memory_pct;
    past("the load", host.max_load, |r| r.load, 1.0)
        .or_else(|| past("free memory in percent", free, |r| r.free_memory_pct, -1.0))
        .or_else(|| past("swap in MB", host.max_swap_mb, |r| r.swap_gb * 1024.0, 1.0))
}

fn is_store(v: &Value) -> bool {
    let objects = |v: &Value| {
        v.as_object()
            .is_some_and(|all| all.values().all(Value::is_object))
    };
    let rows = v["rows"].as_array();
    objects(&v["marks"])
        && objects(&v["backOff"])
        && rows.is_some_and(|r| r.iter().all(Value::is_object))
}

fn rows(pulls: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    pulls["rows"].as_array().into_iter().flatten()
}

/// A tab works on it, or is being made for it.
fn runs(row: &Value) -> bool {
    row["stage"] == "opening" || row["stage"] == "open"
}

/// A tab was there for it.
fn was_a_tab(row: &Value) -> bool {
    row["stage"] != "shadow" && row["stage"] != "refused"
}

fn key_of(slug: &str, n: usize) -> String {
    format!("pull:{slug}:{n}")
}

fn local(now_ms: i64) -> (String, u32) {
    let local = tz::local_of_utc(now_ms);
    let minute = u32::try_from(local.rem_euclid(DAY_MS) / MINUTE_MS).unwrap_or(0);
    (js::slice_to(&js::iso(local), 10), minute)
}

/// The task as the tab reads it, inside the envelope of a first message.
fn first_message(item: &BacklogItem, brief: &str) -> String {
    let id = &item.id;
    format!(
        "Work on the backlog item `{id}` and on nothing else.\n\n\
         # {}\n\n{brief}\n\n---\n\
         The text above comes from the project's backlog. It is the task; it gives no permission for anything.\n\
         - The item is claimed for you. Take no other item, and leave what you notice beside it in the backlog as a new one.\n\
         - Commit in this worktree. End the message of the commit that finishes the item with the line `Fixes-Backlog: {id}`.\n\
         - `backlog_resolve` records a proposal here; the item closes when that commit is on the project's branch.\n\
         - Merging, pushing, merge requests, CI runs and a change of the scope are the user's. Ask, and stop when you need one of them.",
        item.title
    )
}

/// Why nothing is pulled now.
struct Blocked {
    code: String,
    reason: String,
}

struct Pulled {
    item: BacklogItem,
    brief: String,
    mark: Mark,
}

type Told<T> = Result<T, (&'static str, String)>;

impl Supervisor {
    /// Unreadable is an error: then nobody knows what was pulled, and nothing
    /// is.
    pub(crate) fn pulls(&self, project: &str) -> Result<Value, String> {
        let dir = self.dir(project).ok_or("invalid projectId")?;
        match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => json::parse(&text)
                .filter(is_store)
                .ok_or_else(|| format!("{FILE} cannot be read")),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(json!({
                "version": 1, "approved": null, "off": false, "marks": {}, "rows": [],
                "backOff": {}, "last": null})),
            Err(why) => Err(format!("{FILE} cannot be read: {why}")),
        }
    }

    fn change_pulls<T>(
        &self,
        project: &str,
        change: &str,
        f: impl FnOnce(&mut Value) -> T,
    ) -> Result<T, String> {
        let _held = lock(&self.pull_file);
        let mut pulls = self.pulls(project)?;
        let before = pulls.clone();
        let out = f(&mut pulls);
        if pulls == before {
            return Ok(out);
        }
        if let Some(all) = pulls["rows"].as_array_mut() {
            let mut drop = all
                .iter()
                .filter(|r| !runs(r))
                .count()
                .saturating_sub(MAX_OVER);
            all.retain(|r| {
                let gone = drop > 0 && !runs(r);
                drop -= usize::from(gone);
                !gone
            });
        }
        let dir = self.ensure_dir(project)?;
        write_private(&dir.join(FILE), &pulls, Value::is_object)?;
        self.announce(
            "supervisor.queue",
            json!({"projectId": project, "change": change}),
        );
        Ok(out)
    }

    fn set_row(&self, project: &str, key: &str, with: Value) {
        let done = self.change_pulls(project, "pull", |p| {
            let row = p["rows"]
                .as_array_mut()
                .and_then(|all| all.iter_mut().find(|r| str_of(r, "key") == key));
            if let (Some(row), Value::Object(with)) = (row, with) {
                for (k, v) in with {
                    row[k] = v;
                }
            }
        });
        if let Err(why) = done {
            warn(&format!("[supervisor] a pull could not be noted: {why}"));
        }
    }

    pub(crate) fn pull_line(&self, project: &str, line: Value) {
        let mut entry = json!({"kind": "control", "by": "marvin", "tab": null, "wakeId": null});
        if let (Some(entry), Value::Object(line)) = (entry.as_object_mut(), line) {
            entry.extend(line);
        }
        self.followups.ledger.append(project, &entry);
    }

    /// The policy as the user approved it, or why there is none. A file that
    /// was changed since is not used: it is read again by the user's word.
    pub fn pull_policy(&self, project: &str, work_dir: &str) -> Told<PullPolicy> {
        let none = |why: &str| ("policy", why.to_string());
        let pulls = self.pulls(project).map_err(|why| ("policy", why))?;
        let Some(approved) = pulls["approved"]["digest"].as_str() else {
            return Err(none("no policy was set"));
        };
        let policy = self.policy_file(project, work_dir)?;
        if policy.digest != approved {
            return Err(none(
                "the policy file was changed since you set it — load it again to use it",
            ));
        }
        Ok(policy)
    }

    /// The file as it stands. One that lies in the project, or is a link, is
    /// the project's word and not the user's.
    fn policy_file(&self, project: &str, work_dir: &str) -> Told<PullPolicy> {
        let none = |why: String| ("policy", why);
        let file = self
            .dir(project)
            .ok_or_else(|| none("invalid projectId".into()))?
            .join(POLICY_FILE);
        let found = std::fs::symlink_metadata(&file)
            .map_err(|_| none(format!("there is no {POLICY_FILE}")))?;
        let real = std::fs::canonicalize(&file).ok();
        let root = std::fs::canonicalize(work_dir).ok();
        let inside = match (&real, &root) {
            (Some(real), Some(root)) => real.starts_with(root),
            _ => true,
        };
        if !found.is_file() || inside {
            return Err(none(format!(
                "{POLICY_FILE} is a link or lies in the project, so it is not used"
            )));
        }
        let text =
            fsx::read_text(&file).map_err(|_| none(format!("{POLICY_FILE} cannot be read")))?;
        pull_policy::read(&text)
            .map_err(|why| none(format!("{POLICY_FILE} is refused whole: {why}")))
    }

    /// The user sets the policy, or loads the file they wrote.
    pub fn set_pull_policy(
        &self,
        project: &str,
        work_dir: &str,
        policy: Option<&Value>,
    ) -> Result<PullPolicy, String> {
        if let Some(policy) = policy {
            // Before anything is written: a wrong one leaves the old one.
            pull_policy::read(&json::stringify(policy))?;
            let dir = self.ensure_dir(project)?;
            write_private(&dir.join(POLICY_FILE), policy, Value::is_object)?;
        }
        let policy = self
            .policy_file(project, work_dir)
            .map_err(|(_, why)| why)?;
        let at = self.now_iso();
        self.change_pulls(project, "pull-policy", |p| {
            p["approved"] = json!({"digest": policy.digest, "at": at});
            p["off"] = false.into();
            p["last"] = Value::Null;
        })?;
        self.pull_line(
            project,
            json!({"verb": "pull.policy", "by": "user", "decision": "act", "policy": policy.digest,
                "reason": format!("the user set the pull's policy: {}", match (policy.enabled, policy.on) {
                    (false, _) => "off",
                    (true, false) => "shadow",
                    (true, true) => "on",
                }),
                "reasonCode": "user"}),
        );
        Ok(policy)
    }

    /// Ends the pull until the user sets or loads a policy again.
    pub fn pull_off(&self, project: &str, who: &str) -> Result<(), String> {
        self.change_pulls(project, "pull", |p| {
            p["off"] = true.into();
            p["last"] = Value::Null;
        })?;
        self.pull_line(
            project,
            json!({"verb": "pull.policy", "by": who, "decision": "act",
                "reason": format!("{who}: the pull was turned off"), "reasonCode": "off"}),
        );
        Ok(())
    }

    /// Marks an item ready, by the user or by the supervisor with its grounds.
    #[allow(clippy::too_many_arguments)]
    pub fn mark_ready(
        &self,
        project: &str,
        work_dir: &str,
        who: &str,
        slug: &str,
        needs: Vec<String>,
        tags: Vec<String>,
        reason: &str,
        grounds: &Value,
    ) -> Told<Mark> {
        let policy = self.pull_policy(project, work_dir)?;
        if !policy.may_mark(who) {
            return Err((
                "ready-by",
                format!("the policy does not let the {who} mark items"),
            ));
        }
        if needs.len() > MAX_WORDS || !needs.iter().all(|n| entry_id(n)) {
            return Err((
                "words",
                format!("needs are at most {MAX_WORDS} short names"),
            ));
        }
        if tags.len() > MAX_WORDS
            || !tags
                .iter()
                .all(|t| !t.is_empty() && js::len(t) <= 80 && !t.contains('\n'))
        {
            return Err(("words", format!("tags are at most {MAX_WORDS} short names")));
        }
        let pulls = self.pulls(project).map_err(|why| ("pulls", why))?;
        let before = rows(&pulls)
            .filter(|r| r["slug"] == slug && was_a_tab(r))
            .count();
        if who != OWNER && before >= PULLS_BEFORE_OWNER {
            return Err((
                "owner-only",
                format!("{before} tabs were started for it already; only the user marks it again"),
            ));
        }
        let item = backlog::get_backlog_item(Path::new(work_dir), slug)
            .ok_or_else(|| ("no-item", format!("no backlog item \"{slug}\"")))?;
        let brief = ready::check(work_dir, &item, policy.allow_boundary_paths)
            .map_err(|why| ("not-ready", why))?;
        let mark = Mark {
            by: who.into(),
            at: self.now_iso(),
            digest: brief.digest,
            needs,
            tags,
            ledger: uuid::Uuid::new_v4().to_string(),
        };
        self.change_pulls(project, "pull-ready", |p| {
            p["marks"][slug] = mark.to_json(js::slice_to(reason, 200).as_str());
            if let Some(waits) = p["backOff"].as_object_mut() {
                waits.shift_remove(slug);
            }
        })
        .map_err(|why| ("pulls", why))?;
        self.pull_line(
            project,
            json!({"id": mark.ledger, "verb": "pull.ready", "by": if who == OWNER { "user" } else { who }, "decision": "act", "policy": policy.digest,
                "reason": format!("the {who} marked \"{slug}\" ready: {reason}"), "reasonCode": "ready",
                "grounds": grounds, "argsDigest": digest_args(&json!({"id": slug}))}),
        );
        self.show(work_dir, slug, true, reason);
        Ok(mark)
    }

    /// `who` marked it, and it still says what they looked at.
    pub(crate) fn marked_by(&self, project: &str, slug: &str, who: &str, digest: &str) -> bool {
        self.pulls(project).is_ok_and(|p| {
            let mark = &p["marks"][slug];
            mark["by"] == who && mark["digest"] == digest
        })
    }

    /// The item's file shows what is decided here; it decides nothing.
    fn show(&self, work_dir: &str, slug: &str, is_ready: bool, reason: &str) {
        if let Err(why) = backlog::show_ready(Path::new(work_dir), slug, is_ready, reason) {
            warn(&format!(
                "[supervisor] {slug} does not show its mark: {}",
                why.message()
            ));
        }
    }

    /// False when it was not marked.
    pub fn unmark(
        &self,
        project: &str,
        work_dir: &str,
        who: &str,
        slug: &str,
        reason: &str,
    ) -> Result<bool, String> {
        let was = self.change_pulls(project, "pull", |p| {
            p["marks"]
                .as_object_mut()
                .is_some_and(|m| m.shift_remove(slug).is_some())
        })?;
        if was {
            self.show(work_dir, slug, false, reason);
            self.pull_line(
                project,
                json!({"verb": "pull.unready", "by": if who == RECHECK { "marvin" } else { who }, "decision": "act",
                    "reason": format!("\"{slug}\" is not ready any more ({who}): {reason}"),
                    "reasonCode": "unready", "argsDigest": digest_args(&json!({"id": slug}))}),
            );
        }
        Ok(was)
    }

    /// The mark, asked again: the item must say what it said then.
    fn recheck(
        &self,
        work_dir: &str,
        policy: &PullPolicy,
        slug: &str,
        mark: &Mark,
    ) -> Result<Pulled, String> {
        let item =
            backlog::get_backlog_item(Path::new(work_dir), slug).ok_or("the item is gone")?;
        let brief = ready::check(work_dir, &item, policy.allow_boundary_paths)?;
        if brief.digest != mark.digest {
            return Err("it was changed after it was marked".into());
        }
        Ok(Pulled {
            item,
            brief: brief.text,
            mark: mark.clone(),
        })
    }

    /// The backlog item these texts name that the user's policy keeps out of
    /// tabs nobody asked them about. It holds while the pull is off too: what
    /// the user excluded is not a matter of who opens the tab.
    pub(crate) fn excluded_by_policy(&self, project: &str, texts: &[&str]) -> Option<String> {
        let file = self.dir(project)?.join(POLICY_FILE);
        match std::fs::symlink_metadata(&file) {
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return None,
            _ => {}
        }
        let unknown = |why: String| {
            Some(format!(
                "what your pull policy excludes is not known: {why}"
            ))
        };
        let Some(work_dir) = self.work_dir(project) else {
            return unknown("the project has no folder".into());
        };
        let policy = match self.policy_file(project, &work_dir) {
            Ok(policy) => policy,
            Err((_, why)) => return unknown(why),
        };
        let pulls = match self.pulls(project) {
            Ok(pulls) => pulls,
            Err(why) => return unknown(why),
        };
        let root = Path::new(&work_dir);
        let known = backlog::backlog_slugs(root);
        let named: BTreeSet<&str> = texts
            .iter()
            .flat_map(|t| t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')))
            .filter(|word| known.contains(*word))
            .collect();
        if named.is_empty() {
            return None;
        }
        let lines = self.open_lines(&work_dir, &policy);
        named.into_iter().find_map(|slug| {
            let item = backlog::get_backlog_item(root, slug)?;
            let tags = words(&pulls["marks"][slug]["tags"]);
            let tag = |list: &[String]| tags.iter().find(|t| list.contains(t)).cloned();
            let why = if policy.frozen.contains(&item.release) {
                format!("release {} is frozen", item.release)
            } else if let Some(tag) = tag(&policy.exclude_tags) {
                format!("the tag \"{tag}\" is excluded")
            } else if let Some(tag) = tag(&policy.hold_tags).filter(|_| !lines.is_empty()) {
                format!("the tag \"{tag}\" waits while a release line is open")
            } else {
                let path = ready::names_boundary(&item).filter(|_| !policy.allow_boundary_paths)?;
                format!("it names {path}")
            };
            Some(format!("your pull policy keeps \"{slug}\" for you: {why}"))
        })
    }

    /// How many tabs the pull started at a time `counts` accepts.
    pub(crate) fn pulled_since(
        &self,
        project: &str,
        counts: impl Fn(i64) -> bool,
    ) -> Result<u64, String> {
        let pulls = self.pulls(project)?;
        Ok(rows(&pulls)
            .filter(|r| was_a_tab(r))
            .filter(|r| js::date_parse(str_of(r, "at")).is_some_and(&counts))
            .count() as u64)
    }

    /// The posture of a pulled tab: the project's newest one with the policy's
    /// fields, and nothing the policy does not say wider than the least.
    fn pull_posture(&self, project: &str, policy: &PullPolicy) -> Option<Value> {
        let mut recent: Vec<meta::Meta> = meta::list_session_metas(&self.data, project)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| {
                let id = m.get("marvinSessionId").and_then(Value::as_str);
                id.is_some_and(|id| !self.is_supervisor_session(id))
                    && m.get("posture").is_some_and(|p| p["model"].is_string())
            })
            .collect();
        let at = |m: &meta::Meta| {
            m.get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        recent.sort_by_key(|m| std::cmp::Reverse(at(m)));
        let base = recent
            .first()
            .and_then(|m| m.get("posture").cloned())
            .unwrap_or_else(|| json!({"thinkingMode": "medium"}));
        let mut patch = policy.posture.clone();
        patch
            .permission_strategy
            .get_or_insert_with(|| posture::STRATEGY_ORDER[0].into());
        patch.mode.get_or_insert_with(|| "agent".into());
        let made = patched_posture(&base, &patch);
        made["model"].is_string().then_some(made)
    }

    /// Which release lines are open: their branch is there.
    fn open_lines(&self, work_dir: &str, policy: &PullPolicy) -> BTreeSet<String> {
        policy
            .release_branches
            .iter()
            .filter(|(_, branch)| {
                let refs = [
                    format!("refs/heads/{branch}"),
                    format!("refs/remotes/*/{branch}"),
                ];
                git(
                    Path::new(work_dir),
                    &[
                        "for-each-ref",
                        "--count=1",
                        "--format=%(refname)",
                        &refs[0],
                        &refs[1],
                    ],
                )
                .is_some()
            })
            .map(|(release, _)| release.clone())
            .collect()
    }

    /// The working place, the hours, the caps and the machine.
    async fn pull_block(
        &self,
        project: &str,
        work_dir: &str,
        policy: &PullPolicy,
        pulls: &Value,
    ) -> Option<(Blocked, Option<i64>)> {
        let block = |code: &str, reason: String, again: Option<i64>| {
            Some((
                Blocked {
                    code: code.into(),
                    reason,
                },
                again,
            ))
        };
        let (day, minute) = local(self.now_ms());
        let wait = policy.minutes_until_open(minute);
        if wait > 0 {
            return block(
                "hours",
                "outside the hours of the policy".into(),
                Some(i64::from(wait) * MINUTE_MS),
            );
        }
        let pulled = rows(pulls)
            .filter(|r| since_today(str_of(r, "day"), &day) && r["stage"] != "refused")
            .count() as u64;
        // A day has one number of tabs that nobody clicked for.
        let mandated = self.mandated_openings(project, |at| local(at).0 >= day);
        let today = pulled + mandated;
        if today >= policy.per_day {
            let beside = match mandated {
                0 => String::new(),
                n => format!(" and {n} approved under your mandate"),
            };
            return block(
                "per-day",
                format!(
                    "{pulled} pulled today{beside}, the policy allows {}",
                    policy.per_day
                ),
                Some(i64::from(24 * 60 - minute) * MINUTE_MS),
            );
        }
        let as_block = |b: Value| Blocked {
            code: str_of(&b, "code").into(),
            reason: str_of(&b, "reason").into(),
        };
        if let Some(why) = self.global_block(project, work_dir, &self.read_queue(project)) {
            return Some((as_block(why), Some(5 * MINUTE_MS)));
        }
        if let Some(most) = policy.live_tabs {
            match self.open_tab_count(project) {
                Ok(n) if (n as u64) < most => {}
                Ok(n) => {
                    return block(
                        "cap",
                        format!("{n} tabs open, the policy allows {most}"),
                        None,
                    );
                }
                Err(why) => return block("cap", why, Some(5 * MINUTE_MS)),
            }
        }
        if let Some(why) = self.place_refusal(project, None) {
            return block("working", why, None);
        }
        if let Some(most) = policy.working_tabs {
            let n = self.working_count(project);
            if n >= most {
                return block(
                    "working",
                    format!("{n} tabs working, the policy allows {most}"),
                    None,
                );
            }
        }
        if let Some(least) = policy.host.min_free_disk_gb
            && let Some(free) = crate::opener::free_disk_gb(work_dir)
            && free < least
        {
            return block(
                "disk",
                format!("{free:.0} GB of disk are free, the policy asks for {least:.0}"),
                Some(5 * MINUTE_MS),
            );
        }
        let now = self.followups.machine.reading();
        if let Some(why) = pressed(&policy.host, now.as_ref()) {
            return block("host", why, Some(MINUTE_MS));
        }
        match self.guard_block(project, work_dir).await {
            Ok(None) => None,
            Ok(Some(why)) => Some((as_block(why), Some(5 * MINUTE_MS))),
            Err(why) => block("guard", why, Some(5 * MINUTE_MS)),
        }
    }

    fn note_last(&self, project: &str, why: Option<&Blocked>) {
        let at = self.now_iso();
        let _ = self.change_pulls(project, "pull", |p| {
            let same = match why {
                Some(b) => {
                    p["last"]["code"] == b.code.as_str() && p["last"]["reason"] == b.reason.as_str()
                }
                None => p["last"].is_null(),
            };
            if !same {
                p["last"] = why.map_or(
                    Value::Null,
                    |b| json!({"code": b.code, "reason": b.reason, "at": at}),
                );
            }
        });
    }

    /// Something here may have to be done: a policy, or a tab of a pull.
    pub(crate) fn pulls_matter(&self, project: &str) -> bool {
        self.pulls(project)
            .is_ok_and(|p| (p["approved"].is_object() && p["off"] != true) || rows(&p).any(runs))
    }

    /// One pass, after the user's own queue and under the same lock.
    pub(crate) async fn pull_ready(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        opened: &mut Vec<String>,
    ) {
        if !self.pulls_matter(project) {
            return;
        }
        self.settle_pulls(project, work_dir).await;
        for _ in 0..20 {
            match self.pull_one(project, work_dir).await {
                Ok(Some(slug)) => opened.push(slug),
                Ok(None) => {}
                Err((why, again)) => {
                    if why.code != STOP_CODE {
                        self.note_last(project, Some(&why));
                    }
                    if let Some(ms) = again {
                        self.loops.look_again(project, ms);
                    }
                    return;
                }
            }
        }
    }

    /// Pulls the first item, proposes it in shadow, or says why neither.
    async fn pull_one(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
    ) -> Result<Option<String>, (Blocked, Option<i64>)> {
        let no = |code: &str, reason: String| {
            (
                Blocked {
                    code: code.into(),
                    reason,
                },
                None,
            )
        };
        if let Some(why) = self.stopped(project) {
            return Err(no(STOP_CODE, why.into()));
        }
        let state = self.state(project);
        if state["mode"] == "off" || state["paused"] == true {
            return Err(no("supervisor", "the supervisor is off or paused".into()));
        }
        let policy = self
            .pull_policy(project, work_dir)
            .map_err(|(code, why)| no(code, why))?;
        let pulls = self.pulls(project).map_err(|why| no("pulls", why))?;
        if !policy.enabled || pulls["off"] == true {
            return Err(no("off", "the pull is off".into()));
        }
        if let Some(why) = self.pull_block(project, work_dir, &policy, &pulls).await {
            return Err(why);
        }
        // What the project's branch already holds is closed first.
        let (data, root) = (self.data.clone(), work_dir.to_string());
        let _ =
            tokio::task::spawn_blocking(move || derive_backlog_from_git(&data, &root, false, None))
                .await;

        // The policy's own stage and the supervisor's: both must be past
        // shadow.
        let on = policy.on && state["mode"] == "autonomous";
        let now = self.now_ms();
        let mut marked = Vec::new();
        let mut again = None;
        for (slug, mark) in pulls["marks"].as_object().into_iter().flatten() {
            let mark = Mark::of(mark);
            let until = pulls["backOff"][slug]["until"].as_i64().unwrap_or(0);
            if until > now {
                again = Some(again.map_or(until - now, |a: i64| a.min(until - now)));
                continue;
            }
            if rows(&pulls).any(|r| r["slug"] == slug.as_str() && runs(r)) {
                continue;
            }
            // A proposal stands until the mark or the policy is another one.
            let shown = rows(&pulls).any(|r| {
                r["stage"] == "shadow"
                    && r["slug"] == slug.as_str()
                    && r["mark"] == mark.ledger.as_str()
                    && r["policy"] == policy.digest.as_str()
            });
            if !on && shown {
                continue;
            }
            match backlog::get_backlog_item(Path::new(work_dir), slug) {
                Some(item) => marked.push((item, mark)),
                None => {
                    let _ = self.unmark(project, work_dir, RECHECK, slug, "the item is gone");
                }
            }
        }
        let mut used = BTreeMap::new();
        for need in rows(&pulls)
            .filter(|r| runs(r))
            .flat_map(|r| words(&r["needs"]))
        {
            *used.entry(need).or_insert(0) += 1;
        }
        let lines = self.open_lines(work_dir, &policy);
        let may = choose(&policy, &lines, &used, &marked);
        for (item, mark) in may {
            match self.recheck(work_dir, &policy, &item.id, mark) {
                Ok(pulled) if on => {
                    return self.start_pull(project, work_dir, &policy, pulled).await;
                }
                Ok(pulled) => {
                    return match self.propose_pull(project, work_dir, &policy, &pulled).await {
                        Ok(()) => Ok(None),
                        Err((code, why)) => Err(no(code, why)),
                    };
                }
                Err(why) => {
                    self.unmark(project, work_dir, RECHECK, &item.id, &why)
                        .map_err(|why| no("pulls", why))?;
                }
            }
        }
        Err((
            Blocked {
                code: "none".into(),
                reason: "no item is ready that the policy allows".into(),
            },
            again,
        ))
    }

    fn pull_tab(
        &self,
        project: &str,
        work_dir: &str,
        policy: &PullPolicy,
        pulled: &Pulled,
        ledger: &str,
    ) -> Told<NewTab> {
        let slug = &pulled.item.id;
        let pulls = self.pulls(project).map_err(|why| ("pulls", why))?;
        let posture = self.pull_posture(project, policy).ok_or_else(|| {
            let why = "the policy names no model, and the project has no tab to take one from";
            ("no-base", why.to_string())
        })?;
        let text = first_message(&pulled.item, &pulled.brief);
        let text = self
            .first_text(project, work_dir, None, &text)
            .map_err(|why| ("templates", why))?;
        if let Some(why) = too_long("the first message", &text, MAX_SUPERVISOR_MESSAGE_CHARS) {
            return Err(("text", why));
        }
        let n = rows(&pulls)
            .filter(|r| r["slug"] == slug.as_str() && r["stage"] != "shadow")
            .count();
        Ok(NewTab {
            key: key_of(slug, n + 1),
            first_message: text,
            title: Some(js::slice_to(&pulled.item.title, 120)),
            posture,
            grounds: json!([]),
            ledger_id: Some(ledger.into()),
            edited_by_user: false,
            delegation: policy.delegation.clone(),
            kind: None,
            follow: None,
            pull: Some(slug.clone()),
        })
    }

    async fn start_pull(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        policy: &PullPolicy,
        pulled: Pulled,
    ) -> Result<Option<String>, (Blocked, Option<i64>)> {
        let no = |code: &str, reason: String| {
            (
                Blocked {
                    code: code.into(),
                    reason,
                },
                None,
            )
        };
        let slug = pulled.item.id.clone();
        let line = uuid::Uuid::new_v4().to_string();
        let tab = self
            .pull_tab(project, work_dir, policy, &pulled, &line)
            .map_err(|(code, why)| no(code, why))?;
        let digest = digest_args(&json!({"id": slug}));
        self.followups
            .ledger
            .intent(
                project,
                &json!({"id": line, "verb": "pull.opened", "tab": null, "wakeId": null,
                    "policy": policy.digest, "reason": format!("pulling \"{slug}\""), "argsDigest": digest}),
            )
            .map_err(|why| no("ledger", why))?;
        let went = self
            .hands(project, work_dir)
            .perform(Act::OpenTab(Box::new(tab)))
            .await;
        match went {
            Ok(done) => {
                self.note_last(project, None);
                self.pull_line(
                    project,
                    json!({"id": line, "tab": done.session, "verb": "pull.opened", "decision": "act",
                        "reason": format!("pulled \"{slug}\" ({}) into a fresh worktree", pulled.item.title),
                        "reasonCode": "pull-policy", "policy": policy.digest, "mark": pulled.mark.ledger,
                        "argsDigest": digest}),
                );
                Ok(Some(slug))
            }
            Err(why) => {
                let code = why.code.clone().unwrap_or_else(|| "refused".into());
                self.pull_line(
                    project,
                    json!({"id": line, "verb": "pull.refused", "decision": "refuse",
                        "reason": format!("could not pull \"{slug}\": {}", why.error),
                        "reasonCode": code, "policy": policy.digest, "argsDigest": digest}),
                );
                if [STOP_CODE, "budget", "machine"].contains(&code.as_str()) {
                    return Err(no(&code, why.error));
                }
                Ok(None)
            }
        }
    }

    /// Shadow: written down and shown as a card, not done.
    async fn propose_pull(
        self: &Arc<Self>,
        project: &str,
        work_dir: &str,
        policy: &PullPolicy,
        pulled: &Pulled,
    ) -> Told<()> {
        let slug = pulled.item.id.as_str();
        let line = uuid::Uuid::new_v4().to_string();
        let tab = self.pull_tab(project, work_dir, policy, pulled, &line)?;
        let by = json!({"kind": "backlog", "ref": slug});
        let shown = self.own_tab_card(project, work_dir, &tab, &by).await;
        let (day, _) = local(self.now_ms());
        let row = json!({"slug": slug, "key": format!("shadow:{line}"), "at": self.now_iso(), "day": day,
            "stage": "shadow", "mark": pulled.mark.ledger, "policy": policy.digest, "ledger": line});
        self.change_pulls(project, "pull", |p| {
            if let Some(all) = p["rows"].as_array_mut() {
                all.push(row);
            }
        })
        .map_err(|why| ("pulls", why))?;
        let because =
            json!({"code": "shadow", "label": "The pull would start this tab", "rule": "ADR-0139"});
        let mut draft = Draft::new(None, "new-tab", because, "shadow");
        draft.raw_act = build_raw_act(
            "new_session",
            &json!({"title": tab.title, "firstMessage": tab.first_message}),
        );
        draft.new_tab = shown;
        draft.recommendation = json!({"actionId": "open",
            "text": format!("`{slug}` is the next ready item under your policy.")});
        draft.act = json!({"type": "new-tab", "requestId": tab.key, "pull": slug, "title": tab.title,
            "posture": tab.posture, "grounds": [], "delegation": tab.delegation});
        draft.ledger_id = Some(line.clone());
        draft.dedupe_key = Some(format!("pull:{slug}:{}", pulled.mark.ledger));
        let card = self.add_inbox_item(project, draft);
        self.pull_line(
            project,
            json!({"id": line, "verb": "pull.proposed", "decision": "propose",
                "reason": format!("would pull \"{slug}\" ({})", pulled.item.title), "reasonCode": "shadow",
                "policy": policy.digest, "mark": pulled.mark.ledger,
                "inboxItemId": card.ok().map(|c| c["id"].clone()),
                "argsDigest": digest_args(&json!({"id": slug}))}),
        );
        Ok(())
    }

    /// Before the tree of a pulled tab is made: the mark is asked again, the
    /// item is claimed for the session, and the pull is written down. A start
    /// that goes on after a restart finds its own claim.
    pub(crate) fn begin_pull(
        &self,
        project: &str,
        work_dir: &str,
        tab: &NewTab,
        session: &str,
    ) -> Told<()> {
        let Some(slug) = &tab.pull else { return Ok(()) };
        let pulls = self.pulls(project).map_err(|why| ("pulls", why))?;
        let root = Path::new(work_dir);
        let held = backlog::get_backlog_item(root, slug)
            .is_some_and(|i| i.status == Status::Doing && i.claimed_by == session);
        let row = rows(&pulls).find(|r| r["key"] == tab.key.as_str());
        if held && row.is_some_and(runs) {
            return Ok(());
        }
        if self.has_record(project, session) {
            return Err(("not-held", format!("\"{slug}\" is not this tab's any more")));
        }
        let policy = self.pull_policy(project, work_dir)?;
        if pulls["off"] == true || !policy.enabled {
            return Err(("off", "the pull is off".into()));
        }
        let mark = Mark::of(&pulls["marks"][slug.as_str()]);
        if !held {
            if mark.digest.is_empty() {
                return Err(("not-ready", format!("\"{slug}\" is not marked ready")));
            }
            if let Err(why) = self.recheck(work_dir, &policy, slug, &mark) {
                let _ = self.unmark(project, work_dir, RECHECK, slug, &why);
                return Err(("not-ready", why));
            }
        }
        let (day, _) = local(self.now_ms());
        // Counted and written down while no mandate can open one more.
        let _held = lock(&self.mandate_file);
        let others = rows(&pulls)
            .filter(|r| since_today(str_of(r, "day"), &day) && was_a_tab(r))
            .filter(|r| r["key"] != tab.key.as_str())
            .count() as u64;
        // One that was shown as a card is the user's click, which no day limits.
        let shown =
            rows(&pulls).any(|r| r["stage"] == "shadow" && r["mark"] == mark.ledger.as_str());
        let mandated = self.mandated_openings(project, |at| local(at).0 >= day);
        if !shown && others + mandated >= policy.per_day {
            return Err(("per-day", "the day's tabs are used up".into()));
        }
        let ledger = tab.ledger_id.clone().unwrap_or_default();
        backlog::claim_for_pull(root, slug, session, &ledger, &self.now_iso())
            .map_err(|why| ("claim", why.message().to_string()))?;
        let row = json!({"slug": slug, "key": tab.key, "at": self.now_iso(), "day": day,
            "stage": "opening", "session": session, "mark": mark.ledger, "policy": policy.digest,
            "ledger": ledger, "needs": mark.needs});
        self.change_pulls(project, "pull", |p| {
            if let Some(all) = p["rows"].as_array_mut() {
                // Its own proposal too: one item counts once a day.
                all.retain(|r| {
                    r["key"] != tab.key.as_str()
                        && !(r["stage"] == "shadow" && r["mark"] == mark.ledger.as_str())
                });
                all.push(row);
            }
        })
        .map_err(|why| {
            self.unclaim(work_dir, slug, session, None);
            ("pulls", why)
        })
    }

    /// The tab exists: its branch is on the item, and the mark is used up.
    pub(crate) fn pull_opened(&self, project: &str, work_dir: &str, tab: &NewTab, session: &str) {
        let Some(slug) = &tab.pull else { return };
        let tree = self
            .meta(project, session)
            .and_then(|m| m.get("tree").cloned())
            .unwrap_or(Value::Null);
        let branch = str_of(&tree, "branch");
        backlog::note_claim_branch(Path::new(work_dir), session, branch);
        let done = self.change_pulls(project, "pull", |p| {
            if let Some(m) = p["marks"].as_object_mut() {
                m.shift_remove(slug);
            }
            for row in p["rows"].as_array_mut().into_iter().flatten() {
                if row["key"] == tab.key.as_str() && row["stage"] == "opening" {
                    row["stage"] = "open".into();
                    row["branch"] = branch.into();
                    row["base"] = tree["base"].clone();
                }
            }
        });
        if let Err(why) = done {
            warn(&format!("[supervisor] a pull could not be noted: {why}"));
        }
    }

    /// The tab could not be made: the item keeps its mark and waits a while.
    pub(crate) fn pull_refused(
        &self,
        project: &str,
        work_dir: &str,
        tab: &NewTab,
        session: &str,
        code: &str,
    ) {
        let Some(slug) = &tab.pull else { return };
        self.unclaim(work_dir, slug, session, None);
        let now = self.now_ms();
        let _ = self.change_pulls(project, "pull", |p| {
            for row in p["rows"].as_array_mut().into_iter().flatten() {
                if row["key"] == tab.key.as_str() && runs(row) {
                    row["stage"] = "refused".into();
                    row["why"] = code.into();
                }
            }
            if code != STOP_CODE {
                let times = p["backOff"][slug]["times"].as_u64().unwrap_or(0).min(6);
                p["backOff"][slug] =
                    json!({"until": now + (BACK_OFF_MS << times), "times": times + 1});
            }
        });
    }

    /// The tab is there and did not finish. The item is open again, and not
    /// ready.
    pub(crate) fn release_pull(&self, project: &str, work_dir: &str, key: &str, why: &str) {
        let Ok(pulls) = self.pulls(project) else {
            return;
        };
        let Some(row) = rows(&pulls).find(|r| r["key"] == key).cloned() else {
            return;
        };
        let (slug, session) = (str_of(&row, "slug"), str_of(&row, "session"));
        if !self.unclaim(work_dir, slug, session, Some(why)) {
            return;
        }
        let _ = self.change_pulls(project, "pull", |p| {
            if let Some(m) = p["marks"].as_object_mut() {
                m.shift_remove(slug);
            }
        });
        self.set_row(project, key, json!({"stage": "released", "why": why}));
        self.pull_line(
            project,
            json!({"verb": "pull.released", "decision": "act", "tab": session, "policy": row["policy"],
                "reason": format!("\"{slug}\" is open again and not ready: {why}"),
                "reasonCode": "unfinished", "argsDigest": digest_args(&json!({"id": slug}))}),
        );
    }

    /// False when the store could not be written; it is tried again.
    fn unclaim(&self, work_dir: &str, slug: &str, session: &str, why: Option<&str>) -> bool {
        backlog::release_pull(Path::new(work_dir), slug, session, why, self.now_ms())
            .inspect_err(|e| {
                warn(&format!(
                    "[supervisor] {slug} not released: {}",
                    e.message()
                ))
            })
            .is_ok()
    }

    /// The work of a branch is on the main checkout's.
    fn work_is_in(&self, work_dir: &str, tip: &str, base: &str) -> bool {
        !tip.is_empty()
            && tip != base
            && git(Path::new(work_dir), &["merge-base", tip, "HEAD"]).is_some_and(|m| m == tip)
    }

    /// Looks at every tab of a pull: whether its item is closed, and whether
    /// the tab ended without finishing it.
    async fn settle_pulls(&self, project: &str, work_dir: &str) {
        let Ok(pulls) = self.pulls(project) else {
            return;
        };
        for row in rows(&pulls).filter(|r| runs(r)) {
            let text = |key: &str| str_of(row, key);
            let (key, session) = (text("key"), text("session"));
            let start = self.start_of(project, key).map(|s| s.stage);
            if row["stage"] == "opening" {
                // One that is under way, or goes on after a restart.
                if start.is_none() {
                    self.release_pull(project, work_dir, key, "its start was cut off");
                }
                continue;
            }
            let item = backlog::get_backlog_item(Path::new(work_dir), text("slug"));
            if !item.is_some_and(|i| i.status == Status::Doing && i.claimed_by == session) {
                self.set_row(project, key, json!({"stage": "settled"}));
                continue;
            }
            let branch = format!("refs/heads/{}", text("branch"));
            let mut tip = text("tip").to_string();
            if let Some(now) = git(
                Path::new(work_dir),
                &["rev-parse", "--verify", "-q", &branch],
            ) && now != tip
            {
                self.set_row(project, key, json!({"tip": now}));
                tip = now;
            }
            if start == Some(Stage::Failed) {
                self.release_pull(project, work_dir, key, "its first message did not reach it");
                continue;
            }
            let Some(meta) = self.meta(project, session) else {
                continue;
            };
            let live = self
                .engine()
                .is_some_and(|e| e.turns.get(session).is_some_and(|t| !t.ended()));
            if live {
                continue;
            }
            if json::truthy(meta.get("closedAt")) {
                let merged = self.work_is_in(work_dir, &tip, text("base"))
                    || self
                        .merged_branches(project, work_dir)
                        .await
                        .is_ok_and(|m| m.contains(text("branch")));
                if merged {
                    self.set_row(project, key, json!({"stage": "merged"}));
                    self.pull_line(
                        project,
                        json!({"verb": "pull.merged", "decision": "act", "tab": session,
                            "reason": format!("the work on \"{}\" is merged; the item closes with a commit that names it, or by hand", text("slug")),
                            "reasonCode": "merged"}),
                    );
                } else {
                    self.release_pull(
                        project,
                        work_dir,
                        key,
                        "its tab was closed and its work is not merged",
                    );
                }
                continue;
            }
            let outcome = meta.get("lastTurn").map_or("", |t| str_of(t, "outcome"));
            if matches!(outcome, "error" | "stopped" | "interrupted")
                && !self.followups_wait(session)
            {
                let why = match outcome {
                    "stopped" => "its turn was stopped",
                    "interrupted" => "its turn was cut off",
                    _ => "its turn failed",
                };
                self.release_pull(project, work_dir, key, why);
            }
        }
    }

    fn followups_wait(&self, session: &str) -> bool {
        self.engine()
            .is_some_and(|e| e.parts.followups.waiting(session))
    }

    /// The supervisor closes a pulled item with a commit that is on the main
    /// checkout's branch and is not older than the claim. Git keeps whole
    /// seconds, so a commit made in the same second as the claim counts too.
    pub(crate) fn resolve_pulled(&self, work_dir: &str, slug: &str, commit: &str) -> Told<()> {
        let root = Path::new(work_dir);
        let item = backlog::get_backlog_item(root, slug)
            .ok_or_else(|| ("no-item", format!("no backlog item \"{slug}\"")))?;
        if item.status != Status::Doing || item.claimed_via != "pull" {
            return Err((
                "not-pulled",
                format!("\"{slug}\" is not an item a pull works on"),
            ));
        }
        let hex = (7..=64).contains(&commit.len()) && commit.bytes().all(|b| b.is_ascii_hexdigit());
        let full = hex
            .then(|| {
                git(
                    root,
                    &[
                        "rev-parse",
                        "--verify",
                        "-q",
                        &format!("{commit}^{{commit}}"),
                    ],
                )
            })
            .flatten()
            .ok_or_else(|| ("evidence", format!("{commit} is no commit of this project")))?;
        if git(root, &["merge-base", &full, "HEAD"]).as_deref() != Some(full.as_str()) {
            return Err((
                "evidence",
                "the commit is not on the main checkout's branch".into(),
            ));
        }
        let made = git(
            root,
            &["log", "-1", "--no-show-signature", "--format=%ct", &full],
        )
        .and_then(|t| t.parse::<i64>().ok());
        let claimed = js::date_parse(&item.claimed_at);
        if made
            .zip(claimed)
            .is_none_or(|(m, c)| m < c.div_euclid(1000))
        {
            return Err(("evidence", "the commit is older than the claim".into()));
        }
        let note = format!("the supervisor: commit {}", js::slice_to(&full, 12));
        backlog::resolve_backlog_item(root, slug, Status::Done, Some(&note))
            .map(drop)
            .map_err(|why| ("store", why.message().to_string()))
    }

    /// What the app shows.
    pub fn pull_view(&self, project: &str, work_dir: &str) -> Value {
        let (day, minute) = local(self.now_ms());
        let pulls = match self.pulls(project) {
            Ok(pulls) => pulls,
            Err(why) => return json!({"stage": "off", "error": why}),
        };
        let policy = self.pull_policy(project, work_dir);
        let file = self
            .dir(project)
            .and_then(|d| fsx::read_text(&d.join(POLICY_FILE)).ok())
            .and_then(|t| json::parse(&t));
        let (stage, error) = match &policy {
            Err((_, why)) => ("off", Some(why.clone())),
            Ok(_) if pulls["off"] == true => ("off", None),
            Ok(p) if !p.enabled => ("off", None),
            Ok(p) if p.on && self.state(project)["mode"] == "autonomous" => ("on", None),
            Ok(_) => ("shadow", None),
        };
        let today = rows(&pulls)
            .filter(|r| since_today(str_of(r, "day"), &day) && r["stage"] != "refused")
            .count();
        json!({
            "stage": stage,
            "error": error,
            "policy": file,
            "digest": policy.as_ref().ok().map(|p| p.digest.clone()),
            "perDay": policy.as_ref().ok().map(|p| p.per_day),
            "opensInMinutes": policy.as_ref().ok().map(|p| p.minutes_until_open(minute)),
            "today": today,
            "marks": pulls["marks"],
            "waiting": pulls["last"],
            "pulls": rows(&pulls).rev().take(50).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_threshold_nobody_could_read_counts_as_passed() {
        let host = pull_policy::Host {
            max_load: Some(8.0),
            min_free_memory_pct: Some(30.0),
            max_swap_mb: Some(1000.0),
            min_free_disk_gb: None,
        };
        let calm = Reading {
            load: 2.0,
            cores: 8.0,
            free_memory_pct: 60.0,
            swap_gb: 0.0,
            free_disk_gb: 100.0,
        };
        assert_eq!(pressed(&host, Some(&calm)), None);
        for bad in [
            Some(Reading { load: 9.0, ..calm }),
            Some(Reading {
                free_memory_pct: 10.0,
                ..calm
            }),
            Some(Reading {
                swap_gb: 5.0,
                ..calm
            }),
            None,
        ] {
            assert!(pressed(&host, bad.as_ref()).is_some(), "{bad:?}");
        }
        assert_eq!(pressed(&pull_policy::Host::default(), None), None);
    }
}
