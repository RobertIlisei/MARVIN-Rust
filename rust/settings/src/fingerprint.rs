//! The tags of `fingerprint.ts` (project-context): what the skills index
//! reads of a project.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use marvin_base::{fsx, js, json};
use marvin_files::links::LinkGuard;
use regex::Regex;
use serde_json::{Map, Value};

use crate::frontmatter::re;
use crate::{Stored, njoin, parse_stored};

const CAP: usize = 256 * 1024;
/// A file larger than this is read no further; the original reads it whole.
const READ_CAP: u64 = 4 << 20;

/// A regular file's first 256K units.
fn read_small(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(
        &mut std::io::Read::take(fs::File::open(path).ok()?, READ_CAP),
        &mut bytes,
    )
    .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(js::slice_to(&text, CAP).to_string())
}

fn dir_names(path: &Path) -> Option<Vec<String>> {
    fs::metadata(path).ok()?.is_dir().then_some(())?;
    fsx::read_dir_names(path).ok()
}

fn has_files(work_dir: &Path, rel: &str, min: usize) -> bool {
    dir_names(&njoin(work_dir, &[rel]))
        .is_some_and(|n| n.iter().filter(|n| !n.starts_with('.')).count() >= min)
}

fn major(version: &str) -> String {
    let digits: String = version
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    if digits.is_empty() {
        "?".into()
    } else {
        digits
    }
}

const VERSIONED: [(&str, &str); 5] = [
    ("next", "framework:next"),
    ("vite", "framework:vite"),
    ("react", "framework:react"),
    ("vue", "framework:vue"),
    ("svelte", "framework:svelte"),
];

const PLAIN: [(&str, &str); 22] = [
    ("@nestjs/core", "framework:nestjs"),
    ("express", "framework:express"),
    ("fastify", "framework:fastify"),
    ("expo", "framework:expo"),
    ("react-native", "framework:react-native"),
    ("electron", "framework:electron"),
    ("@tauri-apps/api", "framework:tauri"),
    ("@tanstack/react-query", "ui:react-query"),
    ("@tanstack/react-table", "ui:react-table"),
    ("@radix-ui/react-dialog", "ui:radix"),
    ("tailwindcss", "ui:tailwind"),
    ("react-hook-form", "ui:react-hook-form"),
    ("zod", "ui:zod"),
    ("i18next", "ui:i18next"),
    ("vitest", "test:vitest"),
    ("jest", "test:jest"),
    ("playwright", "test:playwright"),
    ("cypress", "test:cypress"),
    ("turbo", "build:turbo"),
    ("nx", "build:nx"),
    (
        "@anthropic-ai/claude-agent-sdk",
        "integration:claude-agent-sdk",
    ),
    ("@anthropic-ai/sdk", "integration:anthropic-sdk"),
];

/// `Err` carries the message of the `TypeError` the original would throw.
fn package_tags(text: &str, tags: &mut Tags) -> Result<(), String> {
    let pkg = match parse_stored(text) {
        Stored::Read(pkg) => pkg,
        _ => return Ok(()),
    };
    if pkg.is_null() {
        return Err("Cannot read properties of null (reading 'dependencies')".into());
    }
    let mut deps = Map::new();
    for field in ["dependencies", "devDependencies"] {
        for (k, v) in pkg.get(field).map_or_else(Map::new, json::spread) {
            deps.insert(k, v);
        }
    }
    tags.add("language:typescript-or-javascript");
    if pkg.get("type").and_then(Value::as_str) == Some("module") {
        tags.add("module-system:esm");
    }
    for (name, tag) in VERSIONED {
        let Some(version) = deps.get(name) else {
            continue;
        };
        let major = match version {
            v if !json::truthy(Some(v)) => "?".into(),
            Value::String(s) => major(s),
            _ => return Err("version.match is not a function".into()),
        };
        tags.add(&format!("{tag}@{major}"));
    }
    for (name, tag) in PLAIN {
        let present = deps.contains_key(name)
            || (name == "playwright" && deps.contains_key("@playwright/test"));
        if present {
            tags.add(tag);
        }
    }
    Ok(())
}

/// Insertion-ordered set.
#[derive(Default)]
pub struct Tags(Vec<String>);

impl Tags {
    fn add(&mut self, tag: &str) {
        if !self.0.iter().any(|t| t == tag) {
            self.0.push(tag.into());
        }
    }
}

