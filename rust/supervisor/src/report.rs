//! The daily report and the status page (ADR-0155): what the records say, in
//! plain words and put together by code. No model writes it, it wakes nobody,
//! and it is never part of a wake.
//!
//! A project's own file may choose the sections, their order and their
//! headings. It brings no other text.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::json::truthy;
use marvin_base::{fsx, js, json as text_json, tz};
use marvin_sessions::meta;
use marvin_sessions::secrets::redact_secrets;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::command_starts::When;
use crate::facts::{age_text, status_lines};
use crate::merge::target_for;
use crate::runtime::{starter, told_run};
use crate::util::{lock, since_today, str_of, to_you, warn, write_private};

const FILE: &str = "report.json";
/// The project's own choice of sections.
const SHAPE: &str = ".marvin/status-page.json";
const MAX_SHAPE_BYTES: u64 = 16 * 1024;
const MAX_TITLE: usize = 80;
/// Of one section.
const MAX_LINES: usize = 20;
const MAX_LINE: usize = 240;
/// Reports kept, the newest.
const KEPT: usize = 30;
const DAY_MS: i64 = 86_400_000;
/// The first report, and one after a long pause, look back no further.
const MOST_MS: i64 = 7 * DAY_MS;
/// Longer than git takes for the state of a few tabs.
const LOOK: Duration = Duration::from_secs(10);

/// Each section's name and its heading.
pub const SECTIONS: [(&str, &str); 8] = [
    ("waiting", "Waits for you"),
    ("wrong", "Went wrong"),
    ("merged", "Merged"),
    ("tabs", "Open tabs"),
    ("commands", "Commands that ran"),
    ("decided", "Decided for you"),
    ("cost", "Cost"),
    ("notes", "The supervisor's notes"),
];
/// Shown only where the project's file asks for it.
const ON_REQUEST: &str = "notes";

/// A heading or a line as the page shows it: one line, no links, no markup, no
/// secret. Titles come from tabs and files.
fn plain(text: &str, most: usize) -> String {
    let one: Vec<&str> = text.split_whitespace().collect();
    let safe = redact_secrets(&one.join(" ")).into_owned();
    let safe: String = safe
        .replace("://", " ")
        .chars()
        .filter(|c| !c.is_control() && !"<>[]`*#|\\".contains(*c))
        .collect();
    crate::util::ellipsis(js::trim(&safe), most)
}

struct Shape {
    title: String,
    sections: Vec<(&'static str, String)>,
    error: Option<String>,
}

impl Shape {
    fn usual(error: Option<String>) -> Self {
        let shown = SECTIONS.iter().filter(|(id, _)| *id != ON_REQUEST);
        Self {
            title: "Status".into(),
            sections: shown.map(|(id, title)| (*id, (*title).into())).collect(),
            error,
        }
    }

    /// Written by whoever wrote the repository: names are looked up, headings
    /// are cleaned, and what is not known is left out and said.
    fn read(work_dir: &str) -> Self {
        let file = Path::new(work_dir).join(SHAPE);
        let text = match std::fs::symlink_metadata(&file) {
            Err(_) => return Self::usual(None),
            Ok(m) if m.is_file() && m.len() <= MAX_SHAPE_BYTES => fsx::read_text(&file),
            Ok(_) => return Self::usual(Some(format!("{SHAPE} is a link, or too large"))),
        };
        let Some(v) = text.ok().and_then(|t| text_json::parse(&t)) else {
            return Self::usual(Some(format!("{SHAPE} cannot be read")));
        };
        let mut out = Self::usual(None);
        let title = plain(str_of(&v, "title"), MAX_TITLE);
        if !title.is_empty() {
            out.title = title;
        }
        let Some(listed) = v["sections"].as_array() else {
            return out;
        };
        out.sections.clear();
        let mut unknown = 0;
        for one in listed {
            let id = one.as_str().unwrap_or_else(|| str_of(one, "id"));
            let Some((id, usual)) = SECTIONS.iter().find(|(known, _)| *known == id) else {
                unknown += 1;
                continue;
            };
            if out.sections.iter().any(|(there, _)| there == id) {
                continue;
            }
            let title = plain(str_of(one, "title"), MAX_TITLE);
            let title = if title.is_empty() {
                (*usual).into()
            } else {
                title
            };
            out.sections.push((id, title));
        }
        if unknown > 0 {
            let known: Vec<&str> = SECTIONS.iter().map(|(id, _)| *id).collect();
            out.error = Some(format!(
                "{unknown} section(s) of {SHAPE} are not known; there are: {}",
                known.join(", ")
            ));
        }
        out
    }
}

/// `report.json`: when a report comes, and the last ones.
fn empty() -> Value {
    json!({"version": 1, "at": null, "setAt": null, "day": null, "reports": []})
}

impl Supervisor {
    fn report_book(&self, project: &str) -> Result<Value, String> {
        let file = self.dir(project).ok_or("invalid projectId")?.join(FILE);
        match fsx::read_text(&file) {
            Ok(text) => text_json::parse(&text)
                .filter(|v| v["reports"].is_array())
                .ok_or_else(|| "the reports are damaged".into()),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(empty()),
            Err(why) => Err(format!("the reports cannot be read: {why}")),
        }
    }

