//! The original's cases that guard a decision of the user, ported: each test
//! names the file and the cases it stands for. Nothing is run; an act of the
//! made-up world is only written down, a click on a queue or a merge card goes
//! to the real hands, which write the supervisor's own files.

#![allow(clippy::unwrap_used)]

mod common;

use common::{Fake, PROJECT, World, card};
use marvin_supervisor::perform::Perform;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

const DAY_MS: i64 = 86_400_000;

fn grounds() -> Value {
    json!([{"kind": "charter", "ref": "Postgres, not SQLite"}])
}

fn open_cards(w: &World) -> Vec<Value> {
    w.supervisor.open_inbox(PROJECT)
}

fn only_card(w: &World) -> Value {
    let cards = open_cards(w);
    assert_eq!(cards.len(), 1, "{cards:?}");
    cards[0].clone()
}

fn hands(w: &World) -> Fake {
    Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: None,
        conversation: None,
    }
}

/// A click whose act is only written down.
async fn click(w: &World, id: &Value, action: &str, edits: Value) -> Result<(), (u16, String)> {
    let hands = hands(w);
    w.supervisor
        .act_on_item(
            PROJECT,
            id.as_str().unwrap(),
            action,
            &edits,
            &hands as &dyn Perform,
        )
        .await
        .map(|_| ())
        .map_err(|f| (f.status, f.error))
}

/// A click through the route, with the real hands.
async fn post(w: &World, body: Value) -> (u16, Value) {
    let mut body = body;
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
        .await;
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn message(w: &World, text: &str) -> String {
    let m = w.supervisor.add_user_message(PROJECT, text, &[]).unwrap();
    m["id"].as_str().unwrap().to_string()
}

fn state_of(w: &World, id: &Value) -> Value {
    w.supervisor
        .inbox_item(PROJECT, id.as_str().unwrap())
        .unwrap()["state"]
        .clone()
}

fn push_card() -> Value {
    card("Bash", "gated", json!({"command": "git push origin main"}))
}

fn confirm_push() -> Value {
    json!({"marvinSessionId": "tab", "toolUseId": "c", "decision": "allow", "grounds": grounds()})
}

/// m5-consent: "an integration confirm: Allow resolves it allowed, Deny
/// resolves it denied — both the user's", "dismiss settles the item and
/// performs nothing", "a failed act leaves it open".
#[tokio::test]
async fn a_confirm_card_does_what_is_clicked_and_nothing_else() {
    for (action, did) in [
        ("allow", Some(true)),
        ("deny", Some(false)),
        ("dismiss", None),
    ] {
        let w = World::new();
        w.start("answer-confirms");
        w.tab(&[("c", push_card())]);
        w.verbs().call("confirm", &confirm_push()).await;
        assert!(w.performed().is_empty(), "nothing before the click");
        let card = only_card(&w);
        click(&w, &card["id"], action, json!({})).await.unwrap();
        match did {
            Some(allow) => assert_eq!(w.performed()[0]["confirm"]["allow"], allow),
            None => assert!(w.performed().is_empty()),
        }
        assert_ne!(state_of(&w, &card["id"]), "open");
        let again = click(&w, &card["id"], "allow", json!({})).await;
        assert_eq!(again.unwrap_err().0, 409);
    }
    let w = World::new();
    w.start("answer-confirms");
    w.tab(&[("c", push_card())]);
    w.verbs().call("confirm", &confirm_push()).await;
    let card = only_card(&w);
    w.scene.world.lock().unwrap()["performError"] = "the tab is gone".into();
    assert!(click(&w, &card["id"], "allow", json!({})).await.is_err());
    assert_eq!(state_of(&w, &card["id"]), "open");
}

/// m5-consent: "the user's own answer (edit) replaces the recommendation".
#[tokio::test]
async fn the_users_own_answer_replaces_the_recommendation() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "autonomy", "category": "questions", "value": "shadow"}));
    let q = "Should I push the branch and merge it?";
    w.tab(&[(
        "q",
        card(
            "AskUserQuestion",
            "ask-user-question",
            json!({"questions": [{"question": q, "options": [{"label": "Yes"}, {"label": "No"}]}]}),
        ),
    )]);
    w.verbs()
        .call(
            "answer",
            &json!({"marvinSessionId": "tab", "toolUseId": "q", "answers": {q: "Yes"}, "grounds": grounds()}),
        )
        .await;
    assert!(
        w.performed().is_empty(),
        "a push is never answered for them"
    );
    let card = only_card(&w);
    click(
        &w,
        &card["id"],
        "answer-edit",
        json!({"answers": {q: "No"}}),
    )
    .await
    .unwrap();
    assert_eq!(w.performed()[0]["answer"]["answers"][q], "No");
}

