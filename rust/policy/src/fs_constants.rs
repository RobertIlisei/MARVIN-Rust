//! Shared constants for MARVIN's filesystem surfaces.
//!
//! Both the LLM-initiated tool channel and the user-initiated write channel
//! must enforce the same ignore/deny lists (ADR-0008).

use crate::js::js_re;

/// Directory names excluded from tree walks, writes, and policy enforcement.
pub const IGNORE_DIR_NAMES: &[&str] = &[
    "node_modules",
    ".git",
    ".next",
    ".turbo",
    "dist",
    "build",
    "out",
    ".venv",
    "venv",
    "__pycache__",
    ".DS_Store",
    "coverage",
    ".parcel-cache",
    ".cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "target",
    "vendor",
];

pub const GRAPHIFY_OUT_DIR: &str = "graphify-out";

/// Subdirectories of `graphify-out/` the tree skips; the folder itself shows.
pub const GRAPHIFY_OUT_SKIP: &[&str] = &["cache", ".chunks", "chunks", "reflections", "obsidian"];

/// True when `name` under `parent_name` is generated graphify bulk.
pub fn is_graphify_cache_dir(parent_name: &str, name: &str) -> bool {
    parent_name == GRAPHIFY_OUT_DIR && GRAPHIFY_OUT_SKIP.contains(&name)
}

pub const MARVIN_DIR: &str = ".marvin";

/// Subdirectories of `.marvin/` the tree skips: MARVIN's own scratch space.
pub const MARVIN_DIR_SKIP: &[&str] = &["worktrees", "plugins-stage"];

/// MARVIN's own generated bulk, or Claude Code's (`.claude/worktrees/`).
pub fn is_marvin_scratch_dir(parent_name: &str, name: &str) -> bool {
    (parent_name == MARVIN_DIR && MARVIN_DIR_SKIP.contains(&name))
        || (parent_name == ".claude" && name == "worktrees")
}

/// Path segments the user-initiated write policy HARD-denies, in the order the
/// original's set holds them: [`IGNORE_DIR_NAMES`] without `.DS_Store`, plus
/// [`GRAPHIFY_OUT_DIR`].
pub const HARD_DENY_DIR_SEGMENTS: &[&str] = &[
    "node_modules",
    ".git",
    ".next",
    ".turbo",
    "dist",
    "build",
    "out",
    ".venv",
    "venv",
    "__pycache__",
    "coverage",
    ".parcel-cache",
    ".cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    "target",
    "vendor",
    GRAPHIFY_OUT_DIR,
];

/// How many filename patterns [`is_secret_file_name`] checks.
pub const SECRET_FILE_PATTERN_COUNT: usize = 6;

/// True if any segment of an absolute or relative path hits the deny list.
pub fn has_deny_segment(path: &str) -> bool {
    path.split('/')
        .any(|seg| HARD_DENY_DIR_SEGMENTS.contains(&seg))
}

/// True if the basename matches a known secret-file pattern.
pub fn is_secret_file_name(basename: &str) -> bool {
    let patterns: [&regex::Regex; SECRET_FILE_PATTERN_COUNT] = [
        js_re!(r"^\.env(\.[^/]+)?$"),
        js_re!(r"\.pem$"),
        js_re!(r"^id_rsa(\.[^/]+)?$"),
        js_re!(r"^id_ed25519(\.[^/]+)?$"),
        js_re!(r"\.p12$"),
        js_re!(r"\.pfx$"),
    ];
    patterns.iter().any(|r| r.is_match(basename))
}

/// What a reader the runtime dispatches (supervisor, auditors) never opens:
/// the files above, plus other key, certificate and credential names. Globs,
/// because the program itself has to keep them out of a search; only `*` is used.
#[rustfmt::skip]
pub const SECRET_READ_GLOBS: &[&str] = &[
    ".env", ".env.*", "*.env",
    "*.pem", "*.key", "*.p8", "*.p12", "*.pfx", "*.ppk", "*.jks", "*.keystore", "*.crt", "*.cer",
    "id_rsa", "id_rsa.*", "id_dsa", "id_dsa.*", "id_ecdsa", "id_ecdsa.*", "id_ed25519", "id_ed25519.*",
    ".netrc", ".npmrc", ".pypirc", ".pgpass", ".git-credentials", ".vault-token", ".htpasswd",
    "credentials", "credentials.json", "credentials.y*ml", "credentials.toml", "secrets.json", "secrets.y*ml", "secrets.toml",
];

fn glob_matches(glob: &str, name: &str) -> bool {
    let Some((head, rest)) = glob.split_once('*') else {
        return glob == name;
    };
    name.strip_prefix(head).is_some_and(|tail| {
        tail.char_indices()
            .map(|(i, _)| i)
            .chain([tail.len()])
            .any(|i| glob_matches(rest, &tail[i..]))
    })
}

/// [`SECRET_READ_GLOBS`] for one name. The Mac's volume opens `.ENV` and `.env`
/// alike.
pub fn is_secret_read_name(basename: &str) -> bool {
    let name = basename.to_lowercase();
    SECRET_READ_GLOBS.iter().any(|g| glob_matches(g, &name))
}

/// The program's permission rules that leave those files out of `Read`, `Grep`
/// and `Glob`.
pub fn secret_read_deny() -> Vec<String> {
    SECRET_READ_GLOBS
        .iter()
        .map(|g| format!("Read(**/{g})"))
        .collect()
}
