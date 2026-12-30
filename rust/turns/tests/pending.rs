//! `pending-input.test.ts`, and its exactly-once rules.

use marvin_base::paths::DataDir;
use marvin_turns::pending::{MAX_PENDING, Pending, STALE_AFTER, render_prompt};

fn queue() -> (tempfile::TempDir, Pending) {
    let dir = tempfile::tempdir().expect("temp");
    let pending = Pending::new(DataDir(dir.path().to_path_buf()));
    (dir, pending)
}

fn add(pending: &Pending, text: &str, at: i64) -> String {
    pending
        .enqueue("proj", "sess", text, at, false)
        .expect("queued")
        .message
        .id
}

fn texts(messages: &[marvin_turns::pending::Message]) -> Vec<String> {
    messages.iter().map(|m| m.text.clone()).collect()
}

fn file(dir: &tempfile::TempDir) -> std::path::PathBuf {
    dir.path().join("sessions/proj/sess.pending.json")
}

#[test]
fn a_message_is_on_disk_and_survives_a_restart() {
    let (dir, pending) = queue();
    add(&pending, "Update graphify", 5);
    let stored = std::fs::read_to_string(file(&dir)).expect("on disk");
    assert!(stored.starts_with("{\n  \"messages\": [\n    {\n      \"id\": \""));
    assert!(
        stored.ends_with("\"text\": \"Update graphify\",\n      \"queuedAt\": 5\n    }\n  ]\n}")
    );
    let restarted = Pending::new(DataDir(dir.path().to_path_buf()));
    assert_eq!(texts(&restarted.list("proj", "sess")), ["Update graphify"]);
}

#[test]
fn a_drain_takes_everything_once() {
    let (_dir, pending) = queue();
    add(&pending, "one", 1);
    add(&pending, "two", 2);
    assert_eq!(
        texts(&pending.drain("proj", "sess").expect("drain")),
        ["one", "two"]
    );
    assert!(pending.list("proj", "sess").is_empty());
    assert!(pending.drain("proj", "sess").expect("drain").is_empty());
    assert!(pending.drain("nope", "nothing").expect("drain").is_empty());
}

#[test]
fn empty_text_and_unsafe_identities_are_refused() {
    let (_dir, pending) = queue();
    assert_eq!(
        pending
            .enqueue("proj", "sess", "   ", 1, false)
            .expect_err("empty"),
        "empty message"
    );
    for (project, session) in [("../etc", "sess"), ("proj", "../../x")] {
        assert_eq!(
            pending
                .enqueue(project, session, "x", 1, false)
                .expect_err("unsafe"),
            "invalid session identity"
        );
    }
}

#[test]
fn a_damaged_file_does_not_wedge_the_session() {
    let (dir, pending) = queue();
    add(&pending, "first", 1);
    std::fs::write(file(&dir), "{ truncated").expect("damage");
    assert!(pending.list("proj", "sess").is_empty());
    add(&pending, "after corruption", 2);
    assert_eq!(texts(&pending.list("proj", "sess")), ["after corruption"]);
}

#[test]
fn the_oldest_is_dropped_beyond_the_cap() {
    let (_dir, pending) = queue();
    for i in 0..MAX_PENDING + 3 {
        add(&pending, &format!("msg {i}"), i as i64);
    }
    let held = texts(&pending.list("proj", "sess"));
    assert_eq!(held.len(), MAX_PENDING);
    assert_eq!(held.last().map(String::as_str), Some("msg 22"));
    assert!(!held.contains(&"msg 0".to_string()));
}

#[test]
fn a_fresh_message_is_passed_verbatim_and_a_stale_one_is_flagged() {
    let (_dir, pending) = queue();
    let odd = "run `make e2e` — and DON'T touch main";
    add(&pending, odd, 1_000_000);
    let taken = pending.drain("proj", "sess").expect("drain");
    assert_eq!(render_prompt(&taken, 1_005_000).as_deref(), Some(odd));
    let late = 1_000_000 + STALE_AFTER.as_millis() as i64 + 60_000;
    let out = render_prompt(&taken, late).expect("one");
    assert!(out.starts_with("[queued 4 minutes ago, while another turn was running]\n\n"));
    assert!(out.contains("still what's needed"));
    assert_eq!(render_prompt(&[], 0), None);
}

