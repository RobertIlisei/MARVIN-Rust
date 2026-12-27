//! RUST-002, the third refusal, in one place: no request may register, open or
//! touch a project that the original MARVIN lists, because both versions would
//! write the same `<project>/.marvin/`. Every request passes through here.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{paths, scan};

/// Fields that name the project or checkout a request works in.
const ROOT_KEYS: [&str; 4] = ["cwd", "workDir", "projectRoot", "projectDir"];
/// Fields that name a file or folder, absolute or relative to the above.
const PATH_KEYS: [&str; 10] = [
    "path", "paths", "from", "to", "root", "dir", "destDir", "dirPath", "target", "filePath",
];

pub const REFUSAL: &str = "This folder belongs to a project that the original MARVIN has in its \
    list (it is that project, contains it or lies inside it). Both versions would write the same \
    .marvin folder, so MARVIN Rust refuses it. Use a separate clone of the project.";
pub const UNREADABLE: &str = "MARVIN Rust cannot read the original MARVIN's project list \
    (~/.marvin/projects.json), so it cannot tell whether this folder is safe. Nothing was done.";

#[derive(Deserialize)]
struct Registry {
    #[serde(default)]
    projects: Vec<Project>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    #[serde(default)]
    id: String,
    #[serde(default)]
    work_dir: String,
}

fn registry(file: &Path) -> Result<Vec<Project>, ()> {
    match std::fs::read(file) {
        Ok(bytes) => serde_json::from_slice::<Registry>(&bytes)
            .map(|r| r.projects)
            .map_err(|_| ()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(_) => Err(()),
    }
}

/// The original's `slugifyWorkDir`.
fn slug(work_dir: &str) -> String {
    let resolved = paths::lexical(Path::new(work_dir))
        .to_string_lossy()
        .into_owned();
    let mut out = String::new();
    let mut dash = false;
    for c in resolved.trim_start_matches('/').chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    if out.is_empty() {
        "default".into()
    } else {
        out
    }
}

/// What a request names.
#[derive(Default)]
struct Named {
    roots: Vec<String>,
    others: Vec<String>,
    projects: Vec<String>,
}

impl Named {
    fn add(&mut self, key: &str, value: &str) {
        if ROOT_KEYS.contains(&key) {
            self.roots.push(value.into());
        } else if PATH_KEYS.contains(&key) {
            self.others.push(value.into());
        } else if key == "projectId" || key == "projectIds" {
            self.projects.push(value.into());
        }
    }
}

/// What the body of a request holds, as far as the guard cares.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Protected,
    Unreadable,
    BadMultipart,
}

#[derive(Debug, Clone)]
pub struct Guard {
    /// The original's project lists. Only ever read.
    lists: Vec<PathBuf>,
    own_list: PathBuf,
    child_cwd: PathBuf,
}

/// JavaScript's `trim` also drops the byte order mark.
fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

impl Guard {
    pub fn new(home: &Path, data_dir: &Path, child_cwd: PathBuf) -> Self {
        let mut lists = vec![home.join(".marvin/projects.json")];
        // For tests. It adds a list; it cannot take the real one away.
        if let Some(extra) = std::env::var_os("MARVIN_ORIGINAL_PROJECTS_FILE") {
            lists.push(extra.into());
        }
        Self {
            lists,
            own_list: data_dir.join("projects.json"),
            child_cwd,
        }
    }

    fn protected(&self) -> Result<Vec<Project>, ()> {
        let mut all = Vec::new();
        for list in &self.lists {
            all.extend(registry(list)?);
        }
        all.retain(|p| !p.work_dir.is_empty());
        Ok(all)
    }

    /// A project registered here before the original listed it must not be
    /// opened again: the child would sweep and write it at start-up.
    pub fn check_own_registry(&self) -> Result<(), String> {
        let protected = self.protected().map_err(|()| UNREADABLE.to_string())?;
        let own = registry(&self.own_list).map_err(|()| {
            format!(
                "Cannot read {}. Repair or remove it.",
                self.own_list.display()
            )
        })?;
        for mine in own.iter().filter(|p| !p.work_dir.is_empty()) {
            if protected
                .iter()
                .any(|p| paths::overlaps(Path::new(&mine.work_dir), Path::new(&p.work_dir)))
            {
                return Err(format!(
                    "The project \"{}\" in {} is also in the original MARVIN's list. {REFUSAL} \
                     Remove it from one of the two lists to start.",
                    mine.id,
                    self.own_list.display()
                ));
            }
        }
        Ok(())
    }

