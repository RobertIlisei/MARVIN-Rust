//! `supervisor-messages.ts`: the conversation between the user and the
//! supervisor. No text in it is ever consent.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use marvin_base::fsx;
use marvin_turns::answer::Hand;
use marvin_turns::pending::EXTERNAL;
use serde_json::{Map, Value, json};

use crate::Supervisor;
use crate::util::{append_line, read_lines, str_of, too_long};

pub const MAX_USER_MESSAGE_CHARS: usize = 16_000;
pub const MAX_IMAGES_PER_MESSAGE: usize = 4;
pub const MAX_IMAGE_BYTES: usize = 3_750_000;
pub const KEEP_ATTACHMENTS_FOR_LAST: usize = 100;
pub const MAX_REPLY_REFS: usize = 10;

fn extension(media: &str) -> Option<&'static str> {
    match media {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        _ => None,
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(&c),
        })
}

pub struct Image {
    pub media_type: String,
    pub data: Vec<u8>,
}

fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some("image/png");
    }
    b.starts_with(&[0xff, 0xd8, 0xff]).then_some("image/jpeg")
}

/// `/^[A-Za-z0-9+/]+={0,2}$/`
fn base64_shaped(text: &str) -> bool {
    let body = text.trim_end_matches('=');
    !body.is_empty()
        && text.len() - body.len() <= 2
        && body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

pub fn parse_images(value: Option<&Value>) -> Result<Vec<Image>, (u16, String)> {
    let all = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(all)) => all,
        Some(_) => return Err((400, "images must be an array".into())),
    };
    if all.len() > MAX_IMAGES_PER_MESSAGE {
        return Err((
            400,
            format!("at most {MAX_IMAGES_PER_MESSAGE} images per message"),
        ));
    }
    let mut images = Vec::new();
    for (i, raw) in all.iter().enumerate() {
        let n = i + 1;
        let media = str_of(raw, "mediaType");
        if extension(media).is_none() {
            return Err((400, format!("image {n}: only PNG and JPEG are accepted")));
        }
        let not_base64 = || (400, format!("image {n}: not base64"));
        let data = raw["data"]
            .as_str()
            .filter(|d| d.len() % 4 == 0 && base64_shaped(d))
            .ok_or_else(not_base64)?;
        let large = (
            413,
            format!("image {n}: larger than {MAX_IMAGE_BYTES} bytes"),
        );
        if data.len() / 4 * 3 > MAX_IMAGE_BYTES + 3 {
            return Err(large);
        }
        // Node decodes what it can; the strict decoder refuses stray bits.
        let lenient = base64::engine::GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            base64::engine::GeneralPurposeConfig::new()
                .with_decode_allow_trailing_bits(true)
                .with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
        );
        let data = lenient
            .decode(data)
            .or_else(|_| STANDARD.decode(data))
            .map_err(|_| not_base64())?;
        if data.len() > MAX_IMAGE_BYTES {
            return Err(large);
        }
        if sniff(&data) != Some(media) {
            return Err((400, format!("image {n}: the bytes are not {media}")));
        }
        images.push(Image {
            media_type: media.into(),
            data,
        });
    }
    Ok(images)
}

fn read_origin(o: &Value) -> Option<Value> {
    match o["kind"].as_str()? {
        "message" => {
            let ids = o["messageIds"].as_array()?;
            ids.iter()
                .all(Value::is_string)
                .then(|| json!({"kind": "message", "messageIds": ids}))
        }
        "follow" => o["followId"]
            .as_str()
            .filter(|f| !f.is_empty())
            .map(|f| json!({"kind": "follow", "followId": f})),
        "event" => o["trigger"]
            .as_str()
            .map(|t| json!({"kind": "event", "trigger": t})),
        _ => None,
    }
}

fn read_attachments(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|a| {
            is_uuid(str_of(a, "id"))
                && extension(str_of(a, "mediaType")).is_some()
                && a["bytes"]
                    .as_f64()
                    .is_some_and(|b| b.fract() == 0.0 && b > 0.0)
        })
        .take(MAX_IMAGES_PER_MESSAGE)
        .map(|a| json!({"id": a["id"], "mediaType": a["mediaType"], "bytes": a["bytes"]}))
        .collect()
}

