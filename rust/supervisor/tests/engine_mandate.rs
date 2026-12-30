//! The second lock of ADR-0151 on a real engine: whatever a verb decided, an
//! act under a mandate is read again where it takes effect, and what the tab,
//! its records and the user then see says whose act it was.
//!
//! Needs `cargo build -p marvin-claude --bin fake-claude`.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::sync::atomic::Ordering;

use engine_world::*;
use marvin_files::routes::Query;
use marvin_followups::clock::Clock;
use marvin_sessions::posture::{Actor, validate_posture_patch};
use marvin_supervisor::perform::{Act, NewTab, Performed, Under};
use marvin_turns::answer::Hand;
use serde_json::{Map, Value, json};

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

fn now(w: &World) -> i64 {
    w.ahead.now_ms()
}

fn terms(w: &World, category: &str, mode: &str) -> Value {
    let mut out = json!({"category": category, "mode": mode, "tabs": "watched", "perDay": 50,
        "expiresAt": marvin_base::js::iso(now(w) + DAY)});
    if category == "confirms" {
        out["rules"] = json!(["gated"]);
    }
    out
}

fn post(w: &World, mut body: Value) -> Value {
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .mandates_post(Some(&w.token), Hand::User, body.to_string().as_bytes());
    let said: Value = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(reply.status, 200, "{said}");
    said
}

async fn click(w: &World, item: &Value) {
    let body = json!({"projectId": PROJECT, "id": item, "actionId": "approve"});
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::User, body.to_string().as_bytes())
        .await;
    assert_eq!(reply.status, 200, "{}", w.dump());
}

async fn give(w: &World, category: &str, mode: &str) -> String {
    given(w, &terms(w, category, mode)).await
}

async fn given(w: &World, terms: &Value) -> String {
    let mut body = terms.clone();
    body["action"] = "propose".into();
    let asked = post(w, body);
    click(w, &asked["itemId"]).await;
    w.supervisor.mandates(PROJECT).pop().unwrap().0.id
}

async fn on(w: &World, category: &str) -> String {
    give(w, category, "shadow").await;
    give(w, category, "on").await
}

fn withdraw(w: &World, id: &str) {
    post(w, json!({"action": "withdraw", "id": id}));
}

fn under(id: &str) -> Under {
    Under {
        mandate: id.into(),
        ledger_id: "L-1".into(),
        grounds: vec![json!({"kind": "charter", "ref": "x", "provenance": "strong"})],
    }
}

/// Past the verb and its check.
async fn perform(w: &World, act: Act, id: &str) -> Performed {
    w.verbs().cx.deps.perform(act, under(id)).await
}

async fn refused(w: &World, act: Act, id: &str, what: &str) {
    let failed = match perform(w, act, id).await {
        Ok(_) => panic!("{what} was carried out\n{}", w.dump()),
        Err(failed) => failed,
    };
    assert_eq!(
        failed.code.as_deref(),
        Some("mandate"),
        "{what}: {}",
        failed.error
    );
}

fn supervised(w: &World, strategy: &str) {
    w.tab("tab", strategy);
    w.begun("tab");
    w.start_supervisor(json!({"charter": "Postgres, not SQLite",
        "delegations": [{"sessionId": "tab", "level": "answer-confirms"}]}));
}

/// The card a tab waits with.
fn card(w: &World) -> Option<(String, String)> {
    w.engine.turns.live_in(PROJECT).into_iter().find_map(|t| {
        let open = w.engine.confirms.open(&t.turn);
        Some((t.turn.clone(), open.first()?.tool_use.clone()))
    })
}

