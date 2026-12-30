//! One scene for each category of a mandate, and the user's hand that gives
//! one.

use std::sync::atomic::Ordering;

use marvin_base::js::iso;
use marvin_files::reply::Reply;
use marvin_turns::answer::Hand;
use serde_json::{Value, json};

use super::{EPOCH, PROJECT, World, card};

pub const HOUR: i64 = 3_600_000;
pub const DAY: i64 = 24 * HOUR;
pub const QUESTION: &str = "Which database?";

pub fn grounds() -> Value {
    json!([{"kind": "charter", "ref": "Postgres, not SQLite"}])
}

pub fn said(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}

/// On, every old autonomy category in shadow, `tab` delegated at the top.
pub fn ready() -> World {
    let w = World::new();
    w.supervisor.set_keyed(true);
    w.act(json!({"action": "start"}));
    w.act(json!({"action": "charter", "text": "Postgres, not SQLite."}));
    w.act(json!({"action": "delegate", "marvinSessionId": "tab", "level": "answer-confirms"}));
    w.tab(&[]);
    w
}

pub fn later(w: &World, ms: i64) {
    w.clock.0.fetch_add(ms, Ordering::SeqCst);
}

pub fn terms(category: &str, mode: &str) -> Value {
    let mut out = json!({"category": category, "mode": mode, "tabs": "watched", "perDay": 100,
        "expiresAt": iso(EPOCH + 30 * DAY)});
    if category == "confirms" {
        out["rules"] = json!(["gated"]);
    }
    out
}

pub fn post(w: &World, hand: Hand, mut body: Value) -> (u16, Value) {
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .mandates_post(Some(&w.token), hand, body.to_string().as_bytes());
    (reply.status, said(&reply))
}

pub fn propose(w: &World, hand: Hand, terms: &Value) -> (u16, Value) {
    let mut body = terms.clone();
    body["action"] = "propose".into();
    post(w, hand, body)
}

pub async fn click(w: &World, hand: Hand, item: &Value, action: &str) -> (u16, Value) {
    let body = json!({"projectId": PROJECT, "id": item, "actionId": action}).to_string();
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), hand, body.as_bytes())
        .await;
    (reply.status, said(&reply))
}

/// Asked for and clicked by the user.
pub async fn give(w: &World, terms: &Value) -> String {
    let (status, asked) = propose(w, Hand::User, terms);
    assert_eq!(status, 200, "{asked}");
    let (status, clicked) = click(w, Hand::User, &asked["itemId"], "approve").await;
    assert_eq!(status, 200, "{clicked}");
    let (m, why) = w.supervisor.mandates(PROJECT).pop().unwrap();
    assert_eq!(why, None);
    m.id
}

/// In shadow first, then on.
pub async fn on(w: &World, category: &str) -> String {
    give(w, &terms(category, "shadow")).await;
    give(w, &terms(category, "on")).await
}

pub fn edit_world(w: &World, f: impl FnOnce(&mut Value)) {
    f(&mut w.scene.world.lock().unwrap());
}

pub fn say(w: &World, text: &str) -> String {
    let body = json!({"projectId": PROJECT, "text": text}).to_string();
    let reply = w
        .supervisor
        .message_post(Some(&w.token), Hand::User, body.as_bytes());
    let reply = said(&reply);
    let id = reply["id"].as_str().or(reply["message"]["id"].as_str());
    id.unwrap_or_else(|| panic!("{reply}")).to_string()
}

pub fn edit_card() -> Value {
    card(
        "Edit",
        "gated",
        json!({"file_path": "src/a.ts", "old_string": "a", "new_string": "b"}),
    )
}

pub fn migration() -> Value {
    card(
        "Write",
        "supervisor-touched",
        json!({"file_path": "db/migrations/0002_note.sql",
            "content": "ALTER TABLE item ADD COLUMN note text;\n"}),
    )
}

/// `base` with the keys of `more`.
pub fn with(base: &Value, more: &Value) -> Value {
    let mut out = base.clone();
    for (k, v) in more.as_object().unwrap() {
        out[k] = v.clone();
    }
    out
}

