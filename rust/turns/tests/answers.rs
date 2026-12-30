//! `confirm-answer.test.ts` and `supervisor-touch.test.ts`.

mod common;

use common::*;
use marvin_claude::PermissionResult;
use marvin_turns::answer::{
    AnsweredBy, Decision, Hand, NOT_THE_USER, build_answer, normalize_sheet_answer,
};
use marvin_turns::confirms::{Card, PendingCard, Rule};
use marvin_turns::registry::Kind;
use marvin_turns::supervisor::{TouchBy, human_only};
use serde_json::{Map, Value, json};

const Q1: &str = "Which database should the billing tables use?";
const Q2: &str = "Which checks run before commit?";
const Q3: &str = "Where do invoices go?";

fn questions() -> Value {
    json!([
        {"question": Q1, "header": "Database", "multiSelect": false,
         "options": [{"label": "Postgres", "description": "the charter names it"}, {"label": "SQLite"}]},
        {"question": Q2, "header": "Checks", "multiSelect": true,
         "options": [{"label": "lint"}, {"label": "test"}, {"label": "typecheck"}]},
        {"question": Q3, "header": "Storage", "multiSelect": false,
         "options": [{"label": "S3"}, {"label": "Disk"}]},
    ])
}

fn input() -> Value {
    json!({ "questions": questions() })
}

fn map(value: Value) -> Map<String, Value> {
    value.as_object().expect("object").clone()
}

fn build(answers: Value, other: Value) -> Result<Value, String> {
    build_answer(&input(), &map(answers), &map(other))
}

#[test]
fn the_sheets_own_shape() {
    assert_eq!(
        build(
            json!({Q1: "Postgres", Q2: ["typecheck", "lint"]}),
            json!({Q3: "  an R2 bucket "})
        ),
        Ok(json!({
            "answers": {Q1: "Postgres", Q2: "lint,typecheck", Q3: "an R2 bucket"},
            "questions": questions(),
        }))
    );
    let multi = build(json!({Q1: "SQLite", Q2: "test"}), json!({Q2: "e2e"})).expect("answer");
    assert_eq!(
        multi["answers"],
        json!({Q1: "SQLite", Q2: "test,e2e", Q3: ""})
    );
    let one = build(json!({Q1: "Postgres"}), json!({})).expect("answer");
    assert_eq!(one["answers"], json!({Q1: "Postgres", Q2: "", Q3: ""}));
}

#[test]
fn what_an_answer_refuses() {
    assert_eq!(
        build(json!({Q1: "MongoDB"}), json!({})),
        Err(format!(
            "\"MongoDB\" is not an option of \"{Q1}\" (valid: Postgres, SQLite)"
        ))
    );
    for (answers, other, error) in [
        (
            json!({"Which cloud?": "AWS"}),
            json!({}),
            "not one of the pending questions",
        ),
        (
            json!({Q1: ["Postgres", "SQLite"]}),
            json!({}),
            "takes one answer",
        ),
        (
            json!({Q1: "Postgres"}),
            json!({Q1: "DuckDB"}),
            "takes one answer",
        ),
        (json!({}), json!({}), "no answer"),
        (json!({}), json!({Q1: "   "}), "Other"),
    ] {
        let refused = build(answers, other).expect_err(error);
        assert!(refused.contains(error), "{refused}");
    }
}

#[test]
fn the_sheets_payload_on_the_confirm_route() {
    let updated =
        json!({"answers": {Q1: "Postgres", Q2: "lint,typecheck", Q3: ""}, "questions": []});
    assert_eq!(
        normalize_sheet_answer(&input(), Some(&updated)),
        Ok(
            json!({"answers": {Q1: "Postgres", Q2: "lint,typecheck", Q3: ""}, "questions": questions()})
        )
    );
    for (updated, error) in [
        (None, "answers"),
        (Some(input()), "answers"),
        (Some(json!({"answers": {Q1: "", Q2: ""}})), "no answer"),
        (
            Some(json!({"answers": {"Which cloud?": "AWS"}})),
            "not one of the pending questions",
        ),
        (Some(json!({"answers": {Q1: 3}})), "string"),
    ] {
        let refused = normalize_sheet_answer(&input(), updated.as_ref()).expect_err(error);
        assert!(refused.contains(error), "{refused}");
    }
}

fn idle() -> Bench {
    Bench::new(Box::new(|_, _| Box::pin(async { ok() })))
}

const USER: AnsweredBy = AnsweredBy::Request(Hand::User);

fn raise(bench: &Bench, turn: &str, id: &str, rule: Rule, input: Value) -> PendingCard {
    let tool_name = if rule == Rule::AskUserQuestion {
        "AskUserQuestion"
    } else {
        "Bash"
    };
    bench.engine.confirms.ask(Card {
        turn: turn.into(),
        tool_use: id.into(),
        tool_name: tool_name.into(),
        input,
        raised_by: Some(rule),
        timeout: None,
        timeout_message: None,
    })
}

