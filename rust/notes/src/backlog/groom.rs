//! `backlog-groom.ts`: what looks wrong with a backlog. Reads only; acting on
//! a finding is the user's call.

use std::collections::HashSet;

use marvin_base::js;

use super::{BacklogItem, Severity, extract_path_refs, related_backlog_items};

const DEFAULT_STALE_DAYS: f64 = 30.0;
const DEFAULT_UNREVIEWED_DAYS: f64 = 7.0;
const DEFAULT_HIGH_SEVERITY_DAYS: f64 = 14.0;
const DEFAULT_MAX_FINDINGS: usize = 25;

/// In report order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Duplicate,
    DanglingReference,
    Unreviewed,
    AgingBug,
    AgingHighSeverity,
    BlockedWithoutReason,
    Stale,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Duplicate => "duplicate",
            Kind::DanglingReference => "dangling-reference",
            Kind::Unreviewed => "unreviewed",
            Kind::AgingBug => "aging-bug",
            Kind::AgingHighSeverity => "aging-high-severity",
            Kind::BlockedWithoutReason => "blocked-without-reason",
            Kind::Stale => "stale",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub kind: Kind,
    pub item: BacklogItem,
    pub related: Vec<BacklogItem>,
    pub detail: String,
    pub suggestion: &'static str,
}

#[derive(Debug, Clone)]
pub struct Report {
    pub scanned: usize,
    pub live: usize,
    pub findings: Vec<Finding>,
    pub truncated: bool,
}

pub struct Options<'a> {
    pub now_ms: i64,
    pub stale_days: Option<f64>,
    pub unreviewed_days: Option<f64>,
    pub high_severity_days: Option<f64>,
    pub max_findings: Option<usize>,
    /// Does a path-like reference exist on disk?
    pub file_exists: Option<&'a dyn Fn(&str) -> bool>,
}

impl Options<'_> {
    pub fn at(now_ms: i64) -> Self {
        Options {
            now_ms,
            stale_days: None,
            unreviewed_days: None,
            high_severity_days: None,
            max_findings: None,
            file_exists: None,
        }
    }
}