/// The tab's plan, and what it said beside presenting it.
pub fn plan(w: &World, text: &str, more: &str) {
    let state = json!({"activePlanId": "p", "plans": [{"id": "p", "title": "Parser",
        "text": text, "steps": [{"id": "a", "content": "Write", "status": "pending"}]}]});
    edit_world(w, |world| {
        world["plans"] = json!({"tab": state.to_string()});
        world["lastMessage"] = json!({"tab": format!("Here it is.\n{text}\n{more}")});
    });
}

/// Sets the scene for one act of the category and says which verb asks for it.
pub fn scene(w: &World, category: &str) -> (&'static str, Value) {
    let tab = json!({"marvinSessionId": "tab", "grounds": grounds()});
    let finished = |tree: Value| {
        w.tab(&[]);
        edit_world(w, |world| {
            world["rows"][0]["turn"] = Value::Null;
            world["rows"][0]["worktree"] = tree;
            world["rows"][0]["plan"] = json!({"done": 2, "total": 2, "open": 0});
            world["scopeMetAt"] = json!({"tab": iso(EPOCH)});
        });
    };
    match category {
        "questions" => {
            let input = json!({"questions": [{"question": QUESTION,
                "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]});
            w.tab(&[("q", card("AskUserQuestion", "ask-user-question", input))]);
            let answers = json!({"toolUseId": "q", "answers": {QUESTION: "Postgres"}});
            ("answer", with(&tab, &answers))
        }
        "confirms" => {
            w.tab(&[("c", edit_card())]);
            let answer = json!({"toolUseId": "c", "decision": "allow"});
            ("confirm", with(&tab, &answer))
        }
        "migrations" => {
            w.tab(&[("m", migration())]);
            let answer = json!({"toolUseId": "m", "decision": "allow"});
            ("confirm", with(&tab, &answer))
        }
        "plans" => {
            w.tab(&[]);
            edit_world(w, |world| {
                world["rows"][0]["turn"] = Value::Null;
                world["rows"][0]["posture"]["mode"] = "plan".into();
            });
            plan(w, "1. Write the parser\n2. Write its tests", "");
            ("approve_plan", tab)
        }
        "accept" => {
            finished(
                json!({"slug": "x", "branch": "x", "base": "main", "commits": 2,
                "dirty": false}),
            );
            let review = json!({"verdict": "ready", "text": "Every step is done."});
            ("review_scope", with(&tab, &review))
        }
        "close" => {
            finished(
                json!({"slug": "x", "branch": "x", "base": "main", "commits": 0,
                "dirty": false, "mergedInto": "main"}),
            );
            ("close_session", with(&tab, &json!({"worktree": "keep"})))
        }
        "open" => {
            w.tab(&[]);
            edit_world(w, |world| {
                world["base"] = json!({"baseRef": "main", "baseSha": "0", "posture":
                    {"model": "claude-sonnet-5", "permissionStrategy": "gated",
                        "thinkingMode": "high"}});
            });
            let request = say(w, "Please open a tab for the parser");
            let quote = format!("{request}#open a tab for the parser");
            let args = json!({"requestId": request, "firstMessage": "Write the parser",
                "title": "Parser",
                "grounds": [{"kind": "message", "ref": quote}, grounds()[0]]});
            ("new_session", args)
        }
        "model" => {
            w.tab(&[]);
            let wanted = json!({"posture": {"model": "claude-opus-5"}});
            ("set_posture", with(&tab, &wanted))
        }
        other => panic!("no scene for {other}"),
    }
}

/// What asks the user about the acts themselves, not about a mandate.
pub fn cards(w: &World) -> usize {
    w.supervisor
        .open_inbox(PROJECT)
        .iter()
        .filter(|i| i["queue"]["kind"] != "mandate")
        .count()
}

pub fn ledger(w: &World) -> Vec<Value> {
    w.supervisor.followups.ledger.read(PROJECT, None, None)
}

/// What the window gets from `GET /mandates`.
pub fn view(w: &World) -> Value {
    let q = marvin_files::routes::Query::of(Some("projectId=proj"));
    said(&w.supervisor.mandates_get(Some(&w.token), &q))
}

pub fn stats(w: &World, category: &str) -> Value {
    let view = view(w);
    let all = view["categories"].as_array().unwrap();
    all.iter().find(|c| c["id"] == category).unwrap()["stats"].clone()
}