    /// Read every place a folder or project can be named and judge them.
    pub async fn check(
        &self,
        path: &str,
        query: Option<&str>,
        content_type: &str,
        body: &bytes::Bytes,
    ) -> Result<(), Refusal> {
        let mut named = Named::default();
        for (key, value) in form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            named.add(&key, &value);
        }
        let kind = content_type.to_ascii_lowercase();
        if kind.contains("application/x-www-form-urlencoded") {
            for (key, value) in form_urlencoded::parse(body) {
                named.add(&key, &value);
            }
        }
        if kind.contains("multipart/form-data") {
            multipart(content_type, body, &mut named).await?;
        }
        // The original calls `req.json()` whatever the content type says.
        let start = body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body);
        if matches!(
            start.iter().find(|b| !b.is_ascii_whitespace()),
            Some(b'{' | b'[')
        ) {
            scan::strings(&String::from_utf8_lossy(start), |k, v| named.add(k, v));
        }
        self.judge(path, &named)
    }

    fn judge(&self, path: &str, named: &Named) -> Result<(), Refusal> {
        if named.roots.is_empty() && named.others.is_empty() && named.projects.is_empty() {
            return Ok(());
        }
        let protected = self.protected().map_err(|()| Refusal::Unreadable)?;
        if protected.is_empty() {
            return Ok(());
        }
        let hits = |candidate: &Path| {
            protected
                .iter()
                .any(|p| paths::overlaps(candidate, Path::new(&p.work_dir)))
        };

        let mut bases: Vec<PathBuf> = Vec::new();
        for value in &named.roots {
            for value in [value.as_str(), js_trim(value)] {
                if value.is_empty() || value.contains('\0') {
                    continue;
                }
                let full = self.child_cwd.join(value);
                if hits(&full) {
                    return Err(Refusal::Protected);
                }
                bases.push(full);
            }
        }
        // The folder picker resolves a bare relative path against the engine.
        if bases.is_empty() && path.starts_with("/api/projects") {
            bases.push(self.child_cwd.clone());
        }
        for value in &named.others {
            for value in [value.as_str(), js_trim(value)] {
                if value.is_empty() || value.contains('\0') {
                    continue;
                }
                let refused = if value.starts_with('/') {
                    hits(Path::new(value))
                } else {
                    bases.iter().any(|base| hits(&base.join(value)))
                };
                if refused {
                    return Err(Refusal::Protected);
                }
            }
        }

        if !named.projects.is_empty() {
            let own = registry(&self.own_list).map_err(|()| Refusal::Unreadable)?;
            for id in named.projects.iter().map(|id| js_trim(id)) {
                if protected
                    .iter()
                    .any(|p| p.id == id || slug(&p.work_dir) == id)
                    || own
                        .iter()
                        .any(|p| p.id == id && hits(Path::new(&p.work_dir)))
                {
                    return Err(Refusal::Protected);
                }
            }
        }
        Ok(())
    }
}

async fn multipart(
    content_type: &str,
    body: &bytes::Bytes,
    named: &mut Named,
) -> Result<(), Refusal> {
    let bad = |_| Refusal::BadMultipart;
    let boundary = multer::parse_boundary(content_type).map_err(bad)?;
    let body = body.clone();
    let stream = futures_util::stream::once(async move { Ok::<_, std::io::Error>(body) });
    let mut form = multer::Multipart::new(stream, boundary);
    while let Some(field) = form.next_field().await.map_err(bad)? {
        let name = field.name().unwrap_or("").to_string();
        // Uploaded files travel as `file`; their bytes are not names.
        if ROOT_KEYS.contains(&name.as_str()) || PATH_KEYS.contains(&name.as_str()) {
            let value = field.bytes().await.map_err(bad)?;
            named.add(&name, &String::from_utf8_lossy(&value));
        }
    }
    Ok(())
}