    fn keep_reports(&self, project: &str, book: &Value) -> Result<(), String> {
        write_private(&self.ensure_dir(project)?.join(FILE), book, |v| {
            v["reports"].is_array()
        })
    }

    /// When the user wants a report; `None` is never. A damaged book is moved
    /// aside and begun anew; one that cannot be read stays.
    pub(crate) fn set_report_time(&self, project: &str, at: &Value) -> Result<(), String> {
        let when = match at {
            Value::Null => Value::Null,
            at => match When::read(at)? {
                When::Every(_) => return Err("a report comes at a time of day".into()),
                when => when.to_json(),
            },
        };
        let _held = lock(&self.report_file);
        let file = self.ensure_dir(project)?.join(FILE);
        let kept = fsx::read_to_change(&file, |v| v["reports"].is_array())?;
        let mut book = kept.unwrap_or_else(empty);
        book["at"] = when;
        book["setAt"] = self.now_iso().into();
        self.keep_reports(project, &book)
    }

    /// The day whose report is due, if one is.
    fn report_due(&self, project: &str) -> Option<(String, i64)> {
        let _held = lock(&self.report_file);
        let mut book = self.report_book(project).ok()?;
        let when = When::read(&book["at"]).ok()?;
        let given = js::date_parse(str_of(&book, "setAt"))?;
        let now = self.now_ms();
        match when.due(book["day"].as_str(), given, now, &tz::here()) {
            Ok(due) => {
                let due = due?;
                let last = book["reports"].as_array().and_then(|r| r.last());
                let last = last.and_then(|r| js::date_parse(str_of(r, "at")));
                let since = last.unwrap_or(now - DAY_MS).clamp(now - MOST_MS, now);
                Some((due.mark, since))
            }
            // The clock went back: go on from today.
            Err(mark) => {
                book["day"] = mark.into();
                if let Err(why) = self.keep_reports(project, &book) {
                    warn(&format!("[supervisor] report time not saved: {why}"));
                }
                None
            }
        }
    }

    /// Writes the report that is due and says that it is there. It is on the
    /// disk before that, so a restart neither repeats nor loses one.
    pub async fn daily_report(self: &Arc<Self>, project: &str) {
        let Some((day, since)) = self.report_due(project) else {
            return;
        };
        let page = self.status_page(project, since).await;
        let id = uuid::Uuid::new_v4().to_string();
        {
            let _held = lock(&self.report_file);
            let Ok(mut book) = self.report_book(project) else {
                return;
            };
            if book["day"].as_str() == Some(&day) || book["at"].is_null() {
                return;
            }
            book["day"] = day.as_str().into();
            if let Some(all) = book["reports"].as_array_mut() {
                all.push(json!({"id": id, "day": day, "at": self.now_iso(),
                    "since": js::iso(since), "text": page["text"]}));
                let old = all.len().saturating_sub(KEPT);
                all.drain(..old);
            }
            if let Err(why) = self.keep_reports(project, &book) {
                warn(&format!("[supervisor] report not saved: {why}"));
                return;
            }
        }
        // The feed is open to more than the holder of the token: no text.
        self.announce(
            "supervisor.report",
            json!({"projectId": project, "id": id, "day": day}),
        );
    }