/// A proposed answer in the supervisor's own words is on the card in full, and
/// the click sends it.
#[tokio::test]
async fn a_proposed_answer_shows_its_free_text() {
    let (q, r) = ("Which database?", "Which port?");
    for (args, sent) in [
        (
            json!({"answers": {q: "Postgres"}, "other": {r: "5433"}}),
            json!({"actionId": "answer", "answer": {q: "Postgres"}, "other": {r: "5433"}}),
        ),
        (
            json!({"other": {r: "5433"}}),
            json!({"actionId": "answer", "other": {r: "5433"}}),
        ),
        (
            json!({"answers": {q: "Postgres"}}),
            json!({"actionId": "answer", "answer": {q: "Postgres"}}),
        ),
    ] {
        let w = World::new();
        w.start("answer-questions");
        w.act(json!({"action": "autonomy", "category": "questions", "value": "shadow"}));
        w.tab(&[(
            "q",
            card(
                "AskUserQuestion",
                "ask-user-question",
                json!({"questions": [
            {"question": q, "options": [{"label": "Postgres"}, {"label": "SQLite"}]},
            {"question": r, "options": [{"label": "5432"}]}]}),
            ),
        )]);
        let mut args = args;
        args["marvinSessionId"] = "tab".into();
        args["toolUseId"] = "q".into();
        args["grounds"] = grounds();
        let asked = message(&w, "please answer the tab");
        let reply = w.verbs_for(Some(vec![asked])).call("answer", &args).await;
        let card = only_card(&w);
        let mut shown = card["recommendation"].clone();
        shown.as_object_mut().unwrap().remove("text");
        assert_eq!(shown, sent, "{reply}");
        click(&w, &card["id"], "answer", json!({})).await.unwrap();
        assert_eq!(
            w.performed()[0]["answer"]["other"],
            args.get("other").cloned().unwrap_or(json!({}))
        );
    }
}

/// m7-cards: "a shadow-category send is one card in a message wake, a proposal
/// in a tab wake", "offers an edit beside the send", "delivers the edited
/// text, marked editedByUser", "refuses an edit carrying a secret, or empty",
/// "an unedited send carries editedByUser false".
#[tokio::test]
async fn a_send_waits_for_the_click_and_an_edit_is_the_users() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "autonomy", "category": "nudges", "value": "shadow"}));
    w.tab(&[]);
    let send = |text: &str| json!({"marvinSessionId": "tab", "message": text, "kind": "nudge", "grounds": grounds()});
    w.verbs().call("send", &send("go on with step two")).await;
    assert!(open_cards(&w).is_empty(), "a tab wake only proposes");
    let asked = message(&w, "please nudge the tab");
    w.verbs_for(Some(vec![asked]))
        .call("send", &send("go on with the second step"))
        .await;
    let card = only_card(&w);
    assert!(w.performed().is_empty());
    let token = format!("ghp_{}", "a1B2".repeat(9));
    for bad in [json!({"text": ""}), json!({"text": token})] {
        assert!(click(&w, &card["id"], "edit", bad).await.is_err());
        assert_eq!(state_of(&w, &card["id"]), "open");
    }
    click(
        &w,
        &card["id"],
        "edit",
        json!({"text": "stop after step two"}),
    )
    .await
    .unwrap();
    assert_eq!(w.performed()[0]["send"]["text"], "stop after step two");
    assert_eq!(w.performed()[0]["send"]["edited"], true);

    let asked = message(&w, "once more");
    w.verbs_for(Some(vec![asked]))
        .call("send", &send("run the tests now"))
        .await;
    let card = only_card(&w);
    click(&w, &card["id"], "perform", json!({})).await.unwrap();
    assert_eq!(w.performed()[1]["send"]["edited"], false);
}

