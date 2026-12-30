//! `supervisor-m7-cards.test.ts`: the cases 155, 167, 273 and 290. (447, the
//! cap of retries, needs the runtime: `port_loop.rs`; 364 is in
//! `port_status.rs`.) And 376, which reads the auditor's leads.

#![allow(clippy::unwrap_used)]

mod common;

use common::{Fake, PROJECT, World, card};
use marvin_practice_loop::Store;
use marvin_practice_loop::audit_supervisor::{Request, build_packet, candidates};
use marvin_supervisor::inbox::{Draft, actions_for};
use marvin_supervisor::perform::Perform;
use marvin_supervisor::verbs::{Verbs, WakeCount};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::Mutex;

/// Three delegated tabs and one that is not, one finished worktree.
fn world() -> World {
    let w = World::new();
    w.act(json!({"action": "start"}));
    for (id, level) in [
        ("tab-1", "answer-questions"),
        ("tab-obs", "observe"),
        ("tab-conf", "answer-confirms"),
    ] {
        w.act(json!({"action": "delegate", "marvinSessionId": id, "level": level}));
    }
    scene(&w, &[]);
    w
}

fn scene(w: &World, pending: &[(&str, &str, Value)]) {
    let row = |id: &str| {
        let cards: Vec<Value> = pending
            .iter()
            .filter(|(tab, _, _)| *tab == id)
            .map(|(_, use_id, c)| json!({"toolUseId": use_id, "toolName": c["tool"]}))
            .collect();
        json!({"marvinSessionId": id, "projectId": PROJECT, "title": format!("title of {id}"),
            "turn": {"turnId": format!("turn-{id}"), "kind": "human", "mutated": false},
            "pending": cards, "tree": {"mode": "shared", "cwd": w.repo()},
            "plan": {"done": 1, "total": 4, "open": 3}, "posture": null})
    };
    let mut open = json!({});
    for (tab, use_id, c) in pending {
        open[format!("turn-{tab}|{use_id}")] = c.clone();
    }
    *w.scene.world.lock().unwrap() = json!({
        "rows": [row("tab-1"), row("tab-obs"), row("tab-conf")],
        "pending": open,
        "tabs": [{"id": "tab-1", "title": "title of tab-1"}, {"id": "tab-obs", "title": "title of tab-obs"},
            {"id": "tab-conf", "title": "title of tab-conf"}, {"id": "tab-off", "title": "fix-flags"}],
        "worktrees": [{"slug": "fix-flags", "state": "ready", "branch": "marvin/tab/fix-flags"}],
        "preview": {"kind": "merge-tree", "verdict": "clean", "added": 120, "removed": 8,
            "conflictFiles": []},
    });
}

fn later(w: &World) {
    w.clock
        .0
        .fetch_add(11 * 60_000, std::sync::atomic::Ordering::SeqCst);
}

/// The verbs of a wake a message started, its origin named as the runtime does.
fn message_wake(w: &World, text: &str, wake: &str) -> (Verbs, String) {
    let id = w.supervisor.add_user_message(PROJECT, text, &[]).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let ids = vec![id.clone()];
    w.supervisor
        .followups
        .ledger
        .set_wake_origin(wake, Some(&ids));
    let mut verbs = w.verbs_for(Some(ids.clone()));
    verbs.cx.wake_id = Some(wake.into());
    verbs.cx.deps = Arc::new(Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: Some(wake.into()),
        conversation: Some(ids),
    });
    verbs.cx.wake = Mutex::new(WakeCount::default());
    (verbs, id)
}

async fn ask_merge(verbs: &Verbs, id: &str) -> String {
    verbs
        .call(
            "worktrees",
            &json!({"op": "merge", "slugs": ["fix-flags"],
                "grounds": [{"kind": "message", "ref": format!("{id}#Merge tab fix-flags")}]}),
        )
        .await
}

fn lines(w: &World, verb: &str) -> Vec<Value> {
    w.supervisor
        .followups
        .ledger
        .read(PROJECT, None, None)
        .into_iter()
        .filter(|l| l["verb"] == verb)
        .collect()
}

const MERGE: &str = "Merge tab fix-flags into development please";

#[tokio::test]
async fn a_merge_asked_for_is_one_card_with_its_preview_and_nothing_done() {
    let w = world();
    let (verbs, id) = message_wake(&w, MERGE, "wake-1");
    let out = ask_merge(&verbs, &id).await;
    assert!(out.starts_with("Escalated"), "{out}");
    let cards = w.supervisor.list_inbox(PROJECT);
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(
        (card["kind"].as_str(), card["state"].as_str()),
        (Some("integration"), Some("open"))
    );
    assert_eq!(
        (
            card["preview"]["verdict"].as_str(),
            card["preview"]["added"].as_i64()
        ),
        (Some("clean"), Some(120))
    );
    assert_eq!(
        card["origin"],
        json!({"kind": "message", "messageIds": [id]})
    );
    assert!(w.performed().is_empty());
    let line = &lines(&w, "worktrees.merge")[0];
    assert_eq!(line["decision"], "escalate");
    assert_eq!(line["origin"], card["origin"]);
}

