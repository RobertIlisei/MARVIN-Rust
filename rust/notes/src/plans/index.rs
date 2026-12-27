//! `plans-index.ts`: `.marvin/plans.md`, one line per plan file.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js};
use regex::Regex;

const INDEX_HEADER: &str = "# Plans";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSummary {
    pub slug: String,
    pub title: String,
    pub done: usize,
    pub total: usize,
}

static HEADING: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"^#{ws}+({dot}+)", ws = js::WS, dot = js::DOT)).ok());
static PLAN_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^Plan{ws}*[\x{{2014}}\x{{2013}}-]{ws}*",
        ws = js::WS
    ))
    .ok()
});
static CHECKBOX: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"^{ws}*[-*]{ws}+\[( |x|X)\]", ws = js::WS)).ok());

/// Every place `^` matches with JavaScript's `m` flag.
fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(
        text.char_indices()
            .filter(|(_, c)| js::is_line_terminator(*c))
            .map(|(i, c)| i + c.len_utf8()),
    )
}

pub fn summarise_plan(slug: &str, content: &str) -> PlanSummary {
    let heading = HEADING.as_ref().and_then(|re| {
        line_starts(content).find_map(|i| re.captures(&content[i..])?.get(1).map(|m| m.as_str()))
    });
    let heading = js::trim(heading.unwrap_or_default());
    let title = match PLAN_PREFIX.as_ref() {
        Some(re) => re.replace(heading, ""),
        None => heading.into(),
    };
    let title = js::trim(&title);
    let title = if title.is_empty() {
        slug.replace('-', " ")
    } else {
        title.to_string()
    };

    let (mut done, mut total) = (0, 0);
    let mut from = 0;
    for start in line_starts(content) {
        if start < from {
            continue;
        }
        let rest = &content[start..];
        match CHECKBOX.as_ref().and_then(|re| re.find(rest)) {
            Some(found) => {
                total += 1;
                if found.as_str().ends_with("[x]") || found.as_str().ends_with("[X]") {
                    done += 1;
                }
                from = start + found.end();
            }
            // Every start inside the same run of spaces fails the same way.
            None => from = start + (rest.len() - rest.trim_start_matches(js::is_ws).len()),
        }
    }
    PlanSummary {
        slug: slug.to_string(),
        title,
        done,
        total,
    }
}

pub fn progress_label(p: &PlanSummary) -> String {
    if p.total == 0 {
        String::new()
    } else if p.done >= p.total {
        format!("\u{2713} {}/{}", p.done, p.total)
    } else {
        format!("{}/{}", p.done, p.total)
    }
}

/// Rewrite the index, newest plan first. Returns how many it lists.
pub fn rewrite_plans_index(work_dir: &Path) -> Result<usize, String> {
    let dir = work_dir.join(".marvin").join("plans");
    let Ok(mut files) = fsx::read_dir_names(&dir) else {
        return Ok(0);
    };
    files.retain(|f| f.ends_with(".md"));
    if files.is_empty() {
        return Ok(0);
    }
    let mut plans: Vec<(PlanSummary, f64)> = files
        .iter()
        .filter_map(|f| {
            let path = dir.join(f);
            let slug = f.strip_suffix(".md")?;
            let content = fsx::read_text(&path).ok()?;
            let mtime = fsx::mtime_ms(&fs::metadata(&path).ok()?);
            Some((summarise_plan(slug, &content), mtime))
        })
        .collect();
    plans.sort_by(|a, b| b.1.total_cmp(&a.1));

    let lines: Vec<String> = plans
        .iter()
        .map(|(plan, _)| {
            let progress = progress_label(plan);
            let progress = if progress.is_empty() {
                progress
            } else {
                format!(" \u{2014} {progress}")
            };
            format!("- [[plans/{}|{}]]{progress}", plan.slug, plan.title)
        })
        .collect();
    let body = format!(
        "{INDEX_HEADER}\n\n\
         One line per plan in `.marvin/plans/`, newest first, with checkbox \
         progress. The app owns these files (ADR-0052) \u{2014} it renders the tracked \
         plan spine into them, so edit the plan through MARVIN rather than here.\n\n\
         {}\n",
        lines.join("\n")
    );
    let out = work_dir.join(".marvin").join("plans.md");
    fs::write(&out, body).map_err(|e| fsx::node_error(&e, "open", &out))?;
    Ok(plans.len())
}