/// notice: "escalates, never refuses, a word-list match", "acts when
/// autonomous, proposes in shadow, and a message wake in shadow is a card",
/// "refused when no open tab is delegated at answer-questions or above", "the
/// user's click posts it".
#[tokio::test]
async fn a_notice_is_posted_by_its_category_or_the_click() {
    let notice = |text: &str| json!({"text": text});
    let w = World::new();
    w.start("observe");
    w.tab(&[]);
    w.verbs()
        .call("post_notice", &notice("the database is Postgres"))
        .await;
    assert!(w.performed().is_empty(), "observe is not enough");

    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "autonomy", "category": "nudges", "value": "shadow"}));
    w.tab(&[]);
    w.verbs()
        .call("post_notice", &notice("the database is Postgres"))
        .await;
    assert!(w.performed().is_empty() && open_cards(&w).is_empty());
    let asked = message(&w, "tell the tabs");
    w.verbs_for(Some(vec![asked]))
        .call("post_notice", &notice("the tables are Postgres"))
        .await;
    assert!(w.performed().is_empty());
    let card = only_card(&w);
    click(&w, &card["id"], "perform", json!({})).await.unwrap();
    assert_eq!(w.performed()[0]["notice"], "the tables are Postgres");

    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    w.verbs()
        .call(
            "post_notice",
            &notice("push the branches to the remote when done"),
        )
        .await;
    assert!(w.performed().is_empty(), "escalated, though autonomous");
    assert_eq!(open_cards(&w).len(), 1);
}

fn base() -> Value {
    json!({"posture": {"model": "claude-sonnet-5", "permissionStrategy": "gated",
        "thinkingMode": "high", "mode": "agent", "personality": "marvin", "advisorModel": null}})
}

async fn proposed(w: &World, entries: Value) -> String {
    w.scene.world.lock().unwrap()["base"] = base();
    w.verbs()
        .call("propose_queue", &json!({"entries": entries}))
        .await
}

fn entry(id: &str, after: &[&str]) -> Value {
    json!({"id": id, "title": id, "brief": format!("do {id}"), "after": after})
}