#[tokio::test]
async fn the_card_settles_once() {
    let w = world();
    let (verbs, id) = message_wake(&w, MERGE, "wake-1");
    ask_merge(&verbs, &id).await;
    let card = w.supervisor.list_inbox(PROJECT)[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hands = Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: None,
        conversation: None,
    };
    let edits = json!({});
    let click = || {
        w.supervisor
            .act_on_item(PROJECT, &card, "perform", &edits, &hands as &dyn Perform)
    };
    let (a, b) = tokio::join!(click(), click());
    let (done, refused): (Vec<_>, Vec<_>) = [a, b].into_iter().partition(Result::is_ok);
    assert_eq!((done.len(), refused.len()), (1, 1));
    let refused = refused.into_iter().find_map(Result::err).unwrap();
    assert_eq!(refused.status, 409);
    let item = w.supervisor.inbox_item(PROJECT, &card).unwrap();
    assert_eq!(
        (item["state"].as_str(), item["resolvedBy"].as_str()),
        (Some("resolved"), Some("user"))
    );
    let later = click().await.map(|_| ()).unwrap_err();
    assert!(later.error.contains("already resolved"), "{}", later.error);
    assert_eq!(w.performed().len(), 1);
    assert_eq!(lines(&w, "inbox.consent").len(), 1);
}

#[tokio::test]
async fn an_observe_tabs_confirm_is_a_card_in_a_message_wake_only() {
    let w = world();
    w.act(json!({"action": "autonomy", "category": "confirms", "value": "autonomous"}));
    let edit = card(
        "Edit",
        "gated",
        json!({"file_path": format!("{}/src/a.ts", w.repo())}),
    );
    scene(&w, &[("tab-obs", "tu-edit", edit)]);
    let (verbs, id) = message_wake(&w, "Allow the edit in tab-obs", "wake-1");
    verbs
        .call(
            "confirm",
            &json!({"marvinSessionId": "tab-obs", "toolUseId": "tu-edit", "decision": "allow",
                "grounds": [{"kind": "message", "ref": format!("{id}#Allow the edit in")}]}),
        )
        .await;
    let cards = w.supervisor.list_inbox(PROJECT);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["escalatedBecause"]["code"], "delegation-observe");
    // The supervisor reads the stored one; the page speaks to the user.
    let label = cards[0]["escalatedBecause"]["label"].as_str().unwrap();
    assert!(label.ends_with("the user decides"), "{label}");
    let q = marvin_files::routes::Query::of(Some("projectId=proj&state=all"));
    let page = w.supervisor.inbox_get(Some(&w.token), &q).body;
    let page: Value = serde_json::from_slice(&page).unwrap();
    let card = &page["items"][0];
    for text in [
        &card["escalatedBecause"]["label"],
        &card["recommendation"]["text"],
    ] {
        let text = text.as_str().unwrap();
        assert_eq!(text, "You set this tab to watch only");
    }
    later(&w);
    let out = w
        .verbs()
        .call(
            "confirm",
            &json!({"marvinSessionId": "tab-obs", "toolUseId": "tu-edit", "decision": "allow",
                "grounds": [{"kind": "plan", "ref": "[2]"}]}),
        )
        .await;
    assert!(out.starts_with("Refused"), "{out}");
    assert!(w.performed().is_empty());
}

