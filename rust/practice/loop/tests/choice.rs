//! The choice of a project's working rules, over the route of the pane.

#![allow(clippy::unwrap_used)]

mod common;

use std::fs;

use common::*;
use marvin_practice_loop::actions::Approve;
use marvin_practice_loop::choice::{NO_REVIEW, REVIEW_GIVES_WAY};
use marvin_practice_loop::own::OwnRule;
use marvin_practice_loop::routes;
use serde_json::{Value, json};

const REVIEW: &str = "builtin:ship-review";

fn post(w: &World, mut body: Value) -> (u16, Value) {
    body["projectId"] = P.into();
    let reply = marvin_practice_loop::choice::post_set(&w.store, None, body.to_string().as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn working<'a>(view: &'a Value, id: &str) -> &'a Value {
    let all = view["working"].as_array().unwrap();
    all.iter().find(|w| w["id"] == id).unwrap()
}

fn view(w: &World) -> Value {
    w.store.view(P).unwrap()
}

/// The stored text of two rows ends with when the rule gives way. The pane
/// shows it without that, and saving what it shows edits nothing.
#[test]
fn the_text_of_a_rule_does_not_say_how_often_it_refuses() {
    let w = World::new();
    let shown = view(&w);
    let rows = shown["rules"].as_array().unwrap();
    assert_eq!(rows.len(), marvin_practice::BUILTIN_RULE_IDS.len());
    for row in rows {
        let (id, message) = (
            row["id"].as_str().unwrap(),
            row["message"].as_str().unwrap(),
        );
        assert!(!message.contains("efusals"), "{id}: {message}");
        let body = json!({"projectId": P, "id": id, "message": message}).to_string();
        let reply = routes::post_rules(&w.store, None, body.as_bytes());
        assert_eq!(reply.status, 200, "{id}");
        assert_eq!(w.store.rules.builtin(id).message, None, "{id}");
    }
}

#[test]
fn a_new_installation_is_asked_once() {
    let w = World::new();
    assert_eq!(view(&w)["ask"], true);
    assert_eq!(
        view(&w)["choice"],
        json!({"set": "own", "from": "table", "chosen": false})
    );
    let (status, out) = post(&w, json!({"set": "template", "default": true}));
    assert_eq!(status, 200, "{out}");
    assert_eq!(out["view"]["ask"], false);
    assert_eq!(out["view"]["choice"]["set"], "template");
    assert_eq!(out["view"]["defaultChoice"]["set"], "template");
}

#[test]
fn an_installation_with_sessions_is_not_asked() {
    let w = World::new();
    let dir = w.store.data.0.join("sessions/another");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("s.jsonl"), "").unwrap();
    assert_eq!(view(&w)["ask"], false);
    // A blank default is for new projects, not for that one.
    let (status, _) = post(
        &w,
        json!({"set": "blank", "default": true, "confirm": true}),
    );
    assert_eq!(status, 200);
    assert!(w.store.rules.gate("another", REVIEW).stops());
    assert!(w.store.rules.gate("later", REVIEW).off);
}

#[test]
fn the_end_of_the_review_is_said_and_confirmed() {
    let w = World::new();
    let (status, out) = post(&w, json!({"set": "blank", "dryRun": true}));
    assert_eq!(status, 200);
    assert_eq!(out["preview"]["warning"], NO_REVIEW);
    assert_eq!(out["preview"]["off"].as_array().unwrap().len(), 22);
    for body in [
        json!({"set": "blank"}),
        json!({"change": {"id": REVIEW, "on": false}}),
        json!({"change": {"id": REVIEW, "tier": "nudge"}}),
    ] {
        let (status, out) = post(&w, body);
        assert_eq!((status, &out["needsConfirm"]), (409, &json!(true)), "{out}");
        assert!(w.store.rules.gate(P, REVIEW).stops());
    }
    let (status, _) = post(&w, json!({"set": "blank", "confirm": true}));
    assert_eq!(status, 200);
    // A rule that ends nothing needs no second word.
    assert_eq!(post(&w, json!({"set": "own", "from": "template"})).0, 200);
    let (status, out) = post(
        &w,
        json!({"change": {"id": "builtin:scope-met", "on": false}}),
    );
    assert_eq!(status, 200, "{out}");
    assert_eq!(working(&out["view"], "builtin:scope-met")["on"], false);
    let (status, out) = post(
        &w,
        json!({"change": {"id": REVIEW, "on": false}, "confirm": true}),
    );
    assert_eq!(status, 200, "{out}");
}