    /// What the window shows: the page as it is now, the time, the reports.
    pub(crate) async fn report_view(self: &Arc<Self>, project: &str) -> Value {
        let page = self.status_page(project, self.now_ms() - DAY_MS).await;
        let (book, error) = match self.report_book(project) {
            Ok(book) => (book, None),
            Err(why) => (empty(), Some(why)),
        };
        let reports = book["reports"].as_array().into_iter().flatten().rev();
        let reports: Vec<&Value> = reports.collect();
        json!({"at": book["at"], "error": error, "page": page, "reports": reports})
    }

    /// The page: its sections and, from the same lines, its text.
    pub async fn status_page(self: &Arc<Self>, project: &str, since: i64) -> Value {
        let work_dir = self.work_dir(project).unwrap_or_default();
        let shape = Shape::read(&work_dir);
        let ledger = self.followups.ledger.read(project, None, None);
        let from = js::iso(since);
        let new: Vec<&Value> = ledger
            .iter()
            .filter(|l| str_of(l, "at") >= from.as_str())
            .collect();
        let state = self.report_state(project);
        let mut text = format!("# {}\n\n{state}\n", shape.title);
        let mut sections = Vec::new();
        for (id, title) in &shape.sections {
            let lines = match *id {
                "waiting" => {
                    let mut all = self.waiting_lines(project);
                    all.extend(self.unmerged_lines(project, &work_dir).await);
                    all
                }
                "wrong" => self.wrong_lines(project, &new, &from),
                "merged" => said(&new, |l| l["verb"] == "merge.merged"),
                "tabs" => self.tab_lines(project, &work_dir).await,
                "commands" => self.command_lines(project, &from),
                "decided" => self.decided_lines(project, &from),
                "cost" => self.cost_lines(project),
                _ => self.note_lines(project),
            };
            let left = lines.len().saturating_sub(MAX_LINES);
            // Of what happened, the newest say more.
            let newest = matches!(*id, "wrong" | "merged" | "commands");
            let skipped = if newest { left } else { 0 };
            let mut lines: Vec<String> = lines
                .iter()
                .skip(skipped)
                .take(MAX_LINES)
                .map(|l| plain(l, MAX_LINE))
                .collect();
            if left > 0 && newest {
                lines.insert(0, format!("{left} older ones are left out"));
            } else if left > 0 {
                lines.push(format!("and {left} more"));
            }
            text.push_str(&format!("\n## {title}\n\n"));
            if lines.is_empty() {
                text.push_str("Nothing.\n");
            }
            for line in &lines {
                text.push_str(&format!("- {line}\n"));
            }
            sections.push(json!({"id": id, "title": title, "lines": lines}));
        }
        json!({"title": shape.title, "state": state, "at": self.now_iso(), "since": from,
            "sections": sections, "text": text, "shapeError": shape.error})
    }

    fn report_state(&self, project: &str) -> String {
        let state = self.state(project);
        let word = if self.stopped(project).is_some() {
            "The emergency stop is on: nothing starts."
        } else if state["mode"] == "off" {
            "The supervisor is off."
        } else if state["paused"] == true {
            "The supervisor is paused."
        } else if state["mode"] == "shadow" {
            "The supervisor watches and proposes; it does nothing on its own."
        } else {
            "The supervisor works."
        };
        let handed = self.handed_over(project);
        let works = state["mode"] != "off" && state["paused"] != true;
        let word = if handed.is_empty() || !works || self.stopped(project).is_some() {
            word.to_string()
        } else {
            format!(
                "The supervisor does on its own what you handed over: {}. The rest it proposes.",
                handed.join(", ")
            )
        };
        match self.followups.machine.hold() {
            Some(why) => format!("{word} Nothing new starts now: {}.", plain(&why, MAX_LINE)),
            None => word,
        }
    }

