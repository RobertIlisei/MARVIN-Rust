//! Whom the ledger's route names for a line (ADR-0151): the user only for what
//! the user did.

#![allow(clippy::unwrap_used)]

mod common;

use common::scenes::*;
use common::{PROJECT, World};
use marvin_files::routes::Query;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

/// The verb and the actor of every line, oldest first.
fn log(w: &World) -> Vec<(String, String)> {
    let query = Query::of(Some("projectId=proj&limit=500"));
    let reply = w.supervisor.ledger_get(Some(&w.token), &query);
    let of = |e: &Value, key: &str| e[key].as_str().unwrap().to_string();
    said(&reply)["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (of(e, "verb"), of(e, "actor")))
        .collect()
}

fn act(w: &World, hand: Hand, mut body: Value) {
    body["projectId"] = PROJECT.into();
    w.supervisor
        .apply_action_by(&body, Some(&w.token), hand)
        .unwrap();
}

/// What `did` adds to the log.
fn added(w: &World, did: impl FnOnce()) -> Vec<(String, String)> {
    let before = log(w).len();
    did();
    log(w).split_off(before)
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(v, a)| ((*v).to_string(), (*a).to_string()))
        .collect()
}

#[tokio::test]
async fn a_control_line_is_of_the_hand_that_gave_it() {
    let w = ready();
    let stop = json!({"action": "stop-all", "by": "night helper"});
    for (hand, stopped) in [
        (Hand::External, "external"),
        // Without a key the name is all there is.
        (Hand::Unkeyed, "external"),
        (Hand::User, "user"),
    ] {
        let log = added(&w, || act(&w, hand, stop.clone()));
        assert_eq!(log, pairs(&[("stop-all", stopped)]), "{hand:?}");
        let log = added(&w, || act(&w, Hand::User, json!({"action": "release"})));
        assert_eq!(log, pairs(&[("release", "user")]));
    }
    let nameless = json!({"action": "stop-all"});
    let log = added(&w, || act(&w, Hand::Unkeyed, nameless));
    assert_eq!(log, pairs(&[("stop-all", "user")]));
    act(&w, Hand::User, json!({"action": "release"}));
    for (hand, who) in [(Hand::External, "external"), (Hand::User, "user")] {
        let lower = json!({"action": "delegate", "marvinSessionId": "tab", "level": "observe"});
        let log = added(&w, || act(&w, hand, lower));
        assert_eq!(log, pairs(&[("delegate", who)]));
        let log = added(&w, || {
            w.supervisor
                .note_role_change("model", Some("claude-sonnet-5"), hand);
        });
        assert_eq!(log, pairs(&[("model", who)]));
        let text = json!({"projectId": PROJECT, "text": "look at it"}).to_string();
        let log = added(&w, || {
            let sent = w
                .supervisor
                .message_post(Some(&w.token), hand, text.as_bytes());
            assert_eq!(sent.status, 200);
        });
        assert_eq!(log, pairs(&[("message", who)]));
    }
}

#[tokio::test]
async fn what_marvin_does_by_itself_is_not_the_users() {
    let w = ready();
    act(
        &w,
        Hand::User,
        json!({"action": "new-tabs", "level": "observe"}),
    );
    let log = added(&w, || {
        w.supervisor.note_new_tab(PROJECT, "later-tab", false)
    });
    assert_eq!(log, pairs(&[("delegate", "runtime")]));
    let id = give(&w, &terms("accept", "shadow")).await;
    // One that somebody widened on disk.
    let file = w.dir.path().join("data/supervisor/proj/mandates.json");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.replace("shadow", "on")).unwrap();
    let log = added(&w, || {
        assert!(w.supervisor.mandates(PROJECT)[0].1.is_some());
    });
    assert_eq!(log, pairs(&[("mandate.refused", "runtime")]));
    std::fs::write(&file, text).unwrap();
    let log = added(&w, || {
        let taken = json!({"action": "withdraw", "id": id});
        assert_eq!(post(&w, Hand::External, taken).0, 200);
    });
    assert_eq!(log, pairs(&[("mandate.withdrawn", "external")]));
    let log = added(&w, || {
        w.supervisor.pause_for_fault(PROJECT, "it failed", "budget");
    });
    assert_eq!(log, pairs(&[("auto-pause", "runtime")]));
}

#[tokio::test]
async fn a_click_and_a_reply_are_of_whoever_made_them() {
    let w = ready();
    let (_, asked) = propose(&w, Hand::User, &terms("accept", "shadow"));
    let before = log(&w).len();
    click(&w, Hand::External, &asked["itemId"], "dismiss").await;
    let (_, asked) = propose(&w, Hand::User, &terms("model", "shadow"));
    let (status, said) = click(&w, Hand::User, &asked["itemId"], "approve").await;
    assert_eq!(status, 200, "{said}");
    let id = say(&w, "How is it going?");
    w.verbs_for(Some(vec![id]))
        .call("reply", &json!({"text": "It goes on."}))
        .await;
    let log = log(&w).split_off(before);
    let of = |verb: &str| {
        let of = |(v, _): &&(String, String)| v == verb;
        let all: Vec<&str> = log.iter().filter(of).map(|(_, a)| a.as_str()).collect();
        all
    };
    assert_eq!(of("inbox.dismiss"), ["external"], "{log:?}");
    assert_eq!(of("inbox.consent"), ["user"], "{log:?}");
    assert_eq!(of("mandate.given"), ["user"], "{log:?}");
    assert_eq!(of("reply"), ["supervisor"], "{log:?}");
}

/// Lines that name nobody are read as their kind says.
#[tokio::test]
async fn a_line_without_a_name_keeps_its_reading() {
    let w = ready();
    let before = log(&w).len();
    for line in [
        json!({"kind": "control", "verb": "pause"}),
        json!({"kind": "control", "verb": "auto-pause"}),
        json!({"kind": "verb", "verb": "send"}),
        json!({"kind": "wake", "verb": "end"}),
        json!({"kind": "program", "verb": "confirm", "by": "external"}),
    ] {
        w.supervisor.followups.ledger.append(PROJECT, &line);
    }
    let read = pairs(&[
        ("pause", "user"),
        ("auto-pause", "runtime"),
        ("send", "supervisor"),
        ("end", "runtime"),
        ("confirm", "external"),
    ]);
    assert_eq!(log(&w).split_off(before), read);
}