/// "Stop twice" lets a sign-in change through at the third try: weaker than
/// built, and not the same as no review.
#[test]
fn a_review_that_gives_way_is_said_and_confirmed() {
    let w = World::new();
    assert_eq!(post(&w, json!({"set": "own", "from": "template"})).0, 200);
    let twice = json!({"id": REVIEW, "brake": "twice"});
    let (status, out) = post(&w, json!({"change": twice, "dryRun": true}));
    assert_eq!((status, &out["warning"]), (200, &json!(REVIEW_GIVES_WAY)));
    let (status, out) = post(&w, json!({"change": twice}));
    assert_eq!((status, &out["error"]), (409, &json!(REVIEW_GIVES_WAY)));
    assert!(w.store.rules.gate(P, REVIEW).always());
    assert_eq!(post(&w, json!({"change": twice, "confirm": true})).0, 200);
    // Nothing gets weaker by saying it again, by another text, or by going back.
    let message = json!({"id": REVIEW, "message": "Ask for a review."});
    for change in [twice, message] {
        assert_eq!(post(&w, json!({"change": change})).0, 200);
    }
    // Off is weaker still, and has its own sentence.
    let (status, out) = post(&w, json!({"change": {"id": REVIEW, "on": false}}));
    assert_eq!((status, &out["error"]), (409, &json!(NO_REVIEW)));

    // The template holds again; the way back to this list is weaker.
    assert_eq!(post(&w, json!({"set": "template"})).0, 200);
    let (_, out) = post(&w, json!({"set": "own", "dryRun": true}));
    assert_eq!(out["preview"]["warning"], REVIEW_GIVES_WAY);
    assert_eq!(out["preview"]["endsReview"], true);
    let (status, out) = post(&w, json!({"set": "own"}));
    assert_eq!((status, &out["error"]), (409, &json!(REVIEW_GIVES_WAY)));
    assert_eq!(post(&w, json!({"set": "own", "confirm": true})).0, 200);
    let gate = w.store.rules.gate(P, REVIEW);
    assert_eq!(gate.brake.as_deref(), Some("twice"));
    // Stricter needs no second word.
    for brake in ["always", ""] {
        let change = json!({"change": {"id": REVIEW, "brake": brake}});
        assert_eq!(post(&w, change).0, 200, "{brake}");
    }
}

/// The row of the rule table is the same rule by another way in.
#[test]
fn the_row_of_the_review_asks_the_same_question() {
    let w = World::new();
    view(&w);
    let rule = |body: &Value| {
        let mut body = body.clone();
        body["projectId"] = P.into();
        body["id"] = body.get("id").cloned().unwrap_or(REVIEW.into());
        let reply = routes::post_rules(&w.store, None, body.to_string().as_bytes());
        let out: Value = serde_json::from_slice(&reply.body).unwrap();
        (reply.status, out)
    };
    for weaker in [
        json!({"status": "retired"}),
        json!({"tier": "nudge"}),
        json!({"tier": "prompt"}),
    ] {
        let (status, out) = rule(&weaker);
        assert_eq!((status, &out["needsConfirm"]), (409, &json!(true)), "{out}");
        assert_eq!(out["error"], NO_REVIEW);
        assert!(w.store.rules.builtin(REVIEW).always(), "{weaker}");
    }
    // Another text, the same state and another rule end no review.
    for free in [
        json!({"message": "Ask for a review."}),
        json!({"tier": "deny", "status": "active"}),
        json!({"id": "builtin:graphify-first", "status": "retired"}),
    ] {
        assert_eq!(rule(&free).0, 200, "{free}");
    }
    let yes = json!({"status": "retired", "confirm": true});
    assert_eq!(rule(&yes).0, 200);
    assert!(w.store.rules.builtin(REVIEW).off);
    // Weaker than off is nothing, and back on needs no second word.
    assert_eq!(rule(&json!({"tier": "nudge"})).0, 200);
    assert_eq!(rule(&json!({"tier": "deny", "status": "active"})).0, 200);
}