fn read_refs(v: &Value) -> Vec<Value> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            ["tab", "ledger", "item"].contains(&str_of(r, "kind"))
                && r["id"].is_string()
                && r["label"].is_string()
        })
        .take(MAX_REPLY_REFS)
        .map(|r| json!({"kind": r["kind"], "id": r["id"], "label": r["label"]}))
        .collect()
}

fn read_message(m: &Value) -> Option<Value> {
    let from = str_of(m, "from");
    if str_of(m, "id").is_empty() || (from != "user" && from != "supervisor") {
        return None;
    }
    m["text"].as_str()?;
    let mut out = Map::new();
    for key in ["id", "at", "from", "text"] {
        if let Some(v) = m.get(key) {
            out.insert(key.into(), v.clone());
        }
    }
    if from == "supervisor" && m["kind"] == "report" {
        out.insert("kind".into(), "report".into());
    }
    if let Some(wake) = m["wakeId"].as_str() {
        out.insert("wakeId".into(), wake.into());
    }
    if let Some(origin) = read_origin(&m["origin"]) {
        out.insert("origin".into(), origin);
    }
    if let Some(items) = m["items"]
        .as_array()
        .filter(|a| !a.is_empty() && a.iter().all(Value::is_string))
    {
        out.insert("items".into(), items.clone().into());
    }
    let refs = read_refs(&m["refs"]);
    if !refs.is_empty() {
        out.insert("refs".into(), refs.into());
    }
    if from == "user" && m["author"] == EXTERNAL {
        out.insert("author".into(), EXTERNAL.into());
    }
    if from == "user" {
        let attachments = read_attachments(&m["attachments"]);
        if !attachments.is_empty() {
            out.insert("attachments".into(), attachments.into());
        }
    }
    Some(Value::Object(out))
}

fn write_new(path: &std::path::Path, data: &[u8]) -> Result<(), String> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all()))
        .map_err(|e| fsx::node_error(&e, "open", path))
}

impl Supervisor {
    /// Where an attachment is, if the id and the type are ones this wrote.
    pub fn attachment_path(&self, project: &str, attachment: &Value) -> Option<PathBuf> {
        let id = str_of(attachment, "id");
        let ext = extension(str_of(attachment, "mediaType"))?;
        is_uuid(id).then(|| {
            Some(
                self.dir(project)?
                    .join("attachments")
                    .join(format!("{id}.{ext}")),
            )
        })?
    }

    /// Oldest first; `limit` keeps the newest.
    pub fn list_messages(&self, project: &str, limit: Option<usize>) -> Vec<Value> {
        let Some(path) = self.dir(project).map(|d| d.join("messages.jsonl")) else {
            return Vec::new();
        };
        let mut all: Vec<Value> = read_lines(&path).iter().filter_map(read_message).collect();
        if let Some(limit) = limit.filter(|l| *l > 0) {
            all.drain(..all.len().saturating_sub(limit));
        }
        all
    }

    fn append_message(&self, project: &str, message: Value) -> Result<Value, String> {
        let dir = self.ensure_dir(project)?;
        append_line(&dir.join("messages.jsonl"), &message)?;
        self.announce(
            "supervisor.message",
            json!({"projectId": project, "id": message["id"], "from": message["from"]}),
        );
        Ok(message)
    }

    fn prune_attachments(&self, project: &str) {
        let Some(own) = self.dir(project) else { return };
        let dir = own.join("attachments");
        // Read as no messages, every image would go.
        if fsx::read_text(&own.join("messages.jsonl")).is_err() {
            return;
        }
        let keep: Vec<String> = self
            .list_messages(project, Some(KEEP_ATTACHMENTS_FOR_LAST))
            .iter()
            .filter_map(|m| m["attachments"].as_array())
            .flatten()
            .map(|a| str_of(a, "id").to_string())
            .collect();
        for name in fsx::read_dir_names(&dir).unwrap_or_default() {
            let id = name
                .strip_suffix(".png")
                .or_else(|| name.strip_suffix(".jpg"))
                .unwrap_or(&name);
            if is_uuid(id) && !keep.iter().any(|k| k == id) {
                // Housekeeping: a failure must not refuse the message.
                let _ = fs::remove_file(dir.join(&name));
            }
        }
    }