type Patterns = LazyLock<Vec<(Regex, &'static str)>>;

fn compile(list: &[(&str, &'static str)]) -> Vec<(Regex, &'static str)> {
    list.iter().map(|&(p, t)| (re(p), t)).collect()
}

static POM: Patterns = LazyLock::new(|| {
    compile(&[
        ("spring-boot-starter-parent", "framework:spring-boot"),
        ("spring-modulith", "architecture:spring-modulith"),
        ("spring-cloud-bom", "framework:spring-cloud"),
        ("spring-boot-starter-data-jpa", "integration:jpa"),
        (
            "spring-boot-starter-security",
            "integration:spring-security",
        ),
        ("spring-boot-starter-oauth2", "integration:oauth2"),
        ("postgresql", "integration:postgresql"),
        ("postgis|jts-core|geolatte-geom", "integration:postgis"),
        ("flyway", "integration:flyway"),
        ("liquibase", "integration:liquibase"),
        (r"io\.minio", "integration:minio"),
        ("aws-sdk", "integration:aws-sdk"),
        ("testcontainers", "test:testcontainers"),
        (
            "micrometer-tracing-bridge-otel",
            "observability:otel-micrometer",
        ),
        ("mapstruct", "integration:mapstruct"),
        ("openapi-generator", "workflow:openapi-first"),
        ("(?i-u:error_prone|errorprone)", "quality:errorprone"),
        ("(?i-u:nullaway)", "quality:nullaway"),
    ])
});
static GRADLE: Patterns = LazyLock::new(|| {
    compile(&[
        (r"org\.springframework\.boot", "framework:spring-boot"),
        (r"kotlin\(|kotlin-stdlib", "language:kotlin"),
    ])
});
static CARGO: Patterns = LazyLock::new(|| {
    compile(&[
        (r"axum\s*=", "framework:axum"),
        (r"actix-web\s*=", "framework:actix"),
        (r"rocket\s*=", "framework:rocket"),
        (r"tauri\s*=", "framework:tauri"),
        (r"tokio\s*=", "integration:tokio"),
        (r"sqlx\s*=", "integration:sqlx"),
        (r"serde\s*=", "integration:serde"),
    ])
});
static GO: Patterns = LazyLock::new(|| {
    compile(&[
        (r"github\.com/gin-gonic/gin", "framework:gin"),
        (r"github\.com/labstack/echo", "framework:echo"),
        (r"github\.com/go-chi/chi", "framework:chi"),
        (r"google\.golang\.org/grpc", "integration:grpc"),
    ])
});
static PY: Patterns = LazyLock::new(|| {
    compile(&[
        ("poetry", "build:poetry"),
        ("hatchling", "build:hatch"),
        ("setuptools", "build:setuptools"),
        ("fastapi", "framework:fastapi"),
        ("django", "framework:django"),
        ("flask", "framework:flask"),
        ("sqlalchemy", "integration:sqlalchemy"),
        ("alembic", "integration:alembic"),
        ("pydantic", "integration:pydantic"),
        ("pandas|polars|numpy", "domain:data-analysis"),
        ("torch|tensorflow|jax", "domain:machine-learning"),
        ("pytest", "test:pytest"),
    ])
});
static SWIFT: Patterns = LazyLock::new(|| {
    compile(&[
        ("STTextView", "integration:sttextview"),
        ("SwiftTreeSitter", "integration:treesitter"),
    ])
});
static GEM: Patterns = LazyLock::new(|| {
    compile(&[
        (r#"['"]rails['"]"#, "framework:rails"),
        (r#"['"]sinatra['"]"#, "framework:sinatra"),
    ])
});
static DOMAIN: Patterns = LazyLock::new(|| {
    compile(&[
        (
            "multi-tenant|multitenant|per-tenant",
            "architecture:multi-tenant",
        ),
        ("rbac|authentik|oidc|oauth2|jwt", "integration:auth-rbac"),
        (r"gdpr|art\.17|erasure", "compliance:gdpr"),
        ("hipaa", "compliance:hipaa"),
        ("pci|pci-dss", "compliance:pci"),
        ("sox", "compliance:sox"),
        ("postgis|geospatial|geometry|geojson", "integration:postgis"),
        ("openbao|vault|secrets", "integration:secrets-manager"),
        ("grant|milestone", "workflow:grant-evidence"),
    ])
});

fn matching(patterns: &[(Regex, &str)], text: &str, tags: &mut Tags) {
    for (pattern, tag) in patterns {
        if pattern.is_match(text) {
            tags.add(tag);
        }
    }
}

/// Manifests, then `(base tags, patterns, paths, stop at the first one)`.
fn manifest_tags(work_dir: &Path, guard: &LinkGuard, tags: &mut Tags) -> Result<(), String> {
    let small = |rel: &str| read_inside(&njoin(work_dir, &[rel]), guard);
    let read = |rel: &str| small(rel).filter(|t| !t.is_empty());
    for rel in [
        "package.json",
        "apps/web/package.json",
        "apps/api/package.json",
        "sidecar/package.json",
    ] {
        if let Some(text) = read(rel) {
            package_tags(&text, tags)?;
        }
    }
    let mut plain = |paths: &[&str], base: &[&str], patterns: &[(Regex, &str)]| {
        for rel in paths {
            if let Some(text) = read(rel) {
                for tag in base {
                    tags.add(tag);
                }
                matching(patterns, &text, tags);
            }
        }
    };
    plain(
        &["pom.xml", "apps/api/pom.xml", "api/pom.xml"],
        &["language:java", "build:maven"],
        &POM,
    );
    plain(
        &[
            "build.gradle",
            "build.gradle.kts",
            "apps/api/build.gradle.kts",
        ],
        &["language:java-or-kotlin", "build:gradle"],
        &GRADLE,
    );
    plain(&["Cargo.toml"], &["language:rust", "build:cargo"], &CARGO);
    plain(&["go.mod"], &["language:go", "build:go-modules"], &GO);
    plain(&["pyproject.toml"], &["language:python"], &PY);
    // `??`: an empty Package.swift still hides the one under macos/.
    let swift = small("Package.swift").or_else(|| small("macos/Package.swift"));
    if let Some(text) = swift.filter(|t| !t.is_empty()) {
        tags.add("language:swift");
        tags.add("build:spm");
        matching(&SWIFT, &text, tags);
    }
    if let Some(text) = read("Gemfile") {
        tags.add("language:ruby");
        tags.add("build:bundler");
        matching(&GEM, &text, tags);
    }
    Ok(())
}

fn architecture_tags(work_dir: &Path, tags: &mut Tags) {
    let exists = |rel: &str| fs::metadata(njoin(work_dir, &[rel])).is_ok();
    if has_files(work_dir, "apps", 2) {
        tags.add("architecture:monorepo");
    }
    if exists("pnpm-workspace.yaml") || exists("lerna.json") || exists("turbo.json") {
        tags.add("architecture:workspace");
    }
    if exists("docker-compose.yml") || exists("docker-compose.yaml") {
        tags.add("infra:docker-compose");
    }
    if has_files(work_dir, "infrastructure/terraform", 1)
        || has_files(work_dir, "terraform", 1)
        || dir_names(&njoin(work_dir, &["infra"]))
            .is_some_and(|n| n.iter().any(|n| n.ends_with(".tf")))
    {
        tags.add("infra:terraform");
    }
    if has_files(work_dir, "infrastructure/ansible", 1) || has_files(work_dir, "ansible", 1) {
        tags.add("infra:ansible");
    }
    if has_files(work_dir, ".github/workflows", 1) {
        tags.add("infra:github-actions");
    }
    if has_files(work_dir, "infrastructure/grafana/dashboards", 1)
        || has_files(work_dir, "grafana", 1)
    {
        tags.add("observability:grafana-stack");
    }
}

/// [`read_small`] of a file that does not lead out of the project.
fn read_inside(path: &Path, guard: &LinkGuard) -> Option<String> {
    guard
        .allows(&path.to_string_lossy())
        .then(|| read_small(path))?
}

fn domain_tags(work_dir: &Path, guard: &LinkGuard, tags: &mut Tags) {
    let mut sources = Vec::new();
    if let Some(memory) =
        read_inside(&njoin(work_dir, &[".marvin", "memory.md"]), guard).filter(|t| !t.is_empty())
    {
        sources.push(memory);
    }
    for rel in ["docs/adr", "docs/adrs", "docs/decisions"] {
        let dir = njoin(work_dir, &[rel]);
        let inside =
            fs::metadata(&dir).is_ok_and(|m| m.is_dir()) && guard.allows(&dir.to_string_lossy());
        let names = if inside { dir_names(&dir) } else { None };
        for name in names.unwrap_or_default() {
            if let Some(stem) = name.strip_suffix(".md")
                && !name.to_uppercase().starts_with("README")
            {
                sources.push(stem.to_string());
            }
        }
    }
    let haystack = sources.join(" ").to_lowercase();
    matching(&DOMAIN, &haystack, tags);
}

pub struct Fingerprint {
    /// Sorted as `.sort()` does.
    pub tags: Vec<String>,
    /// In the order the tags were found.
    pub by_namespace: Map<String, Value>,
}

/// `detectFingerprint`, without the file count the index never reads.
pub fn detect(work_dir: &Path) -> Result<Fingerprint, String> {
    detect_with(work_dir, &LinkGuard::new(&work_dir.to_string_lossy()))
}

/// The same, naming what it did not read on `guard`.
pub fn detect_with(work_dir: &Path, guard: &LinkGuard) -> Result<Fingerprint, String> {
    let mut tags = Tags::default();
    manifest_tags(work_dir, guard, &mut tags)?;
    architecture_tags(work_dir, &mut tags);
    domain_tags(work_dir, guard, &mut tags);
    let mut spaces: Vec<(String, Vec<Value>)> = Vec::new();
    for tag in &tags.0 {
        let space = tag.split_once(':').map_or("_", |(ns, _)| ns);
        match spaces.iter_mut().find(|(s, _)| s == space) {
            Some((_, list)) => list.push(tag.clone().into()),
            None => spaces.push((space.into(), vec![tag.clone().into()])),
        }
    }
    let by_namespace = spaces
        .into_iter()
        .map(|(k, v)| (k, Value::Array(v)))
        .collect();
    let mut sorted = tags.0;
    sorted.sort_by(|a, b| js::cmp_utf16(a, b));
    Ok(Fingerprint {
        tags: sorted,
        by_namespace,
    })
}