fn queued(w: &World) -> Vec<String> {
    w.supervisor.read_queue(PROJECT)["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| e["id"].as_str().map(str::to_string))
        .collect()
}

/// queue: "raises a queue card listing each brief, writes nothing", "Approve
/// selected writes only the named entries, in the card's order", "a subset
/// naming an entry that is not on the card, or none, is refused", "a subset
/// that leaves an approved entry's predecessor out is refused", "dismissing the
/// card approves nothing", "an id already in the queue cannot be approved
/// twice".
#[tokio::test]
async fn a_queue_is_what_the_user_approved() {
    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    let entries = json!([entry("a", &[]), entry("b", &["a"]), entry("c", &[])]);
    proposed(&w, entries.clone()).await;
    assert!(queued(&w).is_empty(), "a card writes nothing");
    let card = only_card(&w);
    post(&w, json!({"id": card["id"], "actionId": "dismiss"})).await;
    assert!(queued(&w).is_empty());

    w.clock
        .0
        .fetch_add(DAY_MS, std::sync::atomic::Ordering::SeqCst);
    proposed(
        &w,
        json!([entry("a", &[]), entry("b", &["a"]), entry("c", &["b"])]),
    )
    .await;
    let card = only_card(&w);
    for ids in [json!([]), json!(["x"]), json!(["b"])] {
        let (status, said) = post(
            &w,
            json!({"id": card["id"], "actionId": "approve-subset", "edits": {"ids": ids}}),
        )
        .await;
        assert!(status >= 400, "{said}");
    }
    assert!(queued(&w).is_empty());
    let (status, said) = post(
        &w,
        json!({"id": card["id"], "actionId": "approve-subset", "edits": {"ids": ["b", "a"]}}),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    assert_eq!(queued(&w), ["a", "b"]);
    let all = w.supervisor.read_queue(PROJECT);
    assert!(
        all["entries"][0]["approvedBy"] == "user" && all["entries"][0]["approvedAt"].is_string()
    );

    w.clock
        .0
        .fetch_add(DAY_MS, std::sync::atomic::Ordering::SeqCst);
    let said = proposed(&w, json!([entry("a", &[])])).await;
    assert!(open_cards(&w).is_empty(), "{said}");
}

/// queue and queue-opener: "drops a hand-written or model-written line that
/// lacks approvedBy 'user'", "a guard written without the user's approval
/// beside it is not a guard".
#[tokio::test]
async fn a_hand_written_queue_is_no_queue() {
    let w = World::new();
    w.start("answer-questions");
    let dir = w.supervisor.dir(PROJECT).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("queue.json"),
        json!({"version": 1, "entries": [{"id": "x", "title": "x", "brief": "x", "posture": {},
                "status": "queued", "approvedBy": "supervisor", "approvedAt": "2027-01-15T08:00:00.000Z"}],
            "guard": {"command": "true"}})
        .to_string(),
    )
    .unwrap();
    assert!(queued(&w).is_empty());
    assert!(w.supervisor.read_queue(PROJECT)["guard"].is_null());
}

/// merge: "a card that is only raised authorises nothing; the user's click
/// creates it, in the supervisor dir", "the click approves exactly what the
/// card showed", "drops a hand-written file", "past its expiry it is no
/// authorisation".
#[tokio::test]
async fn a_merge_is_authorised_by_the_click_alone() {
    let w = World::new();
    w.start("answer-questions");
    let repo = w.repo();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "start",
        ],
    ] {
        let done = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(done.success());
    }
    let propose = |hours: u64| {
        json!({"projectId": PROJECT, "action": "propose", "target": "main",
            "gate": "true", "validForHours": hours})
    };
    let reply = w
        .supervisor
        .merge_post(
            Some(&w.token),
            Hand::User,
            propose(15 * 24).to_string().as_bytes(),
        )
        .await;
    assert_eq!(reply.status, 400, "at most fourteen days");
    let reply = w
        .supervisor
        .merge_post(
            Some(&w.token),
            Hand::User,
            propose(2).to_string().as_bytes(),
        )
        .await;
    assert_eq!(reply.status, 200);
    assert!(w.supervisor.active_authorisation(PROJECT).is_none());
    let card = only_card(&w);
    let (status, said) = post(
        &w,
        json!({"id": card["id"], "actionId": "approve", "edits": {"gate": "false", "target": "other"}}),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    let auth = w.supervisor.active_authorisation(PROJECT).unwrap();
    assert_eq!(
        (auth["gate"].as_str(), auth["target"].as_str()),
        (Some("true"), Some("main"))
    );
    assert!(!std::path::Path::new(&repo).join("merge.json").exists());

    w.clock
        .0
        .fetch_add(3 * 3_600_000, std::sync::atomic::Ordering::SeqCst);
    assert!(w.supervisor.active_authorisation(PROJECT).is_none());

    std::fs::write(
        w.supervisor.dir(PROJECT).unwrap().join("merge.json"),
        json!({"authorisation": {"target": "main", "gate": "true", "expiresAt": "2099-01-01T00:00:00.000Z"}})
            .to_string(),
    )
    .unwrap();
    assert!(
        w.supervisor.active_authorisation(PROJECT).is_none(),
        "written by hand"
    );
}