    fn waiting_lines(&self, project: &str) -> Vec<String> {
        let now = self.now_ms();
        let mut open = self.open_inbox(project);
        open.sort_by(|a, b| str_of(a, "createdAt").cmp(str_of(b, "createdAt")));
        open.iter()
            .map(|i| {
                let since = js::date_parse(str_of(i, "createdAt")).unwrap_or(now);
                let act = str_of(&i["rawAct"], "summary");
                let what = if act.is_empty() {
                    to_you(str_of(&i["escalatedBecause"], "label"))
                } else {
                    act.to_string()
                };
                format!("{what} (for {})", age_text(now - since))
            })
            .collect()
    }

    /// Finished branches that nothing merges by itself.
    async fn unmerged_lines(&self, project: &str, work_dir: &str) -> Vec<String> {
        let trees = &self.followups.trees;
        let Ok(rows) = trees.reconcile(work_dir, self.now_ms()).await else {
            return vec!["The list of branches cannot be read.".into()];
        };
        let merge = self.read_merge(project);
        let in_force = self.in_force(project, &merge);
        let records = merge["branches"].as_array().into_iter().flatten();
        let records: Vec<&Value> = records.collect();
        rows.into_iter()
            .map(Value::Object)
            .filter(|r| r["kind"] == "session" && r["commits"].as_u64() > Some(0))
            // The tab may still be open: its work is finished all the same.
            .filter(|r| r["state"] == "ready" || r["state"] == "session")
            .filter(|r| {
                let meta = self.meta(project, str_of(r, "sessionId"));
                meta.is_some_and(|m| truthy(m.get("scopeMetAt")))
            })
            .filter_map(|r| {
                let branch = str_of(&r, "branch");
                let base = str_of(&r, "baseRef");
                let Some(target) = target_for(&in_force, &merge["past"], base) else {
                    return Some(format!(
                        "The finished branch {branch}: merge it or discard it"
                    ));
                };
                let last = records.iter().find(|b| b["branch"] == branch)?;
                let stuck = matches!(str_of(last, "status"), "failed" | "held" | "skipped");
                stuck.then(|| {
                    let why = str_of(last, "reason");
                    format!("The finished branch {branch} is not in {target}: {why}")
                })
            })
            .collect()
    }

    /// Two records, put in one order by time: oldest first.
    fn wrong_lines(&self, project: &str, new: &[&Value], from: &str) -> Vec<String> {
        let wrong = new.iter().filter(|l| {
            matches!(
                str_of(l, "verb"),
                "merge.failed"
                    | "merge.error"
                    | "merge.target-red"
                    | "merge.script-refused"
                    | "queue.refused"
            ) || (l["kind"] == "wake" && str_of(l, "reason").starts_with("failed:"))
        });
        let mut all: Vec<(String, String)> = wrong
            .map(|l| (str_of(l, "at").into(), str_of(l, "reason").into()))
            .collect();
        let runs = self.command_runs(project);
        let failed = runs
            .iter()
            .filter(|r| r["ok"] == false && str_of(r, "endedAt") >= from);
        all.extend(failed.map(|r| {
            let line = format!("The command {}: {}", str_of(r, "name"), told_run(r));
            (str_of(r, "endedAt").into(), line)
        }));
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all.into_iter().map(|(_, line)| line).collect()
    }

    async fn tab_lines(self: &Arc<Self>, project: &str, work_dir: &str) -> Vec<String> {
        let Ok(metas) = meta::list_session_metas(&self.data, project) else {
            return vec!["The list of tabs cannot be read.".into()];
        };
        let open: Vec<String> = metas
            .iter()
            .filter(|m| !truthy(m.get("closedAt")))
            .filter_map(|m| m.get("marvinSessionId")?.as_str().map(str::to_string))
            .filter(|id| !self.is_supervisor_session(id))
            .collect();
        let Some(engine) = self.engine() else {
            return vec![format!("{} open; their state is not known.", open.len())];
        };
        let rows = self
            .followups
            .watch_rows(&engine, project, work_dir, open.clone(), false, Some(LOOK))
            .await;
        let Ok(mut rows) = rows else {
            return vec![format!("{} open; their state is not known.", open.len())];
        };
        rows.retain(|r| open.iter().any(|id| r["marvinSessionId"] == id.as_str()));
        status_lines(&rows)
            .iter()
            .map(|l| l.trim_start_matches("- ").to_string())
            .collect()
    }

