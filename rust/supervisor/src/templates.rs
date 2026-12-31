//! The texts a first message is made of (ADR-0151, plan step 4.1): templates
//! the supervisor names, and standing text that every first message ends with.
//! They are files of the project that the user approved by their digest. A file
//! counts as the main checkout's commit holds it, and one that changed is not
//! used until the user approves it again.

use std::path::Path;

use marvin_base::{fsx, js, json};
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::evidence::not_evidence;
use crate::queue::entry_id;
use crate::util::{digest, lock, str_of, to_you, write_private};

const FILE: &str = "templates.json";
pub const MAX_TEXT_CHARS: usize = 12_000;
const MAX_FILES: usize = 40;
/// Where the task goes in a template. Without it the task comes last.
pub const TASK: &str = "{{task}}";

/// A refusal with its status.
type Told<T> = Result<T, (u16, String)>;

/// The file as the main checkout's commit holds it.
pub(crate) fn committed(work_dir: &str, path: &str) -> Result<String, String> {
    let file = Path::new(work_dir).join(path);
    if let Some(why) = not_evidence(work_dir, &file, None) {
        return Err(format!("{path} cannot be used: {why}"));
    }
    let text = fsx::read_text(&file).map_err(|_| format!("{path} cannot be read"))?;
    let long = js::len(&text);
    if long > MAX_TEXT_CHARS {
        return Err(format!(
            "{path} is {long} characters long, and the limit is {MAX_TEXT_CHARS}"
        ));
    }
    if js::trim(&text).is_empty() {
        return Err(format!("{path} is empty"));
    }
    if contains_secret_shape(&text) {
        return Err(format!("{path} carries a secret-shaped string"));
    }
    Ok(text)
}

/// An entry this cannot read may be the standing text, so it is not skipped.
fn is_list(v: &Value) -> bool {
    let whole = |f: &Value| {
        ["name", "path", "digest"].iter().all(|k| f[k].is_string())
            && (f["kind"] == "template" || f["kind"] == "standing")
    };
    v["files"].as_array().is_some_and(|f| f.iter().all(whole))
}

/// The file of an approved text, when it is still that text.
fn approved(work_dir: &str, one: &Value) -> Result<String, String> {
    let (name, path) = (str_of(one, "name"), str_of(one, "path"));
    let text = committed(work_dir, path)?;
    if digest(&text) != str_of(one, "digest") {
        return Err(format!(
            "{path} (\"{name}\") changed after the user approved it; it is used again when they approve it again"
        ));
    }
    Ok(text)
}

