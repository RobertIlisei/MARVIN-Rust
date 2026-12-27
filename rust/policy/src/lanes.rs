//! Lanes (ADR-0107) — which repo-relative paths a shared-checkout tab owns.
//!
//! Path semantics are prefix-by-segment: `src/api` owns `src/api/x.ts` and
//! `src/api`, not `src/api-v2/x.ts`. The root lane `.` owns everything.

use crate::paths::physical_path;
use crate::posix;

/// No leading `./` or `/`, no trailing `/`.
pub fn normalise_rel(p: &str) -> String {
    p.strip_prefix("./")
        .unwrap_or(p)
        .trim_end_matches('/')
        .trim_start_matches('/')
        .to_string()
}

/// Is `rel_path` (repo-relative) inside one of `lane`'s prefixes?
pub fn is_inside_lane<S: AsRef<str>>(rel_path: &str, lane: &[S]) -> bool {
    let rel = normalise_rel(rel_path);
    lane.iter().any(|raw| {
        let prefix = normalise_rel(raw.as_ref());
        prefix.is_empty()
            || prefix == "."
            || rel == prefix
            || rel
                .strip_prefix(&prefix)
                .is_some_and(|r| r.starts_with('/'))
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LaneVerdict {
    pub inside: bool,
    pub rel: String,
}

/// Is a tool's target inside the lane? `None` when it is outside the checkout
/// entirely. `cwd` resolves a relative `checkout`.
pub fn lane_verdict<S: AsRef<str>>(
    target: &str,
    lane: &[S],
    checkout: &str,
    cwd: &str,
) -> Option<LaneVerdict> {
    let abs = if posix::is_absolute(target) {
        target.to_string()
    } else {
        posix::resolve(cwd, &[checkout, target])
    };
    let rel = posix::relative(cwd, &posix::resolve(cwd, &[checkout]), &abs);
    if rel.is_empty() {
        return Some(LaneVerdict {
            inside: is_inside_lane(".", lane),
            rel: ".".into(),
        });
    }
    if rel.starts_with("..") || posix::is_absolute(&rel) {
        return None;
    }
    // A link inside the lane that leads out of it is out of it.
    let root = posix::resolve(cwd, &[checkout]);
    let led = posix::relative(
        cwd,
        &physical_path(&root, false).unwrap_or_else(|| checkout.to_string()),
        &physical_path(&abs, false).unwrap_or_else(|| abs.clone()),
    );
    Some(LaneVerdict {
        inside: is_inside_lane(&rel, lane) && is_inside_lane(&led, lane),
        rel,
    })
}

/// Human line for the confirm.
pub fn describe_lane<S: AsRef<str>>(lane: &[S]) -> String {
    let shown = lane
        .iter()
        .take(4)
        .map(|l| {
            let n = normalise_rel(l.as_ref());
            if n.is_empty() { ".".into() } else { n }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if lane.len() > 4 {
        format!("{shown} (+{} more)", lane.len() - 4)
    } else {
        shown
    }
}