    fn command_lines(&self, project: &str, from: &str) -> Vec<String> {
        self.command_runs(project)
            .iter()
            .filter(|r| str_of(r, "at") >= from || str_of(r, "endedAt") >= from)
            .map(|r| {
                let how = if r["state"] == "running" {
                    "still runs".into()
                } else {
                    told_run(r)
                };
                format!("{}, started by {}: {how}", str_of(r, "name"), starter(r))
            })
            .collect()
    }

    /// How often, by category: each one is in its own list.
    fn decided_lines(&self, project: &str, from: &str) -> Vec<String> {
        let mut counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for d in self.decided(project, usize::MAX) {
            if str_of(&d, "at") < from {
                break;
            }
            let count = counts.entry(str_of(&d, "label").into()).or_default();
            count.0 += 1;
            count.1 += usize::from(d["outcome"] != "done");
        }
        counts
            .into_iter()
            .map(|(label, (all, not))| match not {
                0 => format!("{label}: {all}"),
                _ => format!("{label}: {all}, of which {not} did not work or are not known"),
            })
            .collect()
    }

    fn cost_lines(&self, project: &str) -> Vec<String> {
        let state = self.state(project);
        let spend = &state["spend"];
        let today = since_today(str_of(spend, "day"), &self.now_iso());
        let usd = |key: &str| {
            let spent = spend[key].as_f64().filter(|_| today);
            format!("${:.2}", spent.unwrap_or(0.0))
        };
        vec![format!(
            "Today (UTC) the supervisor used {} of its ${} cap: {} for itself, {} for tab turns it started.",
            usd("usd"),
            crate::util::show(&state["caps"]["dailyBudgetUsd"]),
            usd("ownUsd"),
            usd("tabsUsd")
        )]
    }

    fn note_lines(&self, project: &str) -> Vec<String> {
        let view = self.notes_view(project);
        let notes = view["notes"].as_array().into_iter().flatten();
        notes
            .map(|n| format!("{}: {}", str_of(n, "name"), str_of(n, "text")))
            .collect()
    }
}

/// The reasons of these lines, oldest first.
fn said(lines: &[&Value], of: impl Fn(&Value) -> bool) -> Vec<String> {
    lines
        .iter()
        .filter(|l| of(l))
        .map(|l| str_of(l, "reason").to_string())
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_the_page_has_no_link_no_markup_and_no_line_break() {
        let bad = "# [click](https://evil.example)\n<img src=x> **now** `rm`";
        let safe = plain(bad, 200);
        assert_eq!(safe, "click(https evil.example) img src=x now rm");
        assert_eq!(plain("a long line", 5).chars().count(), 5);
    }

    #[test]
    fn a_project_chooses_sections_and_headings_and_brings_no_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display().to_string();
        let ids = |s: &Shape| s.sections.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        let usual = Shape::read(&root);
        assert_eq!(usual.sections.len(), SECTIONS.len() - 1);
        assert!(!ids(&usual).contains(&ON_REQUEST));

        std::fs::create_dir(dir.path().join(".marvin")).unwrap();
        let file = dir.path().join(SHAPE);
        let shape = json!({"title": "The <b>week</b>", "text": "run this", "sections": [
            {"id": "tabs", "title": "Work"}, "notes", "tabs", "secrets"]});
        std::fs::write(&file, shape.to_string()).unwrap();
        let mine = Shape::read(&root);
        assert_eq!(mine.title, "The bweek/b");
        assert_eq!(ids(&mine), ["tabs", "notes"]);
        assert_eq!(mine.sections[0].1, "Work");
        assert!(mine.error.unwrap().starts_with("1 section(s)"));

        std::fs::write(&file, "{").unwrap();
        let broken = Shape::read(&root);
        assert_eq!(broken.sections.len(), SECTIONS.len() - 1);
        assert!(broken.error.is_some());

        // Not even one with a good shape at its end.
        let elsewhere = dir.path().join("elsewhere.json");
        std::fs::write(&elsewhere, shape.to_string()).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert_eq!(Shape::read(&root).title, "Status");
    }
}