impl Supervisor {
    fn texts(&self, project: &str) -> Result<Value, String> {
        let dir = self.dir(project).ok_or("invalid projectId")?;
        match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => json::parse(&text)
                .filter(is_list)
                .ok_or_else(|| format!("{FILE} cannot be read")),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {
                Ok(json!({"version": 1, "files": []}))
            }
            Err(why) => Err(format!("{FILE} cannot be read: {why}")),
        }
    }

    /// The texts the user approved, those that are still what they approved.
    pub(crate) fn approved_texts(&self, project: &str, work_dir: &str) -> Vec<String> {
        let all = self.texts(project).unwrap_or_default();
        let files = all["files"].as_array().into_iter().flatten();
        files.filter_map(|f| approved(work_dir, f).ok()).collect()
    }

    pub(crate) fn is_approved_text(&self, project: &str, work_dir: &str, path: &str) -> bool {
        let all = self.texts(project).unwrap_or_default();
        let mut files = all["files"].as_array().into_iter().flatten();
        files.any(|f| f["path"] == path && approved(work_dir, f).is_ok())
    }

    fn save_texts(&self, project: &str, all: &Value, what: &str) -> Told<()> {
        let dir = self.ensure_dir(project).map_err(|why| (500, why))?;
        write_private(&dir.join(FILE), all, |v| v["files"].is_array()).map_err(|why| (500, why))?;
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "templates", "by": "user", "tab": null, "wakeId": null,
                "reason": format!("the user {what}")}),
        );
        self.announce(
            "supervisor.queue",
            json!({"projectId": project, "change": "templates"}),
        );
        Ok(())
    }

    /// `seen` is the digest of the text the user was shown: they approve that
    /// text and no later one.
    pub fn approve_text(
        &self,
        project: &str,
        work_dir: &str,
        name: &str,
        path: &str,
        kind: &str,
        seen: &str,
    ) -> Told<()> {
        if !entry_id(name) {
            return Err((
                400,
                "a name is 1–40 characters of letters, digits, \".\", \"_\" or \"-\"".into(),
            ));
        }
        if !matches!(kind, "template" | "standing") {
            return Err((400, "kind is template or standing".into()));
        }
        let text = committed(work_dir, path).map_err(|why| (409, why))?;
        let now = digest(&text);
        if now != seen {
            return Err((
                409,
                format!("{path} is not the text you were shown; read it again"),
            ));
        }
        if text.matches(TASK).count() > usize::from(kind == "template") {
            return Err((
                409,
                format!("{TASK} may stand once in a template, and not in standing text"),
            ));
        }
        let _held = lock(&self.texts_file);
        let mut all = self.texts(project).map_err(|why| (500, why))?;
        let one = json!({"name": name, "path": path, "kind": kind, "digest": now,
            "approvedAt": self.now_iso()});
        if let Some(files) = all["files"].as_array_mut() {
            match files.iter_mut().find(|f| f["name"] == name) {
                Some(old) => *old = one,
                None => files.push(one),
            }
            if files.len() > MAX_FILES {
                return Err((400, format!("at most {MAX_FILES} texts are kept")));
            }
        }
        self.save_texts(
            project,
            &all,
            &format!("approved {path} as the {kind} text \"{name}\""),
        )
    }

    pub fn remove_text(&self, project: &str, name: &str) -> Told<()> {
        let _held = lock(&self.texts_file);
        let mut all = self.texts(project).map_err(|why| (500, why))?;
        let files = all["files"].as_array_mut();
        let removed = files.is_some_and(|files| {
            let before = files.len();
            files.retain(|f| f["name"] != name);
            files.len() < before
        });
        if !removed {
            return Err((404, format!("no text named \"{name}\"")));
        }
        self.save_texts(project, &all, &format!("removed the text \"{name}\""))
    }

    /// The whole first message for `task`: its template, when one is named, and
    /// the standing text. When one of them cannot be used there is no message:
    /// a tab must not start without what the user wants every tab to be told.
    pub(crate) fn first_text(
        &self,
        project: &str,
        work_dir: &str,
        template: Option<&str>,
        task: &str,
    ) -> Result<String, String> {
        let all = self.texts(project)?;
        let of = |kind: &'static str| {
            let files = all["files"].as_array().into_iter().flatten();
            files.filter(move |f| f["kind"] == kind)
        };
        let mut out = match template {
            None => task.to_string(),
            Some(name) => {
                let Some(one) = of("template").find(|f| f["name"] == name) else {
                    let names: Vec<&str> = of("template").map(|f| str_of(f, "name")).collect();
                    return Err(format!(
                        "the user approved no template \"{name}\"; they approved: {}",
                        if names.is_empty() {
                            "none".into()
                        } else {
                            names.join(", ")
                        }
                    ));
                };
                let text = approved(work_dir, one)?;
                if text.contains(TASK) {
                    text.replacen(TASK, task, 1)
                } else {
                    format!("{}\n\n{task}", text.trim_end())
                }
            }
        };
        for one in of("standing") {
            let text = approved(work_dir, one)?;
            out = format!("{}\n\n---\n{}", out.trim_end(), text.trim());
        }
        Ok(out)
    }

    /// The names a wake may use.
    pub(crate) fn template_names(&self, project: &str) -> Vec<String> {
        let all = self.texts(project).unwrap_or_default();
        let files = all["files"].as_array().into_iter().flatten();
        files
            .filter(|f| f["kind"] == "template")
            .map(|f| str_of(f, "name").to_string())
            .collect()
    }

    /// Every approved text with its state, and the text of `path` for the user
    /// to read before they approve it.
    pub fn templates_view(&self, project: &str, work_dir: &str, path: Option<&str>) -> Value {
        let all = self.texts(project);
        let files: Vec<Value> = all
            .iter()
            .flat_map(|all| all["files"].as_array().into_iter().flatten())
            .map(|one| {
                let mut one = one.clone();
                one["problem"] = approved(work_dir, &one)
                    .err()
                    .map(|why| to_you(&why))
                    .into();
                one
            })
            .collect();
        let shown = path.map(|path| match committed(work_dir, path) {
            Ok(text) => json!({"path": path, "digest": digest(&text), "text": text}),
            Err(why) => json!({"path": path, "error": why}),
        });
        json!({"files": files, "error": all.err(), "shown": shown})
    }
}
