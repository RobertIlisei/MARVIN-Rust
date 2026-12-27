//! The parts of `projects.ts` other slices need: the id of a folder and "is
//! this a project the user opened?".

use std::path::Path;

use serde_json::Value;

use crate::fsx;
use crate::json;
use crate::paths::{self, DataDir};

pub fn slugify_work_dir(work_dir: &str) -> String {
    let resolved = paths::absolute(Path::new(work_dir))
        .to_string_lossy()
        .into_owned();
    let mut out = String::new();
    let mut dash = false;
    for c in resolved.strip_prefix('/').unwrap_or(&resolved).chars() {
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

/// The `workDir` of every registered project.
pub fn work_dirs(data: &DataDir) -> Vec<String> {
    let parsed = fsx::read_text(&data.projects())
        .ok()
        .and_then(|t| json::parse(&t));
    parsed
        .as_ref()
        .and_then(|p| p.get("projects"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.get("workDir")?.as_str().map(str::to_string))
        .collect()
}

/// The canonical folder, or the status and message of the refusal. Nothing for
/// `raw` means it was not a string.
pub fn validate_project_cwd(
    data: &DataDir,
    raw: Option<&str>,
) -> Result<String, (u16, &'static str)> {
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Err((400, "workDir is required"));
    };
    if !raw.starts_with('/') {
        return Err((400, "workDir must be an absolute path"));
    }
    let resolved = paths::resolve(Path::new(raw));
    if work_dirs(data)
        .iter()
        .any(|w| paths::absolute(Path::new(w)) == resolved)
    {
        Ok(resolved.to_string_lossy().into_owned())
    } else {
        Err((403, "workDir is not a registered project"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_validation() {
        assert_eq!(slugify_work_dir("/A/b c/./d/"), "a-b-c-d");
        assert_eq!(slugify_work_dir("/"), "default");
        let dir = tempfile::tempdir().expect("temp");
        let data = DataDir(dir.path().to_path_buf());
        std::fs::write(data.projects(), r#"{"projects":[{"workDir":"/p/q"}]}"#).expect("write");
        assert_eq!(
            validate_project_cwd(&data, Some("/p/./q/")),
            Ok("/p/q".into())
        );
        assert_eq!(
            validate_project_cwd(&data, Some("/p")).map_err(|e| e.0),
            Err(403)
        );
        assert_eq!(
            validate_project_cwd(&data, Some("p/q")).map_err(|e| e.0),
            Err(400)
        );
        assert_eq!(validate_project_cwd(&data, None).map_err(|e| e.0), Err(400));
    }
}