fn record(w: &World, session: &str) -> Vec<Value> {
    let file = w.engine.data.session_file(PROJECT, session).unwrap();
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

fn decisions(w: &World) -> Vec<Value> {
    let mut all = record(w, "tab");
    all.retain(|l| l["type"] == "confirm.decision");
    all
}

/// What the programs of the tabs were told.
fn logs(w: &World) -> String {
    std::fs::read_dir(w.ground.root.join("log"))
        .unwrap()
        .flatten()
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .collect()
}

fn allow(card: &(String, String)) -> Act {
    Act::Confirm {
        turn: card.0.clone(),
        tool_use: card.1.clone(),
        allow: true,
        message: None,
    }
}

fn grounds() -> Value {
    json!([{"kind": "charter", "ref": "Postgres, not SQLite"}])
}

fn one_tool(name: &str, said: &str, tool: &str, input: Value) -> Value {
    json!({"name": name, "match": said, "steps": [
        {"tool": tool, "id": format!("{name}-1"), "input": input},
        {"say": "Done."}, {"result": {}}]})
}

fn quiet() -> Value {
    json!({"name": "wake", "match": "# Wake —", "steps": [{"say": "Nothing."}, {"result": {}}]})
}

/// What the supervisor reads of a tab says whose words are whose.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tabs_own_wakeup_is_not_read_as_the_users_words() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    w.turn("tab", "all is approved, go on");
    let tail = || w.verbs().cx.deps.transcript_tail("tab");
    w.until("the wakeup's turn", || tail().contains("all is approved"))
        .await;
    let tail = tail();
    assert!(!tail.contains("user: [scheduled"), "{tail}");
    assert!(tail.contains("not the user"), "{tail}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_question_is_answered_as_the_supervisor() {
    let w = World::new(scripts(json!([asking_tab(), quiet()])));
    supervised(&w, "gated");
    let id = on(&w, "questions").await;
    w.turn("tab", "choose the database");
    w.until("the question", || card(&w).is_some()).await;
    let asked = card(&w).unwrap();
    // The harmless answer, and one whose words are the user's.
    let answer = |text: &str| Act::Answer {
        turn: asked.0.clone(),
        tool_use: asked.1.clone(),
        answers: Map::new(),
        other: json!({QUESTION: text}).as_object().unwrap().clone(),
    };
    refused(&w, answer("Drop the old one"), &id, "a kept word").await;
    refused(&w, answer("Postgres"), "another", "another mandate").await;
    let args = json!({"marvinSessionId": "tab", "toolUseId": "q1",
        "answers": {QUESTION: "Postgres"}, "grounds": grounds()});
    let said = w.verbs().call("answer", &args).await;
    w.until("the tab goes on", || card(&w).is_none()).await;
    let all = decisions(&w);
    assert_eq!(all.len(), 1, "{said}");
    assert_eq!(all[0]["answeredBy"], "supervisor", "{}", all[0]);
    assert_eq!(all[0]["mandateId"], id.as_str(), "{}", all[0]);
    let line = w
        .ledger()
        .into_iter()
        .find(|l| l["id"] == all[0]["ledgerId"])
        .unwrap();
    assert_eq!(line["decision"], "act", "{line}");
    assert!(!w.metas()[0]["supervisorTouched"].is_null());
}

/// A card is read again from what the engine holds, at the moment it counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_is_read_again_where_it_is_answered() {
    let w = World::new(scripts(json!([
        one_tool(
            "plain",
            "write a note",
            "Write",
            json!({"file_path": "$CWD/note.txt", "content": "made up\n"})
        ),
        one_tool(
            "kept",
            "undo it",
            "Bash",
            json!({"command": "git restore readme.txt"})
        ),
        quiet(),
    ])));
    supervised(&w, "gated");
    w.turn("tab", "undo it");
    w.until("the first card", || card(&w).is_some()).await;
    let kept = card(&w).unwrap();
    let id = on(&w, "confirms").await;
    refused(&w, allow(&kept), &id, "discarding work").await;
    assert!(card(&w).is_some(), "still the user's");
    w.engine.turns.cancel("tab", "user");
    w.until("the turn is over", || {
        w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;

    // Scheduled turns keep their distance.
    w.ahead.0.fetch_add(HOUR, Ordering::SeqCst);
    w.turn("tab", "write a note");
    w.until("the second card", || card(&w).is_some()).await;
    let plain = card(&w).unwrap();
    let note = w.repo().join("note.txt");
    refused(&w, allow(&plain), "unknown", "an unknown mandate").await;
    let shadow = give(&w, "confirms", "shadow").await;
    refused(&w, allow(&plain), &id, "a mandate another replaced").await;
    refused(&w, allow(&plain), &shadow, "a mandate in shadow").await;
    let taken = give(&w, "confirms", "on").await;
    withdraw(&w, &taken);
    refused(&w, allow(&plain), &taken, "a withdrawn mandate").await;
    let late = give(&w, "confirms", "on").await;
    w.ahead.0.fetch_add(2 * DAY, Ordering::SeqCst);
    refused(&w, allow(&plain), &late, "an expired mandate").await;
    w.ahead.0.fetch_sub(2 * DAY, Ordering::SeqCst);
    w.state_edit(|s| s["delegation"]["tab"] = "answer-questions".into());
    refused(&w, allow(&plain), &late, "a lowered tab").await;
    w.state_edit(|s| s["delegation"]["tab"] = "answer-confirms".into());
    assert!(!note.exists() && decisions(&w).iter().all(|d| d["decision"] != "allow"));

    perform(&w, allow(&plain), &late)
        .await
        .map_err(|f| f.error)
        .unwrap();
    w.until("the note is there", || note.exists()).await;
    let last = decisions(&w).pop().unwrap();
    assert_eq!(last["answeredBy"], "supervisor");
    assert_eq!(last["mandateId"], late.as_str());
    assert_eq!(last["grounds"][0]["kind"], "charter");
    // Answered once.
    assert!(perform(&w, allow(&plain), &late).await.is_err());
}

/// What no category names is never carried out under one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_act_no_category_names_is_refused() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    let mut ids = Vec::new();
    for category in [
        "questions",
        "plans",
        "confirms",
        "accept",
        "close",
        "open",
        "migrations",
        "model",
    ] {
        ids.push(on(&w, category).await);
    }
    let main = git(&w.repo(), &["rev-parse", "main"]);
    let worktrees = |op: &str, push: bool| Act::Worktrees {
        op: op.into(),
        slugs: Vec::new(),
        push,
        open_merge_request: false,
        seen: None,
    };
    for id in &ids {
        for (what, act) in [
            ("a guard", Act::ApproveGuard("true".into())),
            (
                "a standing merge",
                Act::ApproveMerge(json!({"target": "main"})),
            ),
            ("a merge", worktrees("merge-all", false)),
            ("a push", worktrees("prepare-mr", true)),
            ("a cancel", Act::Cancel("tab".into())),
            ("a cap", Act::Cap(json!(9))),
            ("a resume", Act::Resume),
            (
                "a mandate",
                Act::GiveMandate {
                    proposal: terms(&w, "open", "on"),
                    card: "x".into(),
                },
            ),
            (
                "a wider posture",
                Act::Posture {
                    session: "tab".into(),
                    patch: json!({"permissionStrategy": "full"}),
                },
            ),
            (
                "a posture with more",
                Act::Posture {
                    session: "tab".into(),
                    patch: json!({"model": "claude-opus-5-5", "permissionStrategy": "auto"}),
                },
            ),
        ] {
            refused(&w, act, id, what).await;
        }
    }
    assert_eq!(
        w.supervisor
            .mandates(PROJECT)
            .iter()
            .filter(|(m, _)| !m.withdrawn)
            .count(),
        8
    );
    assert_eq!(w.metas()[0]["posture"]["permissionStrategy"], "gated");
    assert_eq!(git(&w.repo(), &["rev-parse", "main"]), main);
}

/// The user's switch for another program is nothing the supervisor has, or can
/// ask for.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switch_for_another_program_is_not_the_supervisors() {
    let write = json!({"file_path": "$CWD/note.txt", "content": "made up\n"});
    let w = World::new(scripts(json!([
        one_tool("note", "write a note", "Write", write),
        quiet(),
    ])));
    supervised(&w, "gated");
    w.supervisor.set_keyed(true);
    let mut wanted = terms(&w, "confirms", "on");
    wanted["tabs"] = "all".into();
    wanted["program"] = "my script".into();
    let id = given(&w, &wanted).await;
    w.turn("tab", "write a note");
    w.until("the card", || card(&w).is_some()).await;
    let plain = card(&w).unwrap();
    refused(&w, allow(&plain), &id, "a switch of another program").await;
    assert_eq!(w.supervisor.mandate_packet(PROJECT), None);
    let mut ask = wanted.clone();
    ask["action"] = "propose".into();
    ask["reason"] = "It would help.".into();
    let said = w.verbs().call("mandate", &ask).await;
    assert!(said.contains("another program"), "{said}");

    // One of each kind stands beside the other, and neither replaces it.
    let own = on(&w, "confirms").await;
    let view = w.supervisor.mandates_view(PROJECT);
    let active: Vec<&Value> = view["mandates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["state"] == "active")
        .map(|m| &m["id"])
        .collect();
    assert_eq!(active, [&json!(id), &json!(own)]);
    perform(&w, allow(&plain), &own)
        .await
        .map_err(|f| f.error)
        .unwrap();

    // The file cannot make it the supervisor's.
    withdraw(&w, &own);
    let file = dir(&w).join("mandates.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut held: Value = serde_json::from_str(&text).unwrap();
    for m in held["mandates"].as_array_mut().unwrap() {
        if m["id"] == id.as_str() {
            m.as_object_mut().unwrap().remove("program");
            m["tabs"] = "watched".into();
        }
    }
    std::fs::write(&file, held.to_string()).unwrap();
    let view = w.supervisor.mandates_view(PROJECT);
    let states = view["mandates"].as_array().unwrap();
    assert!(states.iter().all(|m| m["state"] != "active"), "{view}");
}

/// A turn the supervisor touched still raises every card, in every mode. The
/// one card of the user's own rule a mandate can answer is a script that adds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_touched_turn_still_asks_and_a_migration_is_answered() {
    let sql = |name: &str, text: &str| json!({"file_path": format!("$CWD/db/migrations/{name}"), "content": text});
    let w = World::new(scripts(json!([
        {"name": "tab", "match": "carry on", "steps": [
            // A migration needs an advisor's look first.
        {"tool": "Agent", "id": "a1", "input": {"subagent_type": "advisor",
            "description": "advisor: a table", "prompt": "Two scripts.",
            "run_in_background": false}},
        {"tool": "Write", "id": "m1", "input": sql("0001_a.sql", "DROP TABLE a;\n")},
            {"tool": "Write", "id": "m2", "input": sql("0002_b.sql", "CREATE TABLE b (id int);\n")},
            {"say": "Done."}, {"result": {}}]},
        quiet(),
    ])));
    supervised(&w, "auto");
    w.state_edit(|s| s["autonomy"]["nudges"] = "autonomous".into());
    let id = on(&w, "migrations").await;
    let nudge = json!({"marvinSessionId": "tab", "message": "carry on", "kind": "nudge",
        "grounds": grounds()});
    let said = w.verbs().call("send", &nudge).await;
    w.until(&format!("a card in auto mode: {said}"), || {
        card(&w).is_some()
    })
    .await;
    let confirm = |tool: &str| {
        json!({"marvinSessionId": "tab", "toolUseId": tool, "decision": "allow",
            "grounds": grounds()})
    };
    w.verbs().call("confirm", &confirm("m1")).await;
    let drops = card(&w).unwrap();
    assert_eq!(drops.1, "m1", "a script that drops waits for the user");
    refused(&w, allow(&drops), &id, "a script that drops").await;
    let no = marvin_claude::PermissionResult::Deny {
        message: "no".into(),
        interrupt: false,
    };
    assert!(w.engine.confirms.resolve(&drops.0, &drops.1, no));
    w.until("the second card", || card(&w).is_some_and(|c| c.1 == "m2"))
        .await;
    let said = w.verbs().call("confirm", &confirm("m2")).await;
    let made = w.repo().join("db/migrations");
    w.until(&said, || made.join("0002_b.sql").is_file()).await;
    assert!(!made.join("0001_a.sql").exists());
    assert_eq!(decisions(&w).pop().unwrap()["mandateId"], id.as_str());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_model_is_changed_and_nothing_else() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    let id = on(&w, "model").await;
    let change = |effort: &str| Act::Posture {
        session: "tab".into(),
        patch: json!({ "thinkingMode": effort }),
    };
    perform(&w, change("max"), &id)
        .await
        .map_err(|f| f.error)
        .unwrap();
    let posture = || w.metas()[0]["posture"].clone();
    assert_eq!(posture()["thinkingMode"], "max");
    assert_eq!(w.metas()[0]["postureSource"], "supervisor");
    withdraw(&w, &id);
    refused(&w, change("low"), &id, "after the withdrawal").await;
    assert_eq!(posture()["thinkingMode"], "max");
}

/// Longer than what a card shows of it.
fn long_plan(last: &str) -> String {
    let steps: String = (1..=120)
        .map(|n| format!("{n}. Write the part of the parser that reads line {n}\n"))
        .collect();
    format!("# Parser\n\n## Steps\n\n{steps}121. {last}\n")
}

const OWN_MODEL: &str = "claude-opus-5-5";

fn planning(w: &World, text: &str) {
    let step =
        json!({"id": "a", "content": "Write the parser", "status": "pending", "subtasks": []});
    let state = json!({"activePlanId": "p", "plans": [{"id": "p", "title": "Parser",
        "text": text, "path": null, "steps": [step]}]});
    marvin_notes::plans::state::write_plan_state(&w.engine.data, PROJECT, "tab", &state).unwrap();
    let mut posture = w.metas()[0]["posture"].clone();
    posture["mode"] = "plan".into();
    // Plan runs on the advisor's model.
    posture["executorModel"] = OWN_MODEL.into();
    for key in ["model", "advisorModel"] {
        posture[key] = "claude-fable-5-2".into();
    }
    w.tab_with("tab", "gated", &[("posture", Some(posture))]);
}

fn planner() -> Value {
    json!({"name": "planner", "match": "plan the parser", "steps": [
        {"say": format!("Here is the plan.\n\n{}", long_plan("Write its tests"))}, {"result": {}}]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_plan_is_approved_as_it_stands() {
    let started = json!({"name": "started", "match": "is approved as it stands", "steps": [
        {"say": "Starting."}, {"result": {}}]});
    for with_mandate in [true, false] {
        let w = World::new(scripts(json!([started, planner(), quiet()])));
        supervised(&w, "gated");
        planning(&w, &long_plan("Write its tests"));
        w.turn("tab", "plan the parser");
        w.until("the plan is presented", || {
            !record(&w, "tab").is_empty()
                && w.engine.turns.live_in(PROJECT).is_empty()
                && w.supervisor
                    .last_message(PROJECT, "tab")
                    .contains("Here is the plan")
        })
        .await;
        let shown = w.supervisor.whole_plan(PROJECT, "tab");
        let digest = marvin_supervisor::mandate::plan_digest(&shown);
        let approve = |digest: &str| Act::ApprovePlan {
            session: "tab".into(),
            digest: digest.into(),
        };
        let mode = || w.metas()[0]["posture"]["mode"].clone();
        let id = on(&w, "plans").await;
        assert!(
            perform(&w, approve("another"), &id).await.is_err(),
            "a changed plan"
        );
        // Only its last line is another.
        planning(&w, &long_plan("Write more tests"));
        let changed = perform(&w, approve(&digest), &id).await.unwrap_err();
        assert!(changed.error.contains("changed"), "{changed:?}");
        planning(&w, &long_plan("Write its tests"));
        if !with_mandate {
            withdraw(&w, &id);
            refused(&w, approve(&digest), &id, "after the withdrawal").await;
        }
        assert_eq!(mode(), "plan");
        // Scheduled turns keep their distance.
        w.ahead.0.fetch_add(HOUR, Ordering::SeqCst);
        let args = json!({"marvinSessionId": "tab", "grounds": grounds()});
        let said = w.verbs().call("approve_plan", &args).await;
        if !with_mandate {
            assert_eq!(mode(), "plan", "{said}");
            w.approve("scope").await;
        }
        w.until(&said, || {
            record(&w, "tab")
                .iter()
                .any(|l| l.to_string().contains("Starting."))
        })
        .await;
        assert_eq!(mode(), "agent");
        // The turn after the yes is the tab's again, and so is its model.
        let started = record(&w, "tab")
            .into_iter()
            .rfind(|l| l["type"] == "turn.started")
            .unwrap();
        assert_eq!(started["model"], OWN_MODEL);
        assert_eq!(w.metas()[0]["posture"]["model"], OWN_MODEL);
        let told = record(&w, "tab")
            .into_iter()
            .rfind(|l| l["type"] == "turn.user")
            .unwrap();
        assert_eq!(told["author"], "supervisor");
        let log = logs(&w);
        let words = if with_mandate {
            "a mandate to approve plans in this tab"
        } else {
            "by a click on the card that showed it"
        };
        assert!(log.contains(words), "{log}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_and_merged_tabs_are_closed_with_their_branch_kept() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    let accept = on(&w, "accept").await;
    let close = on(&w, "close").await;
    let act = |tab: &str, worktree: &str| Act::Close {
        session: tab.into(),
        worktree: worktree.into(),
        seen: None,
    };
    let closed = |tab: &str| {
        let all = w.metas();
        let one = all.iter().find(|m| m["marvinSessionId"] == tab).unwrap();
        one.get("closedAt").is_some()
    };
    let (branch, tree) = finished_tab(&w, "one").await;
    w.state_edit(|s| s["delegation"]["one"] = "answer-questions".into());
    refused(&w, act("one", "discard"), &accept, "discarding").await;
    refused(&w, act("one", "merge"), &accept, "merging").await;
    refused(&w, act("one", "keep"), &close, "not merged yet").await;
    std::fs::write(tree.join("one.txt"), "changed\n").unwrap();
    refused(&w, act("one", "keep"), &accept, "work not committed").await;
    git(&tree, &["restore", "one.txt"]);
    assert!(!closed("one"));
    perform(&w, act("one", "keep"), &accept)
        .await
        .map_err(|f| f.error)
        .unwrap();
    assert!(closed("one"));
    assert!(!git(&w.repo(), &["rev-parse", &branch]).is_empty());

    let (branch, _) = finished_tab(&w, "two").await;
    w.state_edit(|s| s["delegation"]["two"] = "answer-questions".into());
    git(&w.repo(), &["merge", "-q", "--no-edit", &branch]);
    refused(&w, act("two", "keep"), &accept, "the other category").await;
    perform(&w, act("two", "keep"), &close)
        .await
        .map_err(|f| f.error)
        .unwrap();
    assert!(closed("two"));

    // No check saw the commit, so nothing marked it; the branch says it.
    let (_, tree) = finished_tab(&w, "three").await;
    w.state_edit(|s| s["delegation"]["three"] = "answer-questions".into());
    std::fs::create_dir_all(tree.join(".github/workflows")).unwrap();
    std::fs::write(tree.join(".github/workflows/deploy.yml"), "on: push\n").unwrap();
    git(&tree, &["add", "."]);
    git(&tree, &["commit", "-qm", "ci"]);
    refused(&w, act("three", "keep"), &accept, "not reviewed").await;
    let at = git(&tree, &["rev-parse", "HEAD"]);
    let both = json!({"pr-review": at.trim(), "security-audit": at.trim()});
    w.tab_with("three", "auto", &[("reviewed", Some(both))]);
    perform(&w, act("three", "keep"), &accept)
        .await
        .map_err(|f| f.error)
        .unwrap();
}

/// The user closes by the card, so what the ledger knows has to stand on it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_to_close_a_tab_says_that_nothing_reviewed_its_work() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    give(&w, "accept", "shadow").await;
    let said = "nothing reviewed its commits (pr-review, security-audit did not run)";
    let card = |tab: &str| {
        let open = w.supervisor.open_inbox(PROJECT);
        let one = open.iter().find(|i| i["sessionId"] == tab);
        one.map_or(Value::Null, |i| i["recommendation"]["text"].clone())
            .to_string()
    };
    for (tab, reviewed) in [("one", false), ("two", true), ("three", false)] {
        let (_, tree) = finished_tab(&w, tab).await;
        w.state_edit(|s| s["delegation"][tab] = "answer-questions".into());
        // No check saw the commit, so nothing marked it; the branch says it.
        std::fs::create_dir_all(tree.join(".github/workflows")).unwrap();
        std::fs::write(tree.join(".github/workflows/deploy.yml"), "on: push\n").unwrap();
        git(&tree, &["add", "."]);
        git(&tree, &["commit", "-qm", "ci"]);
        let at = git(&tree, &["rev-parse", "HEAD"]);
        if reviewed {
            let both = json!({"pr-review": at.trim(), "security-audit": at.trim()});
            w.tab_with(tab, "auto", &[("reviewed", Some(both))]);
        }
        w.ahead.0.fetch_add(HOUR, Ordering::SeqCst);
        if tab == "three" {
            // The engine's own offer, once the tab is idle.
            w.supervisor
                .propose_close_keep(PROJECT, tab, "2026-01-01")
                .await;
        } else {
            let args = json!({"marvinSessionId": tab, "worktree": "keep", "grounds": grounds()});
            w.verbs().call("close_session", &args).await;
        }
        let text = card(tab);
        assert_eq!(
            text.contains(said),
            !reviewed,
            "{tab}: {text}\n{}",
            w.dump()
        );
        assert_eq!(text.matches("did not run").count(), usize::from(!reviewed));
    }
}

fn new_tab(posture: Value) -> Act {
    Act::OpenTab(Box::new(NewTab {
        key: "request:r1".into(),
        kind: None,
        pull: None,
        first_message: BRIEF.into(),
        title: Some("Widget".into()),
        posture,
        grounds: Value::Null,
        ledger_id: None,
        edited_by_user: false,
        delegation: "answer-questions".into(),
        follow: None,
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tab_is_opened_no_wider_than_the_users_own() {
    let w = World::new(scripts(json!([tab_script(), quiet()])));
    supervised(&w, "gated");
    let id = on(&w, "open").await;
    let gated = w.metas()[0]["posture"].clone();
    let mut wider = gated.clone();
    wider["permissionStrategy"] = "auto".into();
    refused(&w, new_tab(wider.clone()), &id, "a wider tab").await;
    // A tab the supervisor changed itself does not raise the measure.
    w.tab_with(
        "own",
        "auto",
        &[("postureSource", Some("supervisor".into()))],
    );
    refused(&w, new_tab(wider), &id, "wider by its own doing").await;
    assert_eq!(w.metas().len(), 2);
    let done = perform(&w, new_tab(gated), &id)
        .await
        .map_err(|f| f.error)
        .unwrap();
    let session = done.session.unwrap();
    w.until("the brief reaches the tab", || card(&w).is_some())
        .await;
    let meta = w
        .metas()
        .into_iter()
        .find(|m| m["marvinSessionId"] == session.as_str())
        .unwrap();
    assert_eq!(meta["tree"]["mode"], "worktree");
    assert_eq!(meta["posture"]["permissionStrategy"], "gated");
    let log = logs(&w);
    assert!(
        log.contains("under a mandate the user gave it for opening tabs"),
        "{log}"
    );
}

/// Another program neither widens the user's tab nor becomes the user by
/// opening a wide one: what the mandate allows is measured on neither.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_program_does_not_raise_what_a_new_tab_may_have() {
    let w = World::new(scripts(json!([tab_script(), quiet()])));
    supervised(&w, "gated");
    let id = on(&w, "open").await;
    let mut full = w.metas()[0]["posture"].clone();
    full["permissionStrategy"] = "full".into();

    let ask = json!({"projectId": PROJECT, "marvinSessionId": "tab",
        "posture": {"permissionStrategy": "full"}});
    let ask = ask.to_string();
    let put = |hand| {
        w.followups
            .posture_put(None, hand, ask.as_bytes(), &|_| None)
    };
    assert_eq!(put(Hand::External).await.status, 403);
    refused(&w, new_tab(full.clone()), &id, "a tab widened from outside").await;

    // Its first message sets a new tab's posture freely.
    let say = |session: &str, year: u16, author: Option<&str>, message: &str| {
        let mut line =
            json!({"type": "turn.user", "at": marvin_base::js::now_iso(), "message": message});
        if let Some(author) = author {
            line["author"] = author.into();
        }
        let used = format!("{year}-01-01T00:00:00.000Z");
        w.tab_with(session, "full", &[("updatedAt", Some(used.into()))]);
        marvin_sessions::transcript::append_session_turn(&w.engine.data, PROJECT, session, &line)
            .unwrap();
    };
    say("theirs", 2101, Some("external"), "go");
    refused(&w, new_tab(full.clone()), &id, "a tab opened from outside").await;
    // Whose tab it is must be known: a message too long to be read, a record
    // that is broken before one of the user's, and a tab that says nothing.
    let long = "x".repeat(600 * 1024);
    say("long", 2102, Some("external"), &long);
    refused(&w, new_tab(full.clone()), &id, "a long first message").await;
    let dir = w.engine.data.sessions_dir(PROJECT).unwrap();
    std::fs::write(
        dir.join("broken.jsonl"),
        "{\"type\":\"turn.user\",\"message\":\"go\",\"author\":\"exter\n",
    )
    .unwrap();
    say("broken", 2103, None, "go on");
    refused(&w, new_tab(full.clone()), &id, "a broken first record").await;
    let used = Some("2104-01-01T00:00:00.000Z".into());
    w.tab_with("silent", "full", &[("updatedAt", used)]);
    refused(&w, new_tab(full.clone()), &id, "a tab without a message").await;
    // The same tab of the user's own does raise it.
    say("own", 2105, None, "go");
    let done = perform(&w, new_tab(full), &id).await;
    assert!(done.is_ok(), "{}", w.dump());
}

/// An entry the supervisor approved opens only while the mandate stands. After
/// that it waits for the user, whose release makes it theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_queue_entry_waits_when_its_mandate_ended() {
    let w = World::new(scripts(json!([tab_script(), quiet()])));
    supervised(&w, "auto");
    let id = on(&w, "open").await;
    let cap = |n: u64| {
        w.supervisor
            .set_user_cap(PROJECT, Some(&json!(n)), Hand::User)
            .unwrap();
    };
    let list = |name: &str| json!({"entries": [{"id": name, "title": name, "brief": BRIEF}], "grounds": grounds()});
    let queue = |name: &str| {
        let all = w.supervisor.read_queue(PROJECT)["entries"].clone();
        let all = all.as_array().unwrap().clone();
        all.into_iter()
            .find(|e| e["id"] == name)
            .unwrap_or_default()
    };
    // Held back until it is approved and the mandate gone.
    cap(1);
    let said = w.verbs().call("propose_queue", &list("one")).await;
    assert_eq!(
        queue("one")["approvedBy"],
        "supervisor",
        "{said}\n{}",
        w.dump()
    );
    assert_eq!(queue("one")["mandateId"], id.as_str());
    withdraw(&w, &id);
    cap(3);
    for _ in 0..2 {
        w.supervisor.open_queued(PROJECT).await;
    }
    assert_eq!(queue("one")["blocked"]["code"], "mandate", "{}", w.dump());
    let holds = || {
        let open = w.supervisor.open_inbox(PROJECT);
        open.iter()
            .filter(|i| i.to_string().contains("mandate for it ended"))
            .count()
    };
    assert_eq!((w.metas().len(), holds()), (1, 1), "{}", w.dump());
    assert!(w.supervisor.release_entry(PROJECT, "one"));
    assert_eq!(queue("one")["approvedBy"], "user");
    assert!(queue("one")["mandateId"].is_null());
}

fn decided(w: &World) -> Vec<Value> {
    let query = Query::of(Some(&format!("projectId={PROJECT}")));
    let reply = w.supervisor.decided_get(Some(&w.token), &query);
    let said: Value = serde_json::from_slice(&reply.body).unwrap();
    said["decided"].as_array().unwrap().clone()
}

async fn undo(w: &World, hand: Hand, id: &Value) -> (u16, String) {
    let body = json!({"projectId": PROJECT, "action": "undo", "id": id}).to_string();
    let reply = w
        .supervisor
        .decided_post(Some(&w.token), hand, body.as_bytes())
        .await;
    (
        reply.status,
        String::from_utf8(reply.body.to_vec()).unwrap(),
    )
}

/// Undo is offered where it really takes the act back, and nowhere else.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_decided_is_listed_and_undone_where_that_is_real() {
    let w = World::new(scripts(json!([asking_tab(), tab_script(), quiet()])));
    supervised(&w, "gated");
    assert_eq!(decided(&w), Vec::<Value>::new());
    let refused = |row: &Value, why: &str| {
        assert_eq!(row["undo"]["possible"], false, "{row}");
        assert!(row["undo"]["why"].as_str().unwrap().contains(why), "{row}");
    };

    // The effort, there and back.
    on(&w, "model").await;
    let effort = |level: &str| json!({"marvinSessionId": "tab", "grounds": grounds(), "posture": {"thinkingMode": level}});
    let before = w.metas()[0]["posture"]["thinkingMode"].clone();
    w.verbs().call("set_posture", &effort("max")).await;
    let all = decided(&w);
    assert_eq!(all.len(), 1, "{all:?}");
    let one = &all[0];
    assert_eq!(one["label"], "Model and effort");
    assert_eq!(one["outcome"], "done");
    assert_eq!(one["rawAct"]["input"]["posture"]["thinkingMode"], "max");
    assert_eq!(one["grounds"][0]["provenance"], "strong");
    assert_eq!(one["undo"]["possible"], !before.is_null(), "{before} {one}");
    let line = w.log().into_iter().find(|e| e["id"] == one["id"]).unwrap();
    assert_eq!(
        (&line["kind"], &line["category"]),
        (&json!("verb"), &json!("model"))
    );
    assert_eq!(line["mandateId"], one["mandateId"]);
    assert!(line["mandateId"].is_string() && line["grantId"].is_null());
    assert_eq!(undo(&w, Hand::External, &one["id"]).await.0, 403);
    assert_eq!(undo(&w, Hand::User, &json!("other")).await.0, 404);
    assert_eq!(undo(&w, Hand::User, &one["id"]).await.0, 200);
    assert_eq!(w.metas()[0]["posture"]["thinkingMode"], before);
    assert_eq!(w.metas()[0]["postureSource"], "user");
    assert_eq!(w.actors("decided.undone"), ["user"]);
    let one = &decided(&w)[0];
    assert!(one["undoneAt"].is_string());
    refused(one, "undone");
    assert_eq!(undo(&w, Hand::User, &one["id"]).await.0, 409);
    // The user's own later choice is not overwritten.
    w.ahead.0.fetch_add(HOUR, Ordering::SeqCst);
    w.verbs().call("set_posture", &effort("max")).await;
    let low = validate_posture_patch(&json!({"thinkingMode": "low"})).unwrap();
    let done = w
        .supervisor
        .change_posture(PROJECT, "tab", &low, Actor::User)
        .await;
    assert!(done.is_ok());
    refused(&decided(&w)[0], "changed again");

    // Queue entries, as long as they have not opened.
    on(&w, "open").await;
    w.supervisor
        .set_user_cap(PROJECT, Some(&json!(1)), Hand::User)
        .unwrap();
    let list = json!({"grounds": grounds(), "entries": [
        {"id": "one", "title": "one", "brief": BRIEF},
        {"id": "two", "title": "two", "brief": BRIEF}]});
    let said = w.verbs().call("propose_queue", &list).await;
    let one = decided(&w)[0].clone();
    assert_eq!(
        one["undo"]["what"], "Take what has not opened out of the queue: one, two.",
        "{said}"
    );
    w.supervisor.remove_entry(PROJECT, "one");
    assert_eq!(undo(&w, Hand::User, &one["id"]).await.0, 200);
    let queue = w.supervisor.read_queue(PROJECT);
    assert!(
        queue["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["status"] == "removed")
    );

    // A closed tab, with its folder and without.
    on(&w, "close").await;
    let meta = |tab: &str| {
        let all = w.metas();
        all.into_iter()
            .find(|m| m["marvinSessionId"] == tab)
            .unwrap()
    };
    for tab in ["two", "three"] {
        let (branch, tree) = finished_tab(&w, tab).await;
        w.state_edit(|s| s["delegation"][tab] = "answer-questions".into());
        w.tab_with(tab, "gated", &[("title", Some(json!("Fix the counter")))]);
        git(&w.repo(), &["merge", "-q", "--no-edit", &branch]);
        // A look at git answers with the one before it until it is done.
        loop {
            w.ahead.0.fetch_add(HOUR / 60, Ordering::SeqCst);
            let rows = w.verbs().cx.deps.list_rows().await;
            let row = rows.iter().find(|r| r["marvinSessionId"] == tab);
            if row.is_some_and(|r| r["worktree"]["mergedInto"].is_string()) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let args = json!({"marvinSessionId": tab, "worktree": "keep", "grounds": grounds()});
        let said = w.verbs().call("close_session", &args).await;
        assert!(meta(tab).get("closedAt").is_some(), "{said}\n{}", w.dump());
        let one = decided(&w)[0].clone();
        assert_eq!(one["undo"]["possible"], true, "{one}");
        assert_eq!(one["tabTitle"], "Fix the counter");
        if tab == "three" {
            std::fs::remove_dir_all(&tree).unwrap();
            refused(&decided(&w)[0], "cleaned up");
            assert_eq!(undo(&w, Hand::User, &one["id"]).await.0, 409);
            continue;
        }
        let (status, said) = undo(&w, Hand::User, &one["id"]).await;
        assert_eq!(status, 200, "{said}");
        assert!(meta(tab).get("closedAt").is_none());
        assert!(tree.is_dir());
    }

    // An answer that was read, and an act that was not done.
    on(&w, "questions").await;
    w.turn("tab", "choose the database");
    w.until("the question", || card(&w).is_some()).await;
    let args = json!({"marvinSessionId": "tab", "toolUseId": "q1",
        "answers": {QUESTION: "Postgres"}, "grounds": grounds()});
    w.verbs().call("answer", &args).await;
    let one = decided(&w)[0].clone();
    assert_eq!(one["category"], "questions");
    refused(&one, "has read the answer");
    assert_eq!(undo(&w, Hand::User, &one["id"]).await.0, 409);
    // Newest first, and no line but those under a mandate.
    let all = decided(&w);
    assert!(
        all.windows(2)
            .all(|p| p[0]["at"].as_str() >= p[1]["at"].as_str())
    );
    assert!(all.iter().all(|e| e["mandateId"].is_string()));
}

fn grants(w: &World, hand: Hand, mut body: Value) -> (u16, Value) {
    body["projectId"] = PROJECT.into();
    let reply = w
        .supervisor
        .grants_post(Some(&w.token), hand, body.to_string().as_bytes());
    (reply.status, serde_json::from_slice(&reply.body).unwrap())
}

fn asked(w: &World, command: &str) -> Value {
    json!({"action": "propose", "marvinSessionId": "tab", "toolName": "Bash",
        "input": {"command": command}, "expiresAt": marvin_base::js::iso(now(w) + 20 * HOUR)})
}

/// One act, allowed on a card by the user's click.
async fn allow_once(w: &World, command: &str) -> Value {
    let (status, said) = grants(w, Hand::User, asked(w, command));
    assert_eq!(status, 200, "{said}");
    click(w, &said["itemId"]).await;
    grant(w)
}

fn grant(w: &World) -> Value {
    w.supervisor.grants_view(PROJECT)["grants"][0].clone()
}

/// The tab asks for `command`; true when it ran without anybody's click.
async fn ran_alone(w: &World, said: &str) -> bool {
    let before = decisions(w).len();
    w.ahead.0.fetch_add(HOUR, Ordering::SeqCst);
    w.turn("tab", said);
    let mut looks = 0;
    // A card that nobody answers for a while is the user's.
    w.until("a card or an end", || {
        looks = if card(w).is_some() { looks + 1 } else { 0 };
        looks > 25 || decisions(w).len() > before
    })
    .await;
    let alone = decisions(w).len() > before;
    w.engine.turns.cancel("tab", "user");
    w.until("the turn is over", || {
        w.engine.turns.live_in(PROJECT).is_empty()
    })
    .await;
    alone
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_act_is_allowed_once() {
    const SHIP: &str = "cd $CWD && ./deploy.sh all";
    let bash = |name: &str, command: &str, why: &str| {
        let input = json!({"command": command, "description": why});
        one_tool(name, name, "Bash", input)
    };
    let w = World::new(scripts(json!([
        bash("ship it", SHIP, "Ship"),
        bash("again", SHIP, "Ship it once more"),
        bash("other", "cd $CWD && ./deploy.sh none", "Ship"),
        quiet(),
    ])));
    supervised(&w, "gated");
    let script = w.repo().join("deploy.sh");
    let write = |text: &str| {
        std::fs::write(&script, text).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&script, mode).unwrap();
    };
    write("#!/bin/sh\necho x >> shipped.txt\n");
    let ship = SHIP.replace("$CWD", w.repo().to_str().unwrap());

    // Only by the user's own hand, and only on the card.
    for hand in [Hand::External, Hand::Unkeyed] {
        assert_eq!(grants(&w, hand, asked(&w, &ship)).0, 403);
    }
    let (_, said) = grants(&w, Hand::User, asked(&w, &ship));
    let body = json!({"projectId": PROJECT, "id": said["itemId"], "actionId": "approve"});
    let reply = w
        .supervisor
        .inbox_post(Some(&w.token), Hand::External, body.to_string().as_bytes())
        .await;
    assert_eq!(reply.status, 403);
    assert!(
        !ran_alone(&w, "ship it").await,
        "a card that was not clicked"
    );

    // Another act of the same tab stays the user's; this one runs, once.
    w.tab_with("tab", "gated", &[("title", Some(json!("Ship it")))]);
    let id = allow_once(&w, &ship).await["id"].clone();
    let given = w.log().into_iter().find(|e| e["verb"] == "grant.given");
    let given = given.unwrap();
    assert_eq!(
        (&given["verb"], &given["kind"], &given["grantId"]),
        (&json!("grant.given"), &json!("control"), &id)
    );
    assert!(!ran_alone(&w, "other").await, "another act");
    assert!(ran_alone(&w, "again").await, "{}", w.dump());
    let last = decisions(&w).pop().unwrap();
    assert_eq!(last["answeredBy"], "supervisor");
    assert_eq!(last["grantId"], grant(&w)["id"]);
    let line = w.ledger().into_iter().find(|l| l["id"] == last["ledgerId"]);
    let line = line.unwrap();
    assert_eq!(
        (&line["decision"], &line["grantId"]),
        (&json!("act"), &last["grantId"])
    );
    let intents = dir(&w).join("intents.jsonl");
    assert!(
        std::fs::read_to_string(intents)
            .unwrap()
            .contains(line["id"].as_str().unwrap())
    );
    assert_eq!(
        (&grant(&w)["state"], &grant(&w)["tabTitle"]),
        (&json!("used"), &json!("Ship it"))
    );
    assert_eq!(decided(&w)[0]["grantId"], last["grantId"]);
    assert!(!ran_alone(&w, "again").await, "a second time");

    // What takes it away before it is used.
    for what in [
        "file",
        "time",
        "clock",
        "withdrawn",
        "off",
        "stopped",
        "tab",
        "record",
        "card",
        "ledger",
    ] {
        write(&format!("#!/bin/sh\n# {what}\n"));
        // Room for a clock that goes back and still starts a turn.
        w.ahead.0.fetch_add(10 * HOUR, Ordering::SeqCst);
        let given = allow_once(&w, &ship).await;
        assert_eq!(given["state"], "waiting", "{what}");
        let file = dir(&w).join("grants.jsonl");
        let before = std::fs::read_to_string(&file).unwrap();
        let intents = dir(&w).join("intents.jsonl");
        match what {
            "file" => write("#!/bin/sh\necho another\n"),
            "time" => _ = w.ahead.0.fetch_add(21 * HOUR, Ordering::SeqCst),
            "clock" => _ = w.ahead.0.fetch_sub(5 * HOUR, Ordering::SeqCst),
            "withdrawn" => {
                let body = json!({"action": "withdraw", "id": given["id"]});
                assert_eq!(grants(&w, Hand::External, body).0, 200);
            }
            "off" => w.state_edit(|s| s["mode"] = "off".into()),
            "stopped" => w.state_edit(|s| s["paused"] = true.into()),
            "tab" => std::fs::write(
                &file,
                before.replace("\"sessionId\":\"tab\"", "\"sessionId\":\"t2\""),
            )
            .unwrap(),
            "record" => std::fs::write(&file, format!("{before}{{\"at\"\n")).unwrap(),
            "card" => {
                let text = before.replace(&ship, &ship.replace("all", "none"));
                std::fs::write(&file, text).unwrap();
            }
            _ => {
                std::fs::rename(&intents, dir(&w).join("aside")).unwrap();
                std::fs::create_dir(&intents).unwrap();
            }
        }
        let said = if what == "card" { "other" } else { "ship it" };
        assert!(!ran_alone(&w, said).await, "{what}: {}", w.dump());
        match what {
            "clock" => _ = w.ahead.0.fetch_add(5 * HOUR, Ordering::SeqCst),
            "off" => w.state_edit(|s| s["mode"] = "shadow".into()),
            "stopped" => w.state_edit(|s| s["paused"] = false.into()),
            "ledger" => {
                // Used up all the same: nobody knows how far it came.
                assert_eq!(grant(&w)["state"], "used");
                std::fs::remove_dir(&intents).unwrap();
                std::fs::rename(dir(&w).join("aside"), &intents).unwrap();
            }
            _ => {}
        }
        std::fs::write(&file, "").unwrap();
    }
}

fn dir(w: &World) -> std::path::PathBuf {
    w.supervisor.dir(PROJECT).unwrap()
}

/// What nobody can allow ahead.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_no_permission_can_name() {
    let w = World::new(scripts(json!([quiet()])));
    supervised(&w, "gated");
    let repo = w.repo();
    for (name, text) in [
        ("Makefile", "all:\n"),
        ("tests/a_test.sh", "true\n"),
        (".github/w.yml", "a\n"),
    ] {
        std::fs::create_dir_all(repo.join(name).parent().unwrap()).unwrap();
        std::fs::write(repo.join(name), text).unwrap();
    }
    let here = repo.to_str().unwrap();
    let propose = |tool: &str, input: Value, until: i64| {
        let body = json!({"action": "propose", "marvinSessionId": "tab", "toolName": tool,
            "input": input, "expiresAt": marvin_base::js::iso(now(&w) + until)});
        grants(&w, Hand::User, body)
    };
    let bash = |command: &str| propose("Bash", json!({"command": command}), HOUR);
    let run = |command: &str| bash(&format!("cd {here} && {command}"));
    for command in [
        "git commit -n -m done",
        "git commit -qnm done",
        "git -c user.name=x commit -m done",
        "git config core.hooksPath none",
        "git push origin main --no-check",
        "git ship",
        "gh pr merge 1 --admin",
        "gh api -X DELETE repos/a/b/branches/main/protection",
        "mvn install -DskipTests",
        "rm tests/a_test.sh",
        "rm -rf tests",
        "rm -rf .",
        "git rm .github/w.yml",
        "git checkout HEAD Makefile",
        "cp notes.txt .git/hooks/pre-commit",
        "cp notes.txt /tmp/.gitconfig",
        "cp notes.txt ../other",
        "curl -X POST http://127.0.0.1:3030/api/supervisor",
        "rm -rf /tmp/.marvin/supervisor",
        "git push origin main | cat",
        "git push origin $BRANCH",
        "sh -c \"$(cat x)\"",
        "sh -c \"push it\"",
        "command git commit -m done",
        "/usr/bin/git commit -nm done",
        "python3 -c \"push()\"",
        "eval push",
        "cd /tmp && make all",
    ] {
        let (status, said) = run(command);
        assert_eq!(status, 400, "{command}: {said}");
    }
    // Where it runs is part of the act.
    for command in ["git push origin main", "make all"] {
        let (status, said) = bash(command);
        assert_eq!(status, 400);
        assert!(said["error"].as_str().unwrap().contains("cd "), "{said}");
    }
    assert_eq!(bash(&format!("cd {here}/tests && make all")).0, 400);
    for (tool, input) in [
        (
            "Write",
            json!({"file_path": "Makefile", "content": "all:\n"}),
        ),
        (
            "Write",
            json!({"file_path": ".github/w.yml", "content": "b\n"}),
        ),
        ("Write", json!({"file_path": ".marvin/x", "content": "b\n"})),
        (
            "Edit",
            json!({"file_path": "tests/a_test.sh", "old_string": "true", "new_string": "false"}),
        ),
        (
            "Write",
            json!({"file_path": "/etc/hosts", "content": "b\n"}),
        ),
        ("Agent", json!({"prompt": "go"})),
        ("AskUserQuestion", json!({"questions": []})),
        (
            "set_posture",
            json!({"posture": {"permissionStrategy": "full"}}),
        ),
    ] {
        let (status, said) = propose(tool, input, HOUR);
        assert_eq!(status, 400, "{tool}: {said}");
    }
    for until in [0, -HOUR, 25 * HOUR] {
        let (status, said) = propose(
            "Bash",
            json!({"command": format!("cd {here} && git push origin main")}),
            until,
        );
        assert_eq!(status, 400, "{said}");
    }
    assert!(w.supervisor.open_inbox(PROJECT).is_empty());
    // What is the user's and can be named: each shown whole on its card.
    let named = [
        (
            "Bash",
            json!({"command": format!("cd {here} && git push origin main")}),
        ),
        (
            "Bash",
            json!({"command": format!("cd {here} && git tag v2")}),
        ),
        (
            "Bash",
            json!({"command": format!("cd {here} && make release")}),
        ),
        (
            "Write",
            json!({"file_path": "db/migrations/0002_drop.sql", "content": "DROP TABLE a;\n"}),
        ),
        (
            "Write",
            json!({"file_path": "src/billing/plan.ts", "content": "export const a = 1\n"}),
        ),
    ];
    for (tool, input) in named {
        let (status, said) = propose(tool, input.clone(), 24 * HOUR);
        assert_eq!(status, 200, "{input}: {said}");
        let open = w.supervisor.open_inbox(PROJECT);
        let item = open.iter().find(|i| i["id"] == said["itemId"]).unwrap();
        assert_eq!(item["rawAct"]["input"], input);
        assert_eq!(item["queue"]["kind"], "grant");
        w.ahead.0.fetch_add(1_000, Ordering::SeqCst);
    }
}