/// A choice that means nothing is MARVIN's rules, and the pane says so.
#[test]
fn the_pane_says_that_a_choice_cannot_be_used() {
    let w = World::new();
    assert_eq!(view(&w)["setsDamaged"], false);
    let file = w.store.data.0.join("practice/sets.json");
    let sets = json!({"projects": {P: {"set": "templat"}},
        "default": {"set": "blank", "from": "template"}});
    fs::write(file, sets.to_string()).unwrap();
    let shown = view(&w);
    assert_eq!(shown["setsDamaged"], true);
    assert_eq!(shown["choice"]["set"], "template");
    assert_eq!(shown["ask"], false);
    assert_eq!(working(&shown, REVIEW)["on"], true);
}

#[test]
fn the_list_says_how_each_rule_works() {
    let w = World::new();
    let shown = view(&w);
    let all = shown["working"].as_array().unwrap();
    assert_eq!(all.len(), 22);
    for rule in all {
        assert!(rule["say"].is_string(), "{rule}");
        assert_eq!(rule["on"], true);
        assert_eq!(rule["tier"], rule["builtTier"]);
    }
    w.store
        .rules
        .note(P, "builtin:scope-met", marvin_practice::Note::Fired);
    w.store.rules.note(P, REVIEW, marvin_practice::Note::Bypass);
    let shown = view(&w);
    assert_eq!(working(&shown, "builtin:scope-met")["fired"], 1.0);
    assert_eq!(working(&shown, REVIEW)["bypasses"], 1.0);
    // What happened in another project is not told here.
    w.store
        .rules
        .note("another", REVIEW, marvin_practice::Note::Bypass);
    assert_eq!(working(&view(&w), REVIEW)["bypasses"], 1.0);
    // The brake: only where the way out can be seen.
    let always = |id: &str| post(&w, json!({"change": {"id": id, "brake": "always"}})).0;
    assert_eq!(always("builtin:graphify-first"), 200);
    assert_eq!(working(&shown, "builtin:graphify-first")["brake"], "always");
    assert!(working(&shown, "builtin:scope-met")["brake"].is_null());
    assert_eq!(always("builtin:scope-met"), 409);
}

#[test]
fn own_rules_need_the_own_list() {
    let w = World::new();
    assert_eq!(post(&w, json!({"set": "template"})).0, 200);
    let rule = OwnRule {
        text: "Never edit generated files".into(),
        when: json!({"on": "edit", "paths": ["gen/**"]}),
        check: Value::Null,
        ..OwnRule::default()
    };
    let refused = format!("{:?}", w.store.create_own_rule(P, &rule));
    assert!(refused.contains("your own rules"), "{refused}");
    let refused = format!(
        "{:?}",
        w.store.approve(P, "ship.unreviewed", &Approve::default())
    );
    assert!(!refused.starts_with("Ok"), "{refused}");
    let body = json!({"projectId": P, "create": {"skills": ["pr-review"]}});
    let reply = routes::post_rules(&w.store, None, body.to_string().as_bytes());
    assert_eq!(reply.status, 400);
}

/// A count that cannot rise is not shown as "never".
#[test]
fn a_rule_says_whether_it_is_counted_and_since_when() {
    let w = World::new();
    let shown = view(&w);
    let uncounted: Vec<&str> = shown["working"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["counted"] == false)
        .map(|r| r["id"].as_str().unwrap().trim_start_matches("builtin:"))
        .collect();
    assert_eq!(
        uncounted,
        [
            "prose-question",
            "command-retry",
            "plan-first",
            "decisions",
            "skill-moments",
            "simple-code",
            "wording",
            "project-upkeep",
        ]
    );
    assert!(working(&shown, REVIEW)["since"].is_null());
    let before = marvin_base::js::now_iso();
    w.store.rules.note(P, REVIEW, marvin_practice::Note::Fired);
    let since = working(&view(&w), REVIEW)["since"].clone();
    assert!(since.as_str().unwrap() >= before.as_str());
}