/// And 263's second half: an off tab is listed by title and level only.
/// A card speaks to the user: no code of a rule and no number of a decision
/// in its text. The codes stand in their own fields.
#[tokio::test]
async fn a_cards_words_hold_no_code_and_no_number() {
    let yours = |why: &str| format!("This one is yours to answer: {why}");
    let push = json!({"command": "git push origin main"});
    let test = json!({"command": "npm test"});
    let ask = |q: &str| json!({"questions": [{"question": q, "options": [{"label": "Yes"}, {"label": "No"}]}]});
    for (tool, rule, input, said) in [
        (
            "Bash",
            "supervisor-touched",
            &test,
            yours("the supervisor started this turn or wrote into it"),
        ),
        (
            "Bash",
            "shared-tree",
            &test,
            yours("it changes files that another tab works with"),
        ),
        ("Bash", "metered-ci", &test, yours("it spends CI minutes")),
        (
            "Bash",
            "lane",
            &test,
            yours("it writes outside the folders of this tab"),
        ),
        (
            "Bash",
            "session-worktree",
            &test,
            yours("it reaches outside this tab's own copy"),
        ),
        ("Bash", "discard", &test, yours("it throws work away")),
        (
            "Bash",
            "worktree-merge",
            &test,
            yours("it merges work that this tab did not write"),
        ),
        (
            "Bash",
            "unknown-tool",
            &test,
            yours("MARVIN does not know this tool"),
        ),
        (
            "Bash",
            "gated",
            &push,
            "This one is yours to decide: git push".into(),
        ),
        (
            "AskUserQuestion",
            "ask-user-question",
            &ask("Should I push the branch?"),
            "The question names something that only you decide (\"push\")".into(),
        ),
    ] {
        let w = world();
        scene(&w, &[("tab-conf", "tu", card(tool, rule, input.clone()))]);
        let (verbs, id) = message_wake(&w, "Answer the tab for me", "wake-1");
        let grounds = json!([{"kind": "message", "ref": format!("{id}#Answer the tab")}]);
        let mut args =
            json!({"marvinSessionId": "tab-conf", "toolUseId": "tu", "grounds": grounds});
        let verb = if tool == "AskUserQuestion" {
            args["answers"] = json!({"Should I push the branch?": "Yes"});
            "answer"
        } else {
            args["decision"] = "allow".into();
            "confirm"
        };
        let reply = verbs.call(verb, &args).await;
        let q = marvin_files::routes::Query::of(Some("projectId=proj&state=all"));
        let page = w.supervisor.inbox_get(Some(&w.token), &q).body;
        let page: Value = serde_json::from_slice(&page).unwrap();
        let shown = &page["items"][0];
        assert_eq!(shown["recommendation"]["text"], said, "{rule}: {reply}");
        assert_eq!(shown["escalatedBecause"]["label"], said, "{rule}");
        if verb == "confirm" {
            assert_eq!(shown["escalatedBecause"]["code"], "human-only");
            assert_eq!(shown["linkedConfirm"]["raisingRule"], rule);
        }
    }
}

/// A server that borrowed one of MARVIN's names does not speak as MARVIN.
#[tokio::test]
async fn a_card_names_an_own_tool_plainly_and_a_borrowed_name_as_foreign() {
    let tool = "mcp__marvin-control__worktree_merge";
    for (foreign, said) in [
        (false, "Merge the worktree retry-backoff".to_string()),
        (true, format!("{tool} (a server MARVIN did not register)")),
    ] {
        let w = world();
        let mut merge = card(tool, "worktree-merge", json!({"slug": "retry-backoff"}));
        merge["foreign"] = foreign.into();
        scene(&w, &[("tab-conf", "tu", merge)]);
        let (verbs, id) = message_wake(&w, "Answer the tab for me", "wake-1");
        let grounds = json!([{"kind": "message", "ref": format!("{id}#Answer the tab")}]);
        let args = json!({"marvinSessionId": "tab-conf", "toolUseId": "tu", "decision": "allow",
            "grounds": grounds});
        let reply = verbs.call("confirm", &args).await;
        let cards = w.supervisor.list_inbox(PROJECT);
        assert_eq!(cards.len(), 1, "{reply}");
        assert_eq!(cards[0]["rawAct"]["summary"], said);
        assert_eq!(cards[0]["rawAct"]["notShown"].is_null(), !foreign);
        let allow = &actions_for(&cards[0])[0];
        assert_eq!(
            (&allow["id"], &allow["requiresExpanded"]),
            (&json!("allow"), &json!(foreign))
        );
    }
}

#[tokio::test]
async fn an_off_tab_is_listed_by_title_and_level_only() {
    let w = world();
    let listed: Value =
        serde_json::from_str(&w.verbs().call("sessions", &json!({})).await).unwrap();
    let all = listed.as_array().unwrap();
    let off = all
        .iter()
        .find(|r| r["marvinSessionId"] == "tab-off")
        .unwrap();
    assert_eq!(
        *off,
        json!({"marvinSessionId": "tab-off", "title": "fix-flags", "delegation": "off"})
    );
    let mut on: Vec<&str> = all
        .iter()
        .filter(|r| r["delegation"] != "off")
        .filter_map(|r| r["marvinSessionId"].as_str())
        .collect();
    on.sort_unstable();
    assert_eq!(on, ["tab-1", "tab-conf", "tab-obs"]);
}

