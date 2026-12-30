//! `canonicalize-op.ts`: the confirm route stores the op as the mutating routes
//! will rebuild it.

use serde_json::Value;

use crate::ctx::Ctx;
use crate::fs_sandbox::{SandboxError, check_fs_path};
use crate::fs_write_confirm_registry::StoredOp;
use crate::projects::Thrown;

/// `Err` holds `"<field>: <code>"`.
pub type Canonical = Result<StoredOp, String>;

/// One path field, checked as the mutating routes check it. Anything but a
/// string throws inside the check.
fn canon(
    ctx: &Ctx,
    cwd: &str,
    target: Option<&Value>,
    must_exist: bool,
) -> Result<Result<String, SandboxError>, Thrown> {
    let Some(Value::String(target)) = target else {
        return Err(Thrown("A file operation needs its path as a text.".into()));
    };
    Ok(match check_fs_path(ctx, cwd, target, must_exist, true)? {
        Ok(ok) => Ok(ok.absolute_path),
        Err(e) => Err(e.error),
    })
}

fn failed(field: &str, error: SandboxError) -> String {
    format!("{field}: {}", error.code())
}

/// The op comes from a request body, so anything but a list of strings is
/// refused before a path is looked at.
fn each(
    ctx: &Ctx,
    cwd: &str,
    name: &str,
    list: Option<&Value>,
) -> Result<Result<Vec<String>, String>, Thrown> {
    let items = list
        .and_then(Value::as_array)
        .and_then(|items| items.iter().map(Value::as_str).collect::<Option<Vec<_>>>());
    let Some(items) = items else {
        return Ok(Err(format!("{name}: not-a-list-of-paths")));
    };
    let mut out = Vec::new();
    for item in items {
        match canon(ctx, cwd, Some(&item.into()), true)? {
            Ok(path) => out.push(path),
            Err(e) => return Ok(Err(failed(&format!("{name}[{item}]"), e))),
        }
    }
    Ok(Ok(out))
}

/// `op` is an object with a string `kind`. An unknown kind throws.
pub fn canonicalize_op(ctx: &Ctx, op: &Value, cwd: &str) -> Result<Canonical, Thrown> {
    let field = |name: &str| op.get(name);
    let given = |name: &str| op.get(name).cloned().unwrap_or(Value::Null);
    macro_rules! one {
        ($name:literal, $must:literal) => {
            match canon(ctx, cwd, field($name), $must)? {
                Ok(path) => path,
                Err(e) => return Ok(Err(failed($name, e))),
            }
        };
    }
    macro_rules! list {
        ($name:literal) => {
            match each(ctx, cwd, $name, field($name))? {
                Ok(paths) => paths,
                Err(message) => return Ok(Err(message)),
            }
        };
    }
    let kind = op.get("kind").and_then(Value::as_str).unwrap_or_default();
    Ok(Ok(match kind {
        "create-file" => StoredOp::CreateFile {
            path: one!("path", false),
            bytes: given("bytes"),
        },
        "create-dir" => StoredOp::CreateDir {
            path: one!("path", false),
        },
        "write-file" => StoredOp::WriteFile {
            path: one!("path", true),
            bytes: given("bytes"),
            overwrite: given("overwrite"),
        },
        "rename" => {
            let from = one!("from", true);
            StoredOp::Rename {
                from,
                to: one!("to", false),
            }
        }
        "move" => {
            let from = list!("from");
            StoredOp::Move {
                from,
                to: one!("to", true),
            }
        }
        "delete-trash" => StoredOp::DeleteTrash {
            paths: list!("paths"),
        },
        "delete-permanent" => StoredOp::DeletePermanent {
            paths: list!("paths"),
        },
        _ => return Err(Thrown("This kind of file operation does not exist.".into())),
    }))
}