/// What a rule would have watched is no failure when the rule is off.
#[test]
fn a_finding_about_a_rule_that_is_off_is_not_shown() {
    let w = World::new();
    let finding = |id: &str| {
        json!({"id": id, "kind": id, "polarity": "failure", "state": "proposed",
            "sessions": {}, "distinctSessions": 4, "costTotal": 4, "value": 4})
    };
    let ledger = json!({"version": 1, "projectId": P, "watermarks": {}, "runs": [],
        "findings": {"scope.met.missing": finding("scope.met.missing"),
                     "error.repeated": finding("error.repeated")}});
    let path = w.store.ledger_path(P).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, ledger.to_string()).unwrap();
    let ids = |v: &Value| -> Vec<String> {
        let all = v["findings"].as_array().unwrap();
        all.iter()
            .map(|f| f["id"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(ids(&view(&w)).len(), 2);
    let (_, out) = post(
        &w,
        json!({"change": {"id": "builtin:scope-met", "on": false}}),
    );
    assert_eq!(ids(&out["view"]), ["error.repeated"]);
    assert_eq!(out["view"]["offFindings"], 1);
}

/// The row of a rule says what holds in place of a level it does not have, and
/// the level itself is refused by both ways in.
#[test]
fn a_level_without_effect_is_neither_offered_nor_silent() {
    let go = "builtin:go-ahead";
    let w = World::new();
    let shown = view(&w);
    assert_eq!(working(&shown, go)["levels"], json!(["deny", "prompt"]));
    assert_eq!(
        working(&shown, REVIEW)["levels"],
        json!(["deny", "nudge", "prompt"])
    );
    assert!(working(&shown, go)["note"].is_null());
    let (status, out) = post(&w, json!({"change": {"id": go, "tier": "nudge"}}));
    assert_eq!(status, 409);
    assert!(out["error"].as_str().unwrap().contains("reach nobody"));
    let patch = |id: &str, tier: &str| {
        let body = json!({"projectId": P, "id": id, "tier": tier});
        routes::post_rules(&w.store, None, body.to_string().as_bytes()).status
    };
    assert_eq!(patch(go, "nudge"), 409);
    assert_eq!(patch("builtin:none-such", "deny"), 404);

    let set = |accepted: &str| {
        w.store
            .rules
            .update(|rows| {
                let row = rows.iter_mut().find(|r| r["id"] == go).unwrap();
                row["tier"] = "nudge".into();
                row["createdAt"] = "2026-09-01T10:00:00.000Z".into();
                row["acceptedAt"] = accepted.into();
                ((), true)
            })
            .unwrap();
    };
    set("2026-09-01T10:00:00.000Z");
    let row = working(&view(&w), go).clone();
    assert_eq!((&row["tier"], &row["note"]), (&json!("deny"), &Value::Null));
    set("2026-09-02T10:00:00.000Z");
    let row = working(&view(&w), go).clone();
    assert_eq!(row["tier"], "deny");
    assert_eq!(
        row["note"],
        "“Remind” isn't available for this rule. It stops once per turn. You can switch it off."
    );
    // Another text for the row does not touch its level, and is taken.
    let body = json!({"projectId": P, "id": go, "tier": "nudge", "message": "Go on."});
    let reply = routes::post_rules(&w.store, None, body.to_string().as_bytes());
    assert_eq!(reply.status, 200);
    // A rule that is off does nothing to tell of.
    assert_eq!(post(&w, json!({"change": {"id": go, "on": false}})).0, 200);
    assert!(working(&view(&w), go)["note"].is_null());
}
