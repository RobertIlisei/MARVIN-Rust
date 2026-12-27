//! The paths that call for an advisor or a security review.

use std::sync::LazyLock;

use crate::posix;
use crate::util::re;

const EXEMPT_SUFFIXES: [&str; 11] = [
    ".test.ts",
    ".test.tsx",
    ".test.js",
    ".test.jsx",
    ".spec.ts",
    ".spec.tsx",
    ".spec.js",
    ".spec.jsx",
    "_test.go",
    "_test.py",
    "test_",
];

type Patterns = Vec<(regex::Regex, &'static str)>;

fn compiled(table: &[(&'static str, &'static str)]) -> Patterns {
    table.iter().map(|(p, l)| (re(p), *l)).collect()
}

static ADR: LazyLock<Patterns> = LazyLock::new(|| {
    compiled(&[
        (r"(^|/)auth(/|\.)", "auth surface"),
        (r"(^|/)login(/|\.)", "auth/login surface"),
        (r"(^|/)session(/|\.)", "session/auth surface"),
        (r"(^|/)credentials?(/|\.)", "credentials surface"),
        (r"(^|/)migrations?/", "DB migration"),
        (r"(^|/)schema(/|\.|$)", "schema definition"),
        (r"(^|/)\.github/workflows/", "CI workflow"),
        (r"(?i-u)(^|/)Dockerfile($|\.)", "container image"),
        (r"(?i-u)(^|/)docker-compose", "container orchestration"),
        (r"(^|/)policy(/|\.|$)", "policy / permission surface"),
        (r"(^|/)permission", "permission surface"),
        (r"(?i-u)\.sql$", "SQL/migration file"),
    ])
});

static SHIP: LazyLock<Patterns> = LazyLock::new(|| {
    compiled(&[
        (r"(^|/)\.gitlab-ci\.ya?ml$", "CI pipeline"),
        (r"(^|/)\.gitlab/", "CI pipeline"),
        (
            r"(^|/)(Jenkinsfile|\.circleci/|\.buildkite/|azure-pipelines\.ya?ml|bitbucket-pipelines\.ya?ml)",
            "CI pipeline",
        ),
        (r"(^|/)sudoers", "sudo grant"),
        (r"(^|/)\.env(\.|$)", "environment secrets"),
        (r"(^|/)secrets?(/|\.)", "secrets"),
        (r"(?i-u)\.(sh|bash|zsh)$", "shell-execution path"),
        (
            r"(?i-u)(token|password|passwd|keychain|sandbox|tool-policy)",
            "credential / sandbox surface",
        ),
        (
            r"(?i-u)(^|/)compose(\.[a-z0-9.-]+)?\.ya?ml$",
            "container orchestration",
        ),
    ])
});

fn first(patterns: &Patterns, rel: &str) -> Option<&'static str> {
    patterns
        .iter()
        .find(|(re, _)| re.is_match(rel))
        .map(|(_, label)| *label)
}

pub fn is_exempt_from_adr_triggers(target: &str) -> bool {
    let lower = target.to_lowercase();
    EXEMPT_SUFFIXES
        .iter()
        .any(|s| lower.ends_with(s) || lower.contains(&format!("/{s}")))
        || ["/tests/", "/__tests__/", "/test/", "/spec/"]
            .iter()
            .any(|d| lower.contains(d))
}

pub fn match_adr_trigger(cwd: &str, target: &str) -> Option<&'static str> {
    let abs = if target.starts_with('/') {
        target.to_string()
    } else {
        posix::join(cwd, target)
    };
    first(&ADR, &posix::relative(cwd, &abs))
}

pub fn matching_boundary(rel: &str) -> Option<&'static str> {
    if is_exempt_from_adr_triggers(rel) {
        return None;
    }
    first(&ADR, rel).or_else(|| first(&SHIP, rel))
}