#[test]
fn several_messages_become_one_prompt_oldest_first() {
    let (_dir, pending) = queue();
    add(&pending, "first", 1_000);
    add(&pending, "second", 2_000);
    add(&pending, "third", 63_000);
    let out = render_prompt(&pending.drain("proj", "sess").expect("drain"), 64_000).expect("all");
    let expected = "[3 messages queued while another turn was running, oldest first]\n\n— (1 minute ago) first\n— (1 minute ago) second\n— (1s ago) third\n\nTreat these as one instruction set in order.";
    assert!(out.starts_with(expected), "{out}");
    assert!(out.contains("the later wins"));
}

/// The exactly-once rules: what a starting turn has claimed is left to it, and
/// a restart, which forgets the claim, gives it to the next turn.
#[test]
fn a_claimed_message_is_left_by_a_drain_until_it_is_removed() {
    let (dir, pending) = queue();
    let claimed = pending
        .enqueue("proj", "sess", "mine", 1, true)
        .expect("queued")
        .message
        .id;
    add(&pending, "other", 2);
    let starts = |p: &Pending| p.sessions_with_start_now();
    assert_eq!(starts(&pending), [("proj".to_string(), "sess".to_string())]);
    pending.claim(&claimed);
    assert!(starts(&pending).is_empty());
    assert_eq!(
        texts(&pending.drain("proj", "sess").expect("drain")),
        ["other"]
    );
    assert_eq!(texts(&pending.list("proj", "sess")), ["mine"]);

    let restarted = Pending::new(DataDir(dir.path().to_path_buf()));
    assert_eq!(
        starts(&restarted),
        [("proj".to_string(), "sess".to_string())]
    );

    pending.remove("proj", "sess", &claimed).expect("remove");
    assert!(pending.list("proj", "sess").is_empty());
}

/// Plan 5.2 point 3: a change of the file is a read and a write; nothing may be
/// lost between them.
#[test]
fn concurrent_messages_are_all_kept_and_each_is_drained_once() {
    let (_dir, pending) = queue();
    for _ in 0..20 {
        let taken = std::thread::scope(|scope| {
            let writers: Vec<_> = (0..8)
                .map(|i| {
                    let pending = &pending;
                    scope.spawn(move || add(pending, &format!("m{i}"), i))
                })
                .collect();
            let early = pending.drain("proj", "sess").expect("drain");
            writers.into_iter().for_each(|w| {
                w.join().expect("writer");
            });
            early
        });
        let mut all = texts(&taken);
        all.extend(texts(&pending.drain("proj", "sess").expect("drain")));
        all.sort();
        assert_eq!(all, ["m0", "m1", "m2", "m3", "m4", "m5", "m6", "m7"]);
    }
}

#[test]
fn a_queue_with_a_null_row_is_not_drained() {
    let (dir, pending) = queue();
    let held = r#"{"messages": [null, {"id": "a", "text": "t", "queuedAt": 1}]}"#;
    std::fs::create_dir_all(file(&dir).parent().expect("folder")).expect("folder");
    std::fs::write(file(&dir), held).expect("written");
    assert!(pending.drain("proj", "sess").is_err());
    assert!(pending.remove("proj", "sess", "a").is_err());
    assert_eq!(std::fs::read_to_string(file(&dir)).expect("read"), held);
}

#[test]
fn a_queue_file_that_is_no_object_holds_nothing() {
    for held in [r#"[1, null, "a", {}]"#, "7", "null", "{cut"] {
        let (dir, pending) = queue();
        std::fs::create_dir_all(file(&dir).parent().expect("folder")).expect("folder");
        std::fs::write(file(&dir), held).expect("written");
        assert!(pending.drain("proj", "sess").expect(held).is_empty());
    }
}

/// What `change` answers while the file cannot be read; it is there as before.
fn unreadable<T>(file: &std::path::Path, change: impl FnOnce() -> T) -> T {
    use std::os::unix::fs::PermissionsExt;
    let allow = |mode| std::fs::set_permissions(file, std::fs::Permissions::from_mode(mode));
    let before = std::fs::read(file).expect("done");
    allow(0o000).expect("done");
    let answer = change();
    allow(0o600).expect("done");
    assert_eq!(
        std::fs::read(file).expect("done"),
        before,
        "{}",
        file.display()
    );
    answer
}

#[test]
fn a_queue_that_cannot_be_read_is_never_replaced() {
    let (dir, pending) = queue();
    let first = add(&pending, "one", 1);
    unreadable(&file(&dir), || {
        assert!(pending.enqueue("proj", "sess", "two", 2, false).is_err());
        assert!(pending.remove("proj", "sess", &first).is_err());
        assert!(pending.drain("proj", "sess").is_err());
        assert!(pending.clear("proj", "sess").is_err());
    });
    add(&pending, "two", 2);
    assert_eq!(texts(&pending.list("proj", "sess")), ["one", "two"]);
}