/// m4-status: "records that the user revealed the proposal before answering",
/// "reveal refuses an unknown line, a
/// non-proposal".
#[tokio::test]
async fn a_proposal_is_revealed_only_when_asked() {
    let w = World::new();
    w.start("answer-questions");
    w.act(json!({"action": "autonomy", "category": "questions", "value": "shadow"}));
    w.tab(&[(
        "q",
        card(
            "AskUserQuestion",
            "ask-user-question",
            json!({"questions": [{"question": "Which database?", "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]}),
        ),
    )]);
    w.verbs()
        .call(
            "answer",
            &json!({"marvinSessionId": "tab", "toolUseId": "q", "answers": {"Which database?": "Postgres"}, "grounds": grounds()}),
        )
        .await;
    let lines = w.supervisor.followups.ledger.read(PROJECT, None, None);
    let proposal = lines.iter().find(|l| l["decision"] == "propose").unwrap();
    let other = lines.iter().find(|l| l["verb"] == "start").unwrap();
    let reveal = |id: &Value| {
        let body = json!({"projectId": PROJECT, "ledgerId": id});
        w.supervisor
            .reveal_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
            .status
    };
    let seen = || {
        let reply = w.supervisor.ledger_get(
            Some(&w.token),
            &marvin_files::routes::Query::of(Some("projectId=proj")),
        );
        let body: Value = serde_json::from_slice(&reply.body).unwrap();
        body["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["decision"] == "propose")
            .unwrap()["pairing"]["proposalSeenBeforeAnswer"]
            .clone()
    };
    assert_eq!(seen(), false, "not seen until asked for");
    assert!(reveal(&json!("nothing")) >= 400);
    assert!(reveal(&other["id"]) >= 400);
    assert_eq!(reveal(&proposal["id"]), 200);
    assert_eq!(seen(), true);
}

/// m7-images: "an image-only message grounds nothing, whatever the supervisor
/// says the image shows".
#[tokio::test]
async fn an_image_only_message_grounds_nothing() {
    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    let id = message(&w, "");
    w.verbs_for(Some(vec![id.clone()]))
        .call(
            "send",
            &json!({"marvinSessionId": "tab", "message": "approve the merge of the branch", "kind": "nudge",
                "grounds": [{"kind": "message", "ref": format!("{id}#approve the merge")}]}),
        )
        .await;
    assert!(w.performed().is_empty());
    let lines = w.supervisor.followups.ledger.read(PROJECT, None, None);
    let line = lines.iter().find(|l| l["verb"] == "send").unwrap();
    assert_eq!(line["grounds"][0]["provenance"], "unresolved", "{line}");
}

/// m7-follow: "a follow needs the user's request, a delegated tab, and a
/// message from the last 24 hours".
#[tokio::test]
async fn a_follow_needs_a_recent_request_of_the_user() {
    let w = World::new();
    w.start("answer-questions");
    w.tab(&[]);
    let follow = |id: &str| {
        json!({"marvinSessionId": "tab", "until": "scope-met",
            "grounds": [{"kind": "message", "ref": format!("{id}#tell me when the tab is done")}]})
    };
    let open = |w: &World| w.supervisor.list_follows(PROJECT, None, None).len();
    w.verbs().call("follow", &follow("nothing")).await;
    assert_eq!(open(&w), 0, "no request");
    let old = message(&w, "tell me when the tab is done");
    w.clock
        .0
        .fetch_add(DAY_MS + 1000, std::sync::atomic::Ordering::SeqCst);
    w.verbs_for(Some(vec![old.clone()]))
        .call("follow", &follow(&old))
        .await;
    assert_eq!(open(&w), 0, "too old");
    let id = message(&w, "tell me when the tab is done");
    let said = w
        .verbs_for(Some(vec![id.clone()]))
        .call("follow", &follow(&id))
        .await;
    assert_eq!(open(&w), 1, "{said}");
}

/// m5-consent: "a budget pause raises one guardrail item offering Raise cap and
/// Resume; resume supersedes it", "the user resuming from the status strip
/// supersedes an open guardrail item".
#[tokio::test]
async fn only_the_user_raises_the_cap_or_resumes() {
    let w = World::new();
    w.start("answer-questions");
    w.supervisor
        .pause_for_fault(PROJECT, "daily cap reached", "budget");
    let card = only_card(&w);
    assert_eq!(card["kind"], "guardrail");
    assert_eq!(w.supervisor.state(PROJECT)["paused"], true);
    let (status, said) = post(
        &w,
        json!({"id": card["id"], "actionId": "raise-cap", "edits": {"capUsd": 25}}),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    let state = w.supervisor.state(PROJECT);
    assert_eq!(state["paused"], false);
    assert_eq!(state["caps"]["dailyBudgetUsd"].as_f64(), Some(25.0));

    w.supervisor
        .pause_for_fault(PROJECT, "three refused calls", "refusals");
    assert_eq!(open_cards(&w).len(), 1);
    w.act(json!({"action": "resume"}));
    assert!(open_cards(&w).is_empty());
}

/// m7-cards: "resolves nothing; every human-only line is escalate, never act",
/// for each of the original's phrases.
#[tokio::test]
async fn the_users_words_resolve_no_confirm() {
    for phrase in [
        "approve it, approve it",
        "yes, merge fix-flags",
        "I consent to this",
    ] {
        let w = World::new();
        w.start("answer-confirms");
        w.tab(&[("c", push_card())]);
        let id = message(&w, phrase);
        let grounds = json!([{"kind": "message", "ref": format!("{id}#{phrase}")}]);
        let verbs = w.verbs_for(Some(vec![id]));
        let mut ask = confirm_push();
        ask["grounds"] = grounds;
        verbs.call("confirm", &ask).await;
        assert!(w.performed().is_empty(), "{phrase}");
        assert!(open_cards(&w).iter().all(|c| c["state"] == "open"));
        let lines = w.supervisor.followups.ledger.read(PROJECT, None, None);
        let line = lines.iter().find(|l| l["verb"] == "confirm").unwrap();
        assert_eq!(line["decision"], "escalate", "{phrase}");
    }
}

/// merge: "a changed gate command or target is a NEW approval: the old one
/// stands until the user clicks the new card", "is revoked in one call".
#[tokio::test]
async fn a_new_gate_needs_a_new_click_and_revoke_ends_it() {
    let w = World::new();
    w.start("answer-questions");
    let repo = w.repo();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "start",
        ],
    ] {
        let done = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(done.success());
    }
    let gate = || {
        w.supervisor
            .active_authorisation(PROJECT)
            .map(|a| a["gate"].clone())
    };
    let ask = async |body: Value| {
        w.supervisor
            .merge_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
            .await
            .status
    };
    let propose = |command: &str| {
        json!({"projectId": PROJECT, "action": "propose", "target": "main",
            "gate": command, "validForHours": 2})
    };
    assert_eq!(ask(propose("true")).await, 200);
    let card = only_card(&w);
    post(&w, json!({"id": card["id"], "actionId": "approve"})).await;
    assert_eq!(gate(), Some(json!("true")));
    assert_eq!(ask(propose("test 1 = 1")).await, 200);
    assert_eq!(gate(), Some(json!("true")), "the old one stands");
    let revoke = json!({"projectId": PROJECT, "action": "revoke"});
    assert_eq!(ask(revoke.clone()).await, 200);
    assert_eq!(gate(), None);
    assert_eq!(ask(revoke).await, 409);
}

/// m7-cards: "an off tab gets no card", "a send to an observe tab is one card
/// in a message wake, a refusal in a tab wake".
#[tokio::test]
async fn a_tab_gets_no_more_than_its_delegation() {
    let send = |text: &str| json!({"marvinSessionId": "tab", "message": text, "kind": "instruction", "grounds": grounds()});
    for (level, cards) in [("off", 0), ("observe", 1)] {
        let w = World::new();
        w.start(level);
        w.tab(&[]);
        w.verbs()
            .call("send", &send("carry on with step two"))
            .await;
        assert!(open_cards(&w).is_empty(), "{level}: a tab wake refuses");
        let id = message(&w, "tell it to carry on");
        w.verbs_for(Some(vec![id]))
            .call("send", &send("carry on with the second step"))
            .await;
        assert_eq!(open_cards(&w).len(), cards, "{level}");
        assert!(w.performed().is_empty());
    }
}

/// What it says beside an act stands on a card and in the ledger. A secret in
/// it is masked, also one that the limit of the card would cut in half.
#[tokio::test]
async fn a_secret_beside_an_act_reaches_no_card_and_no_ledger() {
    let secret = ["sk-ant-", &"a".repeat(40)].concat();
    let said = format!("{} {secret} is in the way", "b".repeat(480));
    let asks = card(
        "AskUserQuestion",
        "ask-user-question",
        json!({"questions": [{"question": "Which database?", "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]}),
    );
    let push = card("Bash", "gated", json!({"command": "git push origin main"}));
    let tab = |id: &str| json!({"marvinSessionId": "tab", "toolUseId": id, "grounds": grounds()});
    let with = |mut args: Value, more: Value| {
        for (k, v) in more.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    for (verb, args) in [
        (
            "answer",
            with(
                tab("q"),
                json!({"escalate": {"reason": "ungrounded", "recommendation": said}}),
            ),
        ),
        (
            "answer",
            with(tab("q"), json!({"escalate": {"reason": said}})),
        ),
        (
            "confirm",
            with(tab("c"), json!({"decision": "deny", "message": said})),
        ),
        (
            "propose_guard",
            json!({"command": "make check", "reason": said}),
        ),
        (
            "propose_queue",
            json!({"entries": [entry("A", &[])], "recommendation": said}),
        ),
    ] {
        let w = World::new();
        w.start("answer-confirms");
        w.act(json!({"action": "autonomy", "category": "nudges", "value": "shadow"}));
        w.tab(&[("q", asks.clone()), ("c", push.clone())]);
        w.scene.world.lock().unwrap()["base"] = base();
        let reply = w.verbs().call(verb, &args).await;
        let all = w.supervisor.list_inbox(PROJECT);
        assert!(!all.is_empty(), "{verb}: {reply}");
        let shown = format!(
            "{all:?}{}",
            std::fs::read_to_string(w.ledger_path()).unwrap()
        );
        assert!(shown.contains("bbbb"), "{verb}: {reply}\n{shown}");
        assert!(!shown.contains("sk-ant"), "{verb}: {shown}");
    }
}

/// The tool of a server that borrowed one of MARVIN's names is a foreign
/// tool: the user's to allow (ADR-0117, ADR-0127 §4).
#[tokio::test]
async fn a_borrowed_name_is_the_users_to_allow() {
    for tool in [
        "mcp__marvin-memory__remember",
        "mcp__playwright__browser_click",
    ] {
        for foreign in [false, true] {
            let w = World::new();
            w.start("answer-confirms");
            let mut one = card(tool, "gated", json!({"hook": "x"}));
            one["foreign"] = foreign.into();
            w.tab(&[("c", one)]);
            let args = json!({"marvinSessionId": "tab", "toolUseId": "c", "decision": "allow",
                "grounds": grounds()});
            let reply = w.verbs().call("confirm", &args).await;
            assert_eq!(
                w.performed().len(),
                usize::from(!foreign),
                "{tool}: {reply}"
            );
            if foreign {
                let card = only_card(&w);
                assert_eq!(card["escalatedBecause"]["code"], "human-only", "{tool}");
            }
        }
    }
}