    pub fn add_user_message(
        &self,
        project: &str,
        text: &str,
        images: &[Image],
    ) -> Result<Value, String> {
        self.add_message_from(project, text, images, Hand::Unkeyed)
    }

    /// `from` stays "user", which is the side of the conversation; `author`
    /// says when it was another program.
    pub fn add_message_from(
        &self,
        project: &str,
        text: &str,
        images: &[Image],
        hand: Hand,
    ) -> Result<Value, String> {
        if let Some(why) = too_long("the message", text, MAX_USER_MESSAGE_CHARS) {
            return Err(why);
        }
        let mut written: Vec<PathBuf> = Vec::new();
        let made = (|| {
            let mut attachments = Vec::new();
            if !images.is_empty() {
                let dir = self.ensure_dir(project)?.join("attachments");
                fs::create_dir_all(&dir).map_err(|e| fsx::node_error(&e, "mkdir", &dir))?;
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            }
            for image in images.iter().take(MAX_IMAGES_PER_MESSAGE) {
                let a = json!({"id": uuid::Uuid::new_v4().to_string(),
                    "mediaType": image.media_type, "bytes": image.data.len()});
                let file = self
                    .attachment_path(project, &a)
                    .ok_or("invalid attachment")?;
                write_new(&file, &image.data)?;
                written.push(file);
                attachments.push(a);
            }
            let mut message = json!({
                "id": uuid::Uuid::new_v4().to_string(),
                "at": self.now_iso(),
                "from": "user",
                "text": text,
            });
            if hand == Hand::External {
                message["author"] = EXTERNAL.into();
            }
            if !attachments.is_empty() {
                message["attachments"] = attachments.into();
            }
            self.append_message(project, message)
        })();
        match &made {
            Ok(_) => self.prune_attachments(project),
            Err(_) => written.iter().for_each(|f| {
                let _ = fs::remove_file(f);
            }),
        }
        made
    }

    /// `wake` is the wake's id and origin, when a wake wrote it.
    pub fn add_supervisor_reply(
        &self,
        project: &str,
        text: &str,
        wake: Option<(&str, &Value)>,
        items: &[String],
        refs: &[Value],
    ) -> Result<Value, String> {
        if let Some(why) = too_long("the reply", text, MAX_USER_MESSAGE_CHARS) {
            return Err(why);
        }
        let origin = wake.and_then(|(_, o)| read_origin(o));
        let refs = read_refs(&Value::from(refs.to_vec()));
        let mut message = json!({
            "id": uuid::Uuid::new_v4().to_string(),
            "at": self.now_iso(),
            "from": "supervisor",
            "text": text,
        });
        if origin.as_ref().is_some_and(|o| o["kind"] != "message") {
            message["kind"] = "report".into();
        }
        if let Some((id, _)) = wake {
            message["wakeId"] = id.into();
        }
        if let Some(origin) = origin {
            message["origin"] = origin;
        }
        if wake.is_some() && !items.is_empty() {
            message["items"] = items.into();
        }
        if !refs.is_empty() {
            message["refs"] = refs.into();
        }
        self.append_message(project, message)
    }

    pub fn get_user_message(&self, project: &str, id: &str) -> Option<Value> {
        self.list_messages(project, None)
            .into_iter()
            .find(|m| m["id"] == id && m["from"] == "user")
    }

    pub fn unanswered_user_messages(&self, project: &str) -> Vec<Value> {
        let all = self.list_messages(project, None);
        let mut answered = std::collections::HashSet::new();
        let mut legacy_cut: i64 = -1;
        for (i, m) in (0i64..).zip(&all) {
            if m["from"] != "supervisor" {
                continue;
            }
            if m["origin"]["kind"] == "message" {
                for id in m["origin"]["messageIds"].as_array().into_iter().flatten() {
                    answered.insert(id.as_str().unwrap_or_default().to_string());
                }
            } else if m.get("origin").is_none() {
                legacy_cut = i;
            }
        }
        (0i64..)
            .zip(all)
            .filter(|(i, m)| {
                m["from"] == "user" && *i > legacy_cut && !answered.contains(str_of(m, "id"))
            })
            .map(|(_, m)| m)
            .collect()
    }
}