fn answer(
    bench: &Bench,
    turn: &str,
    id: &str,
    answers: Value,
    by: AnsweredBy,
) -> Result<Value, u16> {
    bench
        .engine
        .answer_question(turn, id, &map(answers), &Map::new(), by, None, None, None)
        .map_err(|r| r.status)
}

#[tokio::test]
async fn an_answer_resolves_records_and_announces_once() {
    let bench = idle();
    bench.tab("tab-a", &[]);
    let _turn = bench.register("turn-a", "tab-a", Kind::Human, false);
    let pending = raise(&bench, "turn-a", "q1", Rule::AskUserQuestion, input());
    let mut feed = bench.engine.turns.feed(PROJECT);
    let built = answer(&bench, "turn-a", "q1", json!({Q1: "Postgres"}), USER).expect("answered");
    match pending.answer().await {
        PermissionResult::Allow { updated_input, .. } => assert_eq!(updated_input, Some(built)),
        other => panic!("{other:?}"),
    }
    let lines = bench.transcript("tab-a");
    assert_eq!(lines[0]["type"], "confirm.decision");
    assert_eq!(lines[0]["answeredBy"], "user");
    let resolved = feed.try_recv().expect("announced");
    assert_eq!(resolved.name, "confirm.resolved");
    assert_eq!(resolved.data["answerValues"], json!(["Postgres", "", ""]));
    assert_eq!(
        answer(&bench, "turn-a", "q1", json!({Q1: "SQLite"}), USER),
        Err(409)
    );
    assert!(!bench.engine.is_turn_touched("turn-a"));
}

#[tokio::test]
async fn only_a_valid_answer_to_a_question_resolves() {
    let bench = idle();
    let _other = raise(
        &bench,
        "turn-a",
        "c1",
        Rule::Gated,
        json!({"command": "git push"}),
    );
    let _question = raise(&bench, "turn-a", "q1", Rule::AskUserQuestion, input());
    assert_eq!(
        answer(&bench, "turn-a", "c1", json!({"x": "y"}), USER),
        Err(400)
    );
    assert_eq!(
        answer(&bench, "turn-a", "q1", json!({Q1: "MongoDB"}), USER),
        Err(400)
    );
    assert_eq!(bench.engine.confirms.open("turn-a").len(), 2);
}

#[tokio::test]
async fn a_touch_is_recorded_once_and_survives_a_restart() {
    let bench = idle();
    bench.tab("tab-t", &[]);
    assert!(!bench.engine.is_turn_touched("turn-t"));
    let first = bench
        .engine
        .mark_turn_touched(PROJECT, "tab-t", "turn-t", TouchBy::Message);
    let again = bench
        .engine
        .mark_turn_touched(PROJECT, "tab-t", "turn-t", TouchBy::Answer);
    assert_eq!(first, again);
    assert_eq!(first["by"], "message");
    assert!(bench.engine.is_turn_touched("turn-t") && !bench.engine.is_turn_touched("other"));
    assert_eq!(bench.meta("tab-t")["supervisorTouched"], first);
    let lines = bench.transcript("tab-t");
    assert_eq!(types(&lines), ["turn.supervisor-touched"]);
    let after = bench.restarted(Box::new(|_, _| Box::pin(async { ok() })));
    assert_eq!(
        after.touched_turn_for(PROJECT, "tab-t").expect("read"),
        Some(first)
    );
}

#[tokio::test]
async fn which_cards_are_the_users_alone() {
    let bench = idle();
    bench.tab("tab-t", &[]);
    let x = json!({"command": "x"});
    let _a = raise(&bench, "turn-t", "c1", Rule::SharedTree, x.clone());
    let _b = raise(&bench, "turn-t", "c2", Rule::MeteredCi, x.clone());
    let _c = raise(&bench, "turn-t", "c3", Rule::Gated, x.clone());
    let _d = raise(&bench, "turn-t", "c4", Rule::SupervisorTouched, x);
    let user_only = |id| bench.engine.is_user_only_confirm("turn-t", id);
    assert!(!user_only("c1"));
    assert!(user_only("c4"), "the touched-turn rule's own card");
    bench
        .engine
        .mark_turn_touched(PROJECT, "tab-t", "turn-t", TouchBy::Answer);
    assert!(user_only("c1") && user_only("c2") && !user_only("c3"));
}

