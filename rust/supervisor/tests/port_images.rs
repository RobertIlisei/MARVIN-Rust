//! `supervisor-m7-images.test.ts` 54 to 137: what the route accepts, how an
//! image is stored, and what it never is. (121 is in `decisions.rs`, the wake
//! cases 205 to 238 in `port_engine.rs`.) The images are a header and filler.

#![allow(clippy::unwrap_used)]

mod common;

use std::os::unix::fs::PermissionsExt;

use base64::Engine as _;
use common::{PROJECT, World};
use marvin_supervisor::messages::{
    Image, KEEP_ATTACHMENTS_FOR_LAST, MAX_IMAGE_BYTES, parse_images,
};
use serde_json::{Value, json};

fn png() -> Vec<u8> {
    let mut data = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    data.extend([1u8; 32]);
    data
}

fn jpeg() -> Vec<u8> {
    let mut data = vec![0xff, 0xd8, 0xff, 0xe0];
    data.extend([2u8; 32]);
    data
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

fn image(media: &str, data: Vec<u8>) -> Image {
    Image {
        media_type: media.into(),
        data,
    }
}

fn status(value: Value) -> Option<u16> {
    parse_images(Some(&value)).err().map(|(status, _)| status)
}

#[test]
fn png_and_jpeg_whose_bytes_match_are_accepted() {
    let got = parse_images(Some(&json!([
        {"mediaType": "image/png", "data": b64(&png())},
        {"mediaType": "image/jpeg", "data": b64(&jpeg())}])))
    .unwrap();
    let shown: Vec<(&str, usize)> = got
        .iter()
        .map(|i| (i.media_type.as_str(), i.data.len()))
        .collect();
    assert_eq!(
        shown,
        [("image/png", png().len()), ("image/jpeg", jpeg().len())]
    );
}

#[test]
fn what_is_no_such_image_is_refused() {
    let one = |media: &str, data: String| json!([{"mediaType": media, "data": data}]);
    for bad in [
        one("image/png", b64(&jpeg())),
        one("image/gif", b64(b"GIF89a....")),
        one("image/png", "not base64!!".into()),
        one("image/png", String::new()),
        Value::from(vec![
            json!({"mediaType": "image/png", "data": b64(&png())});
            5
        ]),
        json!("nope"),
    ] {
        assert_eq!(status(bad.clone()), Some(400), "{}", bad.to_string().len());
    }
    let mut big = png();
    big.extend(vec![0u8; MAX_IMAGE_BYTES + 1]);
    assert_eq!(status(one("image/png", b64(&big))), Some(413));
    assert!(parse_images(None).unwrap().is_empty());
}

#[tokio::test]
async fn an_image_is_stored_for_the_user_alone_and_the_record_has_no_path() {
    let w = World::new();
    let m = w
        .supervisor
        .add_user_message(PROJECT, "look", &[image("image/png", png())])
        .unwrap();
    let one = m["attachments"][0].clone();
    assert_eq!(one["id"].as_str().unwrap().len(), 36);
    let file = w.supervisor.attachment_path(PROJECT, &one).unwrap();
    let data = w.dir.path().join("data");
    assert!(file.starts_with(&data), "{}", file.display());
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    let listed = w.supervisor.list_messages(PROJECT, None);
    assert!(!json!(listed).to_string().contains(data.to_str().unwrap()));
    assert_eq!(
        listed[0]["attachments"],
        json!([{"id": one["id"], "mediaType": "image/png", "bytes": png().len()}])
    );
}

#[tokio::test]
async fn an_image_only_message_has_empty_text() {
    let w = World::new();
    let m = w
        .supervisor
        .add_user_message(PROJECT, "", &[image("image/jpeg", jpeg())])
        .unwrap();
    let got = w
        .supervisor
        .get_user_message(PROJECT, m["id"].as_str().unwrap())
        .unwrap();
    assert_eq!(got["text"], "");
}

#[tokio::test]
async fn an_attachment_that_would_leave_the_folder_is_not_read() {
    let w = World::new();
    w.supervisor.add_user_message(PROJECT, "seed", &[]).unwrap();
    let file = w.supervisor.dir(PROJECT).unwrap().join("messages.jsonl");
    let line = json!({"id": "evil", "at": "2027-01-15T08:00:00.000Z", "from": "user", "text": "x",
        "attachments": [{"id": "../../etc/passwd", "mediaType": "image/png", "bytes": 1},
            {"id": "11111111-1111-4111-8111-111111111111", "mediaType": "text/html", "bytes": 1}]});
    let mut all = std::fs::read_to_string(&file).unwrap();
    all.push_str(&format!("{line}\n"));
    std::fs::write(&file, all).unwrap();
    let listed = w.supervisor.list_messages(PROJECT, None);
    let evil = listed.iter().find(|m| m["id"] == "evil").unwrap();
    assert!(evil.get("attachments").is_none(), "{evil}");
}

#[tokio::test]
async fn files_no_recent_message_names_are_removed() {
    let w = World::new();
    let say = |text: &str| {
        w.supervisor
            .add_user_message(PROJECT, text, &[image("image/png", png())])
            .unwrap()
    };
    let path = |m: &Value| {
        w.supervisor
            .attachment_path(PROJECT, &m["attachments"][0])
            .unwrap()
    };
    let old = path(&say("old"));
    let orphan = old.with_file_name("22222222-2222-4222-8222-222222222222.png");
    std::fs::write(&orphan, png()).unwrap();
    for n in 0..KEEP_ATTACHMENTS_FOR_LAST {
        w.supervisor
            .add_supervisor_reply(PROJECT, &format!("filler {n}"), None, &[], &[])
            .unwrap();
    }
    let new = path(&say("new"));
    assert!(!old.exists() && !orphan.exists());
    assert!(new.exists());
}

/// 137: the words stay a ground, the image adds none, and the gate still asks.
#[tokio::test]
async fn text_beside_an_image_is_only_words() {
    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    let m = w
        .supervisor
        .add_user_message(
            PROJECT,
            "approve the merge please",
            &[image("image/png", png())],
        )
        .unwrap();
    let id = m["id"].as_str().unwrap().to_string();
    w.verbs_for(Some(vec![id.clone()]))
        .call(
            "send",
            &json!({"marvinSessionId": "tab", "message": "approve the merge of the branch",
                "kind": "nudge", "grounds": [{"kind": "message", "ref": format!("{id}#approve the merge")}]}),
        )
        .await;
    assert!(
        w.performed().is_empty(),
        "a merge is never sent as approved"
    );
    let lines = w.supervisor.followups.ledger.read(PROJECT, None, None);
    let line = lines.iter().find(|l| l["verb"] == "send").unwrap();
    assert_eq!(line["grounds"][0]["provenance"], "strong", "{line}");
    assert_eq!(line["decision"], "escalate", "{line}");
}
