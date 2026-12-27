//! `path-glob.ts`: `**` crosses folders, `*` and `?` stay inside one, the rest
//! is literal, and a plain folder matches everything under it.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use regex::Regex;
use serde_json::Value;

use crate::js;

pub const GLOBS_MAX: usize = 20;
pub const GLOB_MAX_LENGTH: usize = 200;

const COMPILED_MAX: usize = 512;

fn normalise(path: &str) -> String {
    let p = path.replace('\\', "/");
    p.strip_prefix("./").unwrap_or(&p).to_string()
}

/// `replace(/\*{3,}/g, "**")`.
fn collapse_stars(p: &str) -> String {
    let mut out = String::new();
    let mut run = 0;
    for c in p.chars() {
        run = if c == '*' { run + 1 } else { 0 };
        if run <= 2 {
            out.push(c);
        }
    }
    out
}

fn compile(pattern: &str) -> Option<Regex> {
    let mut p = normalise(js::trim(pattern))
        .trim_end_matches('/')
        .to_string();
    let anywhere = !p.contains('/');
    p = collapse_stars(&p);
    // `**/**/` is `**/`.
    while p.contains("**/**/") {
        p = p.replace("**/**/", "**/");
    }
    let chars: Vec<char> = p.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 1;
                if chars.get(i + 1) == Some(&'/') {
                    i += 1;
                    out.push_str(&format!("(?:{}*/)?", js::DOT));
                } else {
                    out.push_str(&format!("{}*", js::DOT));
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c => out.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
        i += 1;
    }
    let head = if anywhere {
        format!("(?:{}*/)?", js::DOT)
    } else {
        String::new()
    };
    Regex::new(&format!("^{head}{out}(?:/{}*)?$", js::DOT)).ok()
}

static COMPILED: LazyLock<Mutex<HashMap<String, Option<Regex>>>> = LazyLock::new(Mutex::default);

/// Does the repository-relative `path` match `pattern`?
pub fn matches_glob(path: &str, pattern: &str) -> bool {
    let re = {
        let mut cache = COMPILED.lock().unwrap_or_else(PoisonError::into_inner);
        match cache.get(pattern) {
            Some(re) => re.clone(),
            None => {
                let re = compile(pattern);
                if cache.len() >= COMPILED_MAX {
                    cache.clear();
                }
                cache.insert(pattern.to_string(), re.clone());
                re
            }
        }
    };
    re.is_some_and(|re| re.is_match(&normalise(path)))
}

pub fn matches_any_glob(path: &str, patterns: &[String]) -> bool {
    patterns.iter().any(|p| matches_glob(path, p))
}

/// A list of globs from a file the user can edit.
pub fn sanitize_globs(raw: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in raw.as_array().map(Vec::as_slice).unwrap_or_default() {
        let Some(item) = item.as_str() else { continue };
        let s = normalise(js::trim(item)).trim_end_matches('/').to_string();
        if s.is_empty() || js::len(&s) > GLOB_MAX_LENGTH || s.contains('\0') || out.contains(&s) {
            continue;
        }
        out.push(s);
        if out.len() >= GLOBS_MAX {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // path-glob.test.ts
    #[test]
    fn star_star_crosses_directories_and_a_leading_one_also_matches_the_root() {
        assert!(matches_glob("db/migrations/001.sql", "**/migrations/**"));
        assert!(matches_glob("migrations/001.sql", "**/migrations/**"));
        assert!(matches_glob("a/b/c.ts", "a/**/c.ts"));
        assert!(matches_glob("a/c.ts", "a/**/c.ts"));
    }

    #[test]
    fn single_star_and_question_stay_inside_one_segment() {
        assert!(matches_glob("src/a.ts", "src/*.ts"));
        assert!(!matches_glob("src/x/a.ts", "src/*.ts"));
        assert!(matches_glob("v1.txt", "v?.txt"));
        assert!(!matches_glob("v12.txt", "v?.txt"));
    }

    #[test]
    fn a_slashless_pattern_matches_the_name_at_any_depth() {
        assert!(matches_glob("a/b/schema.sql", "*.sql"));
        assert!(!matches_glob("a/b/schema.sqlx", "*.sql"));
        assert!(matches_glob("deploy/x.yml", "deploy"));
    }

    #[test]
    fn a_plain_directory_matches_everything_under_it() {
        assert!(matches_glob("apps/web/page.tsx", "apps/web"));
        assert!(!matches_glob("apps/website/page.tsx", "apps/web"));
    }

    #[test]
    fn everything_else_is_literal_and_a_long_star_run_is_harmless() {
        assert!(matches_glob("a+(b).ts", "a+(b).ts"));
        assert!(!matches_glob("aab.ts", "a+(b).ts"));
        assert!(!matches_glob(
            &"a".repeat(5_000),
            &format!("{}b", "*".repeat(60))
        ));
    }

    #[test]
    fn a_chain_of_star_star_slash_groups_cannot_hang() {
        let deep = vec!["a"; 40].join("/");
        let started = std::time::Instant::now();
        assert!(!matches_glob(&deep, &format!("{}zz", "**/".repeat(40))));
        assert!(started.elapsed().as_millis() < 500);
    }

    #[test]
    fn keeps_strings_only_bounded_trimmed_and_deduplicated() {
        assert_eq!(
            sanitize_globs(&json!([
                "./src/",
                "src",
                3,
                "",
                "a\u{0}b",
                "x".repeat(300),
                "  *.sql "
            ])),
            ["src", "*.sql"]
        );
        assert_eq!(sanitize_globs(&json!("src")), Vec::<String>::new());
        let many: Vec<String> = (0..50).map(|i| format!("d{i}")).collect();
        assert_eq!(sanitize_globs(&json!(many)).len(), 20);
    }
}