/// A borrowed name is the user's under every rule, also in an untouched turn.
#[tokio::test]
async fn a_foreign_servers_card_is_the_users_whatever_raised_it() {
    let bench = idle();
    bench.tab("tab-t", &[]);
    for (n, rule) in [Rule::Gated, Rule::WorktreeMerge].into_iter().enumerate() {
        for foreign in [false, true] {
            let id = format!("m{n}{foreign}");
            let _card = bench.engine.confirms.ask(Card {
                turn: "turn-t".into(),
                tool_use: id.clone(),
                tool_name: "mcp__marvin-control__worktree_merge".into(),
                input: json!({"slug": "retry-backoff"}),
                raised_by: Some(rule),
                timeout: None,
                timeout_message: None,
            });
            let said = json!({"foreignServer": foreign});
            assert!(bench.engine.confirms.attach_payload("turn-t", &id, said));
            assert_eq!(
                bench.engine.is_user_only_confirm("turn-t", &id),
                foreign,
                "{rule:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_supervisors_answer_touches_the_turn_and_is_marked() {
    let bench = idle();
    bench.tab("tab-t", &[]);
    let _turn = bench.register("turn-t", "tab-t", Kind::Human, false);
    let question = json!({"questions": [{"question": "Which store?", "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]});
    let _q = raise(&bench, "turn-t", "q1", Rule::AskUserQuestion, question);
    let grounds = json!([{"kind": "charter", "ref": "Postgres", "provenance": "strong"}]);
    let built = bench
        .engine
        .answer_question(
            "turn-t",
            "q1",
            &map(json!({"Which store?": "Postgres"})),
            &Map::new(),
            AnsweredBy::Supervisor,
            Some(grounds.clone()),
            Some("L-1"),
            None,
        )
        .expect("answered");
    let answer = built["answers"]["Which store?"].as_str().expect("text");
    assert!(answer.starts_with("Postgres (answered by the MARVIN supervisor, not by the user"));
    assert_eq!(
        bench
            .engine
            .touched_turn_for(PROJECT, "tab-t")
            .expect("read")
            .expect("touched")["by"],
        "answer"
    );
    let lines = bench.transcript("tab-t");
    let decision = lines
        .iter()
        .find(|l| l["type"] == "confirm.decision")
        .expect("recorded");
    assert_eq!(decision["answeredBy"], "supervisor");
    assert_eq!(decision["grounds"], grounds);
    assert_eq!(decision["ledgerId"], "L-1");
}

#[tokio::test]
async fn a_forced_removals_card_is_the_users_alone() {
    let bench = idle();
    bench.tab("tab-a", &[]);
    let _turn = bench.register("turn-a", "tab-a", Kind::Human, false);
    let _card = raise(&bench, "turn-a", "r1", Rule::Discard, input());
    assert_eq!(Rule::Discard.as_str(), "discard");
    assert!(human_only(Rule::Discard));
    assert_eq!(Rule::UnknownTool.as_str(), "unknown-tool");
    assert!(human_only(Rule::UnknownTool));
    assert_eq!(Rule::WorktreeMerge.as_str(), "worktree-merge");
    assert!(human_only(Rule::WorktreeMerge));
}

/// Every value the record and the event can carry, and what an engine without
/// a key has always written.
#[tokio::test]
async fn the_record_says_whose_hand_it_was() {
    let bench = idle();
    bench.tab("tab-a", &[]);
    let _turn = bench.register("turn-a", "tab-a", Kind::Human, false);
    let mut feed = bench.engine.turns.feed(PROJECT);
    for (n, (hand, name)) in [
        (Hand::Unkeyed, "user"),
        (Hand::User, "user"),
        (Hand::External, "external"),
    ]
    .into_iter()
    .enumerate()
    {
        let (card, question) = (format!("c{n}"), format!("q{n}"));
        let _card = raise(&bench, "turn-a", &card, Rule::Gated, json!({}));
        let _question = raise(&bench, "turn-a", &question, Rule::AskUserQuestion, input());
        let by = AnsweredBy::Request(hand);
        let decision = Decision {
            turn: "turn-a",
            tool_use: &card,
            by,
            ..Default::default()
        };
        let deny = PermissionResult::Deny {
            message: "no".into(),
            interrupt: false,
        };
        assert!(bench.engine.decide(decision, deny));
        answer(&bench, "turn-a", &question, json!({Q1: "Postgres"}), by).expect("answered");
        for line in bench.transcript("tab-a").iter().rev().take(2) {
            assert_eq!(line["answeredBy"], name, "{line}");
            assert_eq!(feed.try_recv().expect("event").data["answeredBy"], name);
        }
    }
    assert!(!bench.engine.is_turn_touched("turn-a"));
}

#[test]
fn only_a_request_with_the_key_is_the_users_own_hand() {
    assert_eq!(Hand::User.own(), Ok(()));
    assert_eq!(Hand::External.own(), Err(NOT_THE_USER));
    assert_eq!(Hand::Unkeyed.own(), Err(NOT_THE_USER), "nothing shows it");
    assert_eq!(Hand::User.own_if_keyed(), Ok(()));
    assert_eq!(Hand::Unkeyed.own_if_keyed(), Ok(()));
    assert_eq!(Hand::External.own_if_keyed(), Err(NOT_THE_USER));
}