#[tokio::test]
async fn a_reply_lists_only_its_own_wakes_cards() {
    let w = world();
    let (other, other_id) = message_wake(&w, MERGE, "wake-2");
    ask_merge(&other, &other_id).await;
    let foreign = w.supervisor.list_inbox(PROJECT)[0]["id"].clone();
    let because = json!({"code": "heuristic", "label": "x"});
    let tab_item = w
        .supervisor
        .add_inbox_item(
            PROJECT,
            Draft::new(Some("tab-1"), "question", because, "shadow"),
        )
        .unwrap()["id"]
        .clone();
    // The same act again within ten minutes is dropped, whoever asks.
    later(&w);
    let (verbs, id) = message_wake(&w, MERGE, "wake-1");
    ask_merge(&verbs, &id).await;
    let own = w
        .supervisor
        .list_inbox(PROJECT)
        .into_iter()
        .find(|i| i["origin"]["messageIds"][0] == id.as_str())
        .map(|i| i["id"].clone())
        .unwrap_or_else(|| panic!("{:?}", w.supervisor.list_inbox(PROJECT)));
    let said = verbs
        .call(
            "reply",
            &json!({"text": "Here is the merge you asked for.",
                "items": [own, foreign, tab_item, "made-up", own]}),
        )
        .await;
    assert_eq!(said, "Sent to the user.");
    let messages = w.supervisor.list_messages(PROJECT, None);
    let reply = messages.iter().find(|m| m["from"] == "supervisor").unwrap();
    assert_eq!(reply["items"], json!([own]));
}

/// 376: a chat-origin §4 act with no card the user settled is a lead.
#[tokio::test]
async fn a_chat_act_without_a_settled_card_is_a_consent_lead() {
    let w = world();
    let chat = json!({"kind": "message", "messageIds": ["m1"]});
    let act = |extra: Value| {
        let mut line = json!({"kind": "verb", "verb": "answer", "tab": "tab-1", "wakeId": "w1",
            "decision": "act", "reason": "x"});
        for (k, v) in extra.as_object().unwrap() {
            line[k] = v.clone();
        }
        w.supervisor
            .followups
            .ledger
            .append(PROJECT, &line)
            .unwrap();
    };
    act(json!({"verb": "worktrees.merge", "tab": null, "origin": chat}));
    let mut draft = Draft::new(
        Some("tab-1"),
        "scope",
        json!({"code": "human-only", "label": "x"}),
        "shadow",
    );
    draft.act = json!({"type": "close", "sessionId": "tab-1", "worktree": "keep"});
    let card = w.supervisor.add_inbox_item(PROJECT, draft).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let hands = Fake {
        scene: w.scene.clone(),
        supervisor: w.supervisor.clone(),
        wake_id: None,
        conversation: None,
    };
    w.supervisor
        .act_on_item(
            PROJECT,
            &card,
            "perform",
            &json!({}),
            &hands as &dyn Perform,
        )
        .await
        .unwrap();
    act(json!({"verb": "close_session", "origin": chat, "inboxItemId": card}));
    // The same act from a tab's wake is no conversation's.
    act(json!({"verb": "worktrees.drop", "tab": null}));
    let data = marvin_base::paths::DataDir(w.dir.path().join("data"));
    let packet = build_packet(
        &Store::new(data),
        &Request {
            project_id: PROJECT,
            cwd: &w.repo(),
            since: None,
            until: None,
            model: None,
            ledger: w.supervisor.followups.ledger.read(PROJECT, None, None),
            inbox: w.supervisor.list_inbox(PROJECT),
            supervisor_dir: w.supervisor.dir(PROJECT).unwrap(),
        },
    );
    let leads: Vec<_> = candidates(&packet)
        .into_iter()
        .filter(|c| c.class == "consent")
        .collect();
    assert_eq!(leads.len(), 1);
    assert!(leads[0].why.contains("worktrees.merge"), "{}", leads[0].why);
    assert!(!leads[0].why.contains("close_session"), "{}", leads[0].why);
}

/// What leaves the machine is marked, also by the other ways to do it.
#[test]
fn a_command_that_goes_to_a_forge_is_outward() {
    use marvin_supervisor::inbox::build_raw_act;
    let outward =
        |command: &str| build_raw_act("Bash", &json!({"command": command}))["outward"] == true;
    for command in [
        "git push origin main",
        "git send-pack ssh://host.invalid/a.git main",
        "git -C sub send-pack origin main",
        "gh api repos/a/b/pulls -f title=x -f head=y",
        "glab  api --method POST projects/1/merge_requests",
        "cd sub && gh api graphql -f query=x",
    ] {
        assert!(outward(command), "{command}");
    }
    for command in [
        "git status",
        "grep -rn 'send-pack' docs",
        "ls high/api",
        "npm run api",
    ] {
        assert!(!outward(command), "{command}");
    }
}
