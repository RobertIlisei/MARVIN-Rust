//! What the supervisor writes down for itself (step 2.3 of the mandate plan):
//! a promise, a decision it was told, where a long task stands. Every wake is
//! given all of them, so their number and length are bounded, and a note over
//! a limit is refused with the reason: none is cut or dropped.
//!
//! A note is never evidence (`policy::resolve_ground`, kind `note`), whoever
//! wrote it last, and its text goes to the model fenced as data: it may be
//! something copied from a tab.

use marvin_base::{fsx, js, json};
use marvin_sessions::secrets::contains_secret_shape;
use serde_json::{Value, json};

use crate::Supervisor;
use crate::util::{lock, str_of, write_private};

const FILE: &str = "notes.json";
pub const MAX_NOTE_CHARS: usize = 1_000;
/// Of all notes together. Each wake carries them: about 2,000 tokens at most.
pub const MAX_NOTES_CHARS: usize = 8_000;
pub const MAX_NOTES: usize = 40;
const MAX_NAME_CHARS: usize = 60;

/// Why a change was not made: the status of the route, and the words.
pub(crate) type NoteRefusal = (u16, String);

fn name_ok(name: &str) -> bool {
    js::len(name) <= MAX_NAME_CHARS && crate::policy::is_slug(name)
}

impl Supervisor {
    /// The notes, oldest first, or why they cannot be read.
    fn read_notes(&self, project: &str) -> Result<Vec<Value>, String> {
        let dir = self.dir(project).ok_or("not a project id")?;
        let text = match fsx::read_text(&dir.join(FILE)) {
            Ok(text) => text,
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(why) => return Err(format!("the notes cannot be read: {why}")),
        };
        json::parse(&text)
            .and_then(|kept| kept["notes"].as_array().cloned())
            .filter(|all| {
                all.iter()
                    .all(|n| n["name"].is_string() && n["text"].is_string())
            })
            .ok_or_else(|| "the notes file is damaged".into())
    }

    /// As the user's window and the wake packet get them.
    pub fn notes_view(&self, project: &str) -> Value {
        let (notes, error) = match self.read_notes(project) {
            Ok(notes) => (notes, Value::Null),
            Err(why) => (Vec::new(), why.into()),
        };
        let used: usize = notes.iter().map(|n| js::len(str_of(n, "text"))).sum();
        json!({"notes": notes, "used": used, "error": error,
            "limits": {"perNote": MAX_NOTE_CHARS, "total": MAX_NOTES_CHARS, "count": MAX_NOTES}})
    }

    fn change_notes<T>(
        &self,
        project: &str,
        change: impl FnOnce(&mut Vec<Value>) -> Result<T, NoteRefusal>,
    ) -> Result<T, NoteRefusal> {
        let _held = lock(&self.notes_file);
        let mut notes = self
            .read_notes(project)
            .map_err(|why| (500, format!("{why}; nothing was changed")))?;
        let out = change(&mut notes)?;
        let saved = self.ensure_dir(project).and_then(|dir| {
            let kept = json!({"version": 1, "notes": notes});
            write_private(&dir.join(FILE), &kept, Value::is_object)
        });
        saved.map_err(|why| (500, format!("the notes were not saved: {why}")))?;
        self.announce(
            "supervisor.notes",
            json!({"projectId": project, "change": "notes"}),
        );
        Ok(out)
    }

    /// Writes a note, or another text in its place. True: it was there before.
    pub(crate) fn write_note(
        &self,
        project: &str,
        name: &str,
        text: &str,
        by: &str,
    ) -> Result<bool, NoteRefusal> {
        let refuse = |why: String| Err((400, why));
        if !name_ok(name) {
            return refuse(format!(
                "a note's name is 1 to {MAX_NAME_CHARS} letters, digits, dots, dashes or underscores"
            ));
        }
        let text = js::trim(text);
        let long = js::len(text);
        if long == 0 {
            return refuse("a note needs a text; `delete` takes one away".into());
        }
        if long > MAX_NOTE_CHARS {
            return refuse(format!(
                "the text is {long} characters long; a note holds at most {MAX_NOTE_CHARS}"
            ));
        }
        if contains_secret_shape(text) {
            return refuse("the text carries a secret-shaped string (ADR-0127 §6)".into());
        }
        let now = self.now_iso();
        self.change_notes(project, |notes| {
            let others: usize = notes
                .iter()
                .filter(|n| n["name"] != name)
                .map(|n| js::len(str_of(n, "text")))
                .sum();
            if others + long > MAX_NOTES_CHARS {
                return Err((400, format!(
                    "the notes are full: the others hold {others} characters, this one has {long}, and together they may hold {MAX_NOTES_CHARS} — delete or shorten one first"
                )));
            }
            if let Some(note) = notes.iter_mut().find(|n| n["name"] == name) {
                note["text"] = text.into();
                note["updatedAt"] = now.into();
                note["by"] = by.into();
                return Ok(true);
            }
            if notes.len() >= MAX_NOTES {
                return Err((400, format!(
                    "the notes are full: {MAX_NOTES} of {MAX_NOTES} — delete one first"
                )));
            }
            notes.push(json!({"name": name, "text": text, "createdAt": now, "updatedAt": now, "by": by}));
            Ok(false)
        })
    }

    pub(crate) fn delete_note(&self, project: &str, name: &str) -> Result<(), NoteRefusal> {
        self.change_notes(project, |notes| {
            let before = notes.len();
            notes.retain(|n| n["name"] != name);
            if notes.len() == before {
                return Err((404, "there is no note with that name".into()));
            }
            Ok(())
        })
    }
}