/// Age in days, or nothing when the date cannot be read.
fn days_between(now_ms: i64, iso: &str) -> Option<f64> {
    Some((now_ms - js::date_parse(iso)?) as f64 / 86_400_000.0)
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn finding(kind: Kind, item: &BacklogItem, detail: String, suggestion: &'static str) -> Finding {
    Finding {
        kind,
        item: item.clone(),
        related: Vec::new(),
        detail,
        suggestion,
    }
}

pub fn groom_backlog(items: &[BacklogItem], opts: &Options) -> Report {
    let stale_days = opts.stale_days.unwrap_or(DEFAULT_STALE_DAYS);
    let unreviewed_days = opts.unreviewed_days.unwrap_or(DEFAULT_UNREVIEWED_DAYS);
    let high_days = opts
        .high_severity_days
        .unwrap_or(DEFAULT_HIGH_SEVERITY_DAYS);
    let max = opts.max_findings.unwrap_or(DEFAULT_MAX_FINDINGS);

    let live: Vec<BacklogItem> = items
        .iter()
        .filter(|i| !i.status.is_resolved())
        .cloned()
        .collect();
    let mut findings: Vec<Finding> = Vec::new();

    // One finding per cluster, not one from each side.
    let mut clustered: HashSet<String> = HashSet::new();
    for item in &live {
        if clustered.contains(&item.id) {
            continue;
        }
        let related = related_backlog_items(item, &live);
        if related.is_empty() {
            continue;
        }
        clustered.insert(item.id.clone());
        clustered.extend(related.iter().map(|r| r.id.clone()));
        let names: Vec<String> = related.iter().map(|r| format!("`{}`", r.id)).collect();
        let mut found = finding(
            Kind::Duplicate,
            item,
            format!(
                "looks like the same work as {}: {}",
                plural(related.len(), "other item"),
                names.join(", ")
            ),
            "merge into one item, or resolve the ones already covered",
        );
        found.related = related;
        findings.push(found);
    }

    let mut flagged: HashSet<String> = findings.iter().map(|f| f.item.id.clone()).collect();
    for item in &live {
        let age_created = days_between(opts.now_ms, &item.created);
        let age_updated = days_between(opts.now_ms, &item.updated);
        let before = findings.len();

        if item.status == super::Status::Provisional
            && let Some(age) = age_created
            && age >= unreviewed_days
        {
            findings.push(finding(
                Kind::Unreviewed,
                item,
                format!("auto-captured {} days ago and never reviewed", days(age)),
                "keep it (\u{2192} open) or dismiss it",
            ));
        }

        if let Some(exists) = opts.file_exists {
            // Only paths written with a folder: a bare name cannot be resolved.
            let mut seen = HashSet::new();
            let missing: Vec<String> = extract_path_refs(&format!("{}\n{}", item.title, item.body))
                .into_iter()
                .filter(|p| seen.insert(p.clone()))
                .filter(|p| p.contains('/') && !exists(p))
                .collect();
            if !missing.is_empty() {
                let names: Vec<String> = missing.iter().map(|p| format!("`{p}`")).collect();
                findings.push(finding(
                    Kind::DanglingReference,
                    item,
                    format!(
                        "references {} that no longer exist: {}",
                        if missing.len() == 1 {
                            "a file"
                        } else {
                            "files"
                        },
                        names.join(", ")
                    ),
                    "check whether this work already landed, or the path moved",
                ));
            }
        }

        if item.severity == Severity::High
            && item.status == super::Status::Open
            && let Some(age) = age_created
            && age >= high_days
        {
            findings.push(finding(
                Kind::AgingHighSeverity,
                item,
                format!("filed HIGH {} days ago and still untouched", days(age)),
                "do it now, or downgrade \u{2014} a high that sits is mislabelled",
            ));
        }

        // A bug is wrong now and does not become less so by being ignored.
        if item.kind == "bug"
            && !item.blocked
            && let Some(age) = age_updated
            && age >= high_days
        {
            findings.push(finding(
                Kind::AgingBug,
                item,
                format!("a bug, untouched for {} days", days(age)),
                "fix it, or say why it's tolerable and downgrade to chore",
            ));
        }

        if item.blocked && js::trim(&item.blocked_on).is_empty() {
            findings.push(finding(
                Kind::BlockedWithoutReason,
                item,
                "marked blocked with no note about what it's waiting on".into(),
                "record what unblocks it, or clear the blocked flag",
            ));
        }

        if findings.len() > before {
            flagged.insert(item.id.clone());
        }
        // Staleness last, the weakest signal. Blocked items wait on someone
        // else, and an open question is a state, not a problem.
        if !item.blocked
            && item.kind != "investigate"
            && let Some(age) = age_updated
            && age >= stale_days
            && !flagged.contains(&item.id)
        {
            flagged.insert(item.id.clone());
            findings.push(finding(
                Kind::Stale,
                item,
                format!("untouched for {} days", days(age)),
                "still wanted? resolve it or leave a note on why it's parked",
            ));
        }
    }

    findings.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.item.severity.rank().cmp(&b.item.severity.rank()))
            .then_with(|| js::locale_compare(&a.item.id, &b.item.id))
    });
    let truncated = findings.len() > max;
    findings.truncate(max);
    Report {
        scanned: items.len(),
        live: live.len(),
        findings,
        truncated,
    }
}

fn days(age: f64) -> String {
    js::number_to_string(age.floor())
}

/// For the chat: says plainly that these are suggestions.
pub fn render_groom_report(report: &Report) -> String {
    if report.findings.is_empty() {
        return format!(
            "Backlog looks healthy \u{2014} {} live of {} total, nothing stale, duplicated, or unreviewed.",
            report.live, report.scanned
        );
    }
    let lines: Vec<String> = report
        .findings
        .iter()
        .map(|f| {
            format!(
                "- [{}] `{}` ({}) \u{2014} {}. \u{2192} {}",
                f.kind.as_str(),
                f.item.id,
                f.item.severity.as_str(),
                f.detail,
                f.suggestion
            )
        })
        .collect();
    format!(
        "Backlog groom \u{2014} {} live of {} total, {}{}:\n{}\n\n\
         These are HEURISTICS, not conclusions \u{2014} relay them and let the user decide. \
         Do not resolve, merge, re-prioritise, or edit any item on the strength of \
         this report alone.",
        report.live,
        report.scanned,
        plural(report.findings.len(), "finding"),
        if report.truncated {
            " (capped; more remain)"
        } else {
            ""
        },
        lines.join("\n")
    )
}
