//! RUST-002, the third refusal, in one place: no request may register, open or
//! touch a project that the original MARVIN lists, because both versions would
//! write the same `<project>/.marvin/`. Every request passes through here.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{ownership, paths, scan};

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

struct Project {
    id: String,
    work_dir: String,
}

/// Read as the original reads it; anything that is not a list of projects
/// refuses.
fn registry(file: &Path) -> Result<Vec<Project>, ()> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err(()),
    };
    let parsed = marvin_base::json::parse(&String::from_utf8_lossy(&bytes)).ok_or(())?;
    let list = match parsed.as_object().ok_or(())?.get("projects") {
        None => return Ok(Vec::new()),
        Some(list) => list.as_array().ok_or(())?,
    };
    let text = |p: &Value, key: &str| p[key].as_str().unwrap_or_default().to_string();
    Ok(list
        .iter()
        .map(|p| Project {
            id: text(p, "id"),
            work_dir: text(p, "workDir"),
        })
        .collect())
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

pub const FOREIGN: &str = "This folder has a .marvin folder that the normal MARVIN made. MARVIN \
    Rust does not share a project with it. Work on a copy instead.";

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
    /// Only with the separate app: a `.marvin/` without our mark.
    Foreign,
    Unreadable,
    BadMultipart,
}

#[derive(Debug, Clone)]
pub struct Guard {
    /// The original's project lists. Only ever read.
    lists: Vec<PathBuf>,
    own_list: PathBuf,
    child_cwd: PathBuf,
    /// The home folder, when this engine runs inside the MARVIN Rust app.
    app_home: Option<PathBuf>,
    /// The engine stands where the normal MARVIN's did: nothing is anybody
    /// else's, so nothing is refused and no folder is marked.
    off: bool,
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
            app_home: None,
            off: false,
        }
    }

    /// The separate app: folders are also judged by their mark, and a project
    /// list of the original that cannot be read leaves the mark alone to do it.
    pub fn in_app(mut self, home: &Path) -> Self {
        self.app_home = Some(home.to_path_buf());
        self
    }

    /// `MARVIN_RUST_REPLACES=1`: the data folder, its project list and every
    /// project in it are this engine's.
    pub fn off(mut self) -> Self {
        self.off = true;
        self
    }

    fn protected(&self) -> Result<Vec<Project>, ()> {
        let mut all = Vec::new();
        for list in &self.lists {
            match registry(list) {
                Ok(projects) if self.app_home.is_none() || list.exists() => all.extend(projects),
                _ if self.app_home.is_some() => self.say_unread(),
                _ => return Err(()),
            }
        }
        all.retain(|p| !p.work_dir.is_empty());
        Ok(all)
    }

    fn say_unread(&self) {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            crate::log(
                "The normal MARVIN's project list is missing or unreadable: folders are \
                 refused by their mark only.",
            );
        });
    }

    /// Why no work may happen in this folder, if it may not.
    pub fn refused(&self, folder: &Path) -> Option<&'static str> {
        if self.off {
            return None;
        }
        let Ok(protected) = self.protected() else {
            return Some(UNREADABLE);
        };
        if protected
            .iter()
            .any(|p| paths::overlaps(folder, Path::new(&p.work_dir)))
        {
            return Some(REFUSAL);
        }
        let home = self.app_home.as_deref()?;
        ownership::foreign(folder, home).map(|_| FOREIGN)
    }

    /// The app's engine marks the folders a request opens or starts work in.
    pub fn claim(&self, path: &str, body: &[u8]) {
        // Every one of these may make `.marvin/`: unmarked, it would read as
        // the normal MARVIN's and the app would refuse its own project.
        let marks = matches!(
            path,
            "/api/projects"
                | "/api/chat"
                | "/api/plugins"
                | "/api/skills/enable"
                | "/api/skills/discover"
        );
        if self.off || self.app_home.is_none() || !marks {
            return;
        }
        let mut named = Named::default();
        scan::strings(&String::from_utf8_lossy(body), |k, v| named.add(k, v));
        for root in &named.roots {
            let folder = self.child_cwd.join(root);
            if self.refused(&folder).is_none()
                && let Err(e) = ownership::claim(&folder)
            {
                crate::log(&format!("A project folder could not be marked: {e}"));
            }
        }
    }

    /// A project registered here before the original listed it must not be
    /// opened again: the child would sweep and write it at start-up.
    pub fn check_own_registry(&self) -> Result<(), String> {
        // The app starts whatever its projects became: each request and each
        // turn is judged on its own, so one folder does not take the rest down.
        if self.off || self.app_home.is_some() {
            return Ok(());
        }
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
        if self.off {
            return Ok(());
        }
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
        if protected.is_empty() && self.app_home.is_none() {
            return Ok(());
        }
        let listed = |candidate: &Path| {
            protected
                .iter()
                .any(|p| paths::overlaps(candidate, Path::new(&p.work_dir)))
        };
        let hits = |candidate: &Path| {
            if listed(candidate) {
                return Some(Refusal::Protected);
            }
            let home = self.app_home.as_deref()?;
            ownership::foreign(candidate, home).map(|_| Refusal::Foreign)
        };

        let mut bases: Vec<PathBuf> = Vec::new();
        for value in &named.roots {
            for value in [value.as_str(), js_trim(value)] {
                if value.is_empty() || value.contains('\0') {
                    continue;
                }
                let full = self.child_cwd.join(value);
                if let Some(why) = hits(&full) {
                    return Err(why);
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
                    // The user's Claude settings are read from every project.
                    let shared = self
                        .app_home
                        .as_ref()
                        .is_some_and(|h| paths::within(Path::new(value), &h.join(".claude")));
                    hits(Path::new(value)).filter(|_| !shared)
                } else {
                    bases.iter().find_map(|base| hits(&base.join(value)))
                };
                if let Some(why) = refused {
                    return Err(why);
                }
            }
        }

        if !named.projects.is_empty() {
            let own = registry(&self.own_list).map_err(|()| Refusal::Unreadable)?;
            for id in named.projects.iter().map(|id| js_trim(id)) {
                if protected
                    .iter()
                    .any(|p| p.id == id || slug(&p.work_dir) == id)
                {
                    return Err(Refusal::Protected);
                }
                if let Some(why) = own
                    .iter()
                    .filter(|p| p.id == id)
                    .find_map(|p| hits(Path::new(&p.work_dir)))
                {
                    return Err(why);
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
