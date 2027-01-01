//! A tab that stopped at the limit of automatic turns: when its item is
//! raised, and what keeps it until somebody has acted on it.

#![allow(clippy::unwrap_used)]

use marvin_base::js;
use marvin_sessions::attention::{ChainCapRefusal, Facts, decide_attention, dropped, settle};
use marvin_sessions::meta::{Meta, TurnStart, attention_at_start};
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000_000;
const MACHINE: TurnStart = TurnStart {
    human: false,
    by_supervisor: false,
};

/// The last automatic turn, with work open and nothing asked for.
fn last_turn() -> Facts<'static> {
    Facts {
        turn_id: "t8",
        final_text: "Two of five are done.",
        at_limit: true,
        plan_open: Some(3),
        ..Facts::default()
    }
}

fn item() -> Value {
    json!({"kind": "chain-cap", "reason": "refused", "turnId": "t8", "since": js::iso(NOW - 5_000),
           "excerpt": "Not started: the background job “make check”"})
}

fn left(facts: &Facts, aside: Option<&Value>) -> (Value, Value) {
    let patch = settle(facts, aside, NOW);
    let of = |key: &str| {
        let found = patch.iter().find(|(k, _)| *k == key);
        found.and_then(|(_, v)| v.clone()).unwrap_or(Value::Null)
    };
    (of("attention"), of("pausedAside"))
}

#[test]
fn the_last_automatic_turn_with_steps_open_raises_without_a_refusal() {
    let raised = decide_attention(&last_turn()).unwrap();
    assert_eq!((raised.kind, raised.reason), ("chain-cap", Some("limit")));
    for change in [
        (|f: &mut Facts| f.at_limit = false) as fn(&mut Facts),
        |f| f.plan_open = Some(0),
        |f| f.plan_open = None,
        |f| f.scope_met = true,
    ] {
        let mut f = last_turn();
        change(&mut f);
        assert_eq!(decide_attention(&f), None);
    }
}

#[test]
fn a_question_is_what_the_user_is_shown_not_the_limit() {
    let mut f = last_turn();
    f.final_text = "Two are done.\n\nShall I go on with step 3?";
    assert_eq!(decide_attention(&f).unwrap().kind, "prose-question");
    f.prose_question_off = true;
    assert_eq!(decide_attention(&f).unwrap().kind, "chain-cap");
}

#[test]
fn a_refusal_names_what_was_not_started() {
    let mut f = last_turn();
    f.chain_cap = Some(ChainCapRefusal {
        job: true,
        label: "make check".into(),
    });
    let raised = decide_attention(&f).unwrap();
    assert_eq!(raised.reason, Some("refused"));
    assert_eq!(
        raised.excerpt,
        "Not started: the background job “make check”"
    );
}

#[test]
fn work_of_its_own_still_pending_keeps_the_item_back_until_it_is_over() {
    let mut f = last_turn();
    f.waiting_on_own = true;
    let (shown, aside) = left(&f, None);
    assert_eq!(shown, Value::Null);
    assert_eq!(aside["reason"], "limit");

    let later = Facts {
        turn_id: "t9",
        final_text: "The job is over.",
        plan_open: Some(3),
        ..Facts::default()
    };
    let (shown, gone) = left(&later, Some(&aside));
    assert_eq!((&shown, &gone), (&aside, &Value::Null));
}

#[test]
fn a_machine_turn_puts_the_item_aside_and_its_end_brings_it_back() {
    let meta: Meta = serde_json::from_value(json!({"attention": item()})).unwrap();
    let patch = attention_at_start(MACHINE, Some(&meta), NOW);
    assert_eq!(patch, [("attention", None), ("pausedAside", Some(item()))]);

    let mut f = Facts {
        turn_id: "t9",
        final_text: "The other job is green.",
        plan_open: Some(2),
        ..Facts::default()
    };
    assert_eq!(left(&f, Some(&item())), (item(), Value::Null), "as it was");
    f.plan_open = None;
    assert_eq!(left(&f, Some(&item())), (item(), Value::Null), "no plan");
    f.waiting_on_own = true;
    assert_eq!(left(&f, Some(&item())), (Value::Null, item()), "not yet");
    f.waiting_on_own = false;
    f.plan_open = Some(0);
    assert_eq!(left(&f, Some(&item())), (Value::Null, Value::Null), "done");
    f.plan_open = Some(2);
    f.scope_met = true;
    assert_eq!(left(&f, Some(&item())), (Value::Null, Value::Null), "met");
}

#[test]
fn a_question_asked_since_takes_its_place() {
    let f = Facts {
        turn_id: "t9",
        final_text: "It is red.\n\nShall I go ahead?",
        plan_open: Some(2),
        ..Facts::default()
    };
    let (shown, aside) = left(&f, Some(&item()));
    assert_eq!(shown["kind"], "prose-question");
    assert_eq!(aside, Value::Null);
}

#[test]
fn a_turn_somebody_wrote_for_ends_it() {
    let meta: Meta = serde_json::from_value(json!({"attention": item()})).unwrap();
    for (human, by_supervisor) in [(true, false), (true, true), (false, true)] {
        let start = TurnStart {
            human,
            by_supervisor,
        };
        let patch = attention_at_start(start, Some(&meta), NOW);
        assert!(patch.contains(&("pausedAside", None)), "{patch:?}");
    }
}

#[test]
fn a_question_is_not_kept_aside() {
    let asked = json!({"attention": {"kind": "prose-question", "excerpt": "q?"}});
    let meta: Meta = serde_json::from_value(asked).unwrap();
    let patch = attention_at_start(MACHINE, Some(&meta), NOW);
    assert_eq!(patch, [("attention", None)]);
}

#[test]
fn a_dropped_follow_up_is_said_at_once_or_after_the_running_turn() {
    let none = Meta::new();
    let raised = dropped("check the build", "t1", NOW);
    assert_eq!(raised["reason"], "dropped");
    assert!(
        raised["excerpt"]
            .as_str()
            .unwrap()
            .contains("check the build")
    );
    let at = |busy, meta: &Meta| marvin_sessions::attention::drop_patch(raised.clone(), busy, meta);
    assert_eq!(at(false, &none), Some(("attention", Some(raised.clone()))));
    assert_eq!(at(true, &none), Some(("pausedAside", Some(raised.clone()))));
    // What already waits for the user stays.
    let held: Meta = serde_json::from_value(json!({"attention": item()})).unwrap();
    assert_eq!(at(false, &held), None);
    let held: Meta = serde_json::from_value(json!({"pausedAside": item()})).unwrap();
    assert_eq!(at(true, &held), None);
}
