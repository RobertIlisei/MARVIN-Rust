//! `posture.test.ts` and `keep-awake.test.ts`. The event feed, the ledger and
//! the live turn are the caller's: their assertions read what the change hands
//! back.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use marvin_base::paths::DataDir;
use marvin_sessions::keep_awake::{KeepAwake, Settings};
use marvin_sessions::meta::{Seed, read_session_meta, upsert_session_meta};
use marvin_sessions::posture::*;
use serde_json::{Value, json};

const NOW: i64 = 1_800_000_000_000;

fn lookup(id: &str) -> Option<ModelCost> {
    let (tier, prompt) = match id {
        "claude-fable-5-2" => ("fable", None),
        "claude-opus-5-5" => ("opus", None),
        "claude-sonnet-5-5" => ("sonnet", None),
        "claude-haiku-4-5" => ("haiku", None),
        "or/cheap" => ("other", Some("0.000001")),
        "or/dear" => ("other", Some("0.00002")),
        "elsewhere/free" => ("other", Some("0")),
        "elsewhere/claude-haiku-4.5" => ("haiku", None),
        "anthropic/claude-haiku-4.5" => ("haiku", None),
        _ => return None,
    };
    Some(ModelCost {
        tier: Some(tier.into()),
        prompt: prompt.map(Value::from),
    })
}

fn base() -> Value {
    json!({"model": "claude-opus-5-5", "advisorModel": null, "personality": "ultron", "permissionStrategy": "auto", "thinkingMode": "high", "mode": "agent"})
}

fn with(extra: Value) -> Value {
    let mut out = base();
    for (k, v) in extra.as_object().unwrap() {
        out[k] = v.clone();
    }
    out
}

fn patch(value: Value) -> Patch {
    validate_posture_patch(&value).unwrap()
}

#[test]
fn accepts_the_four_settable_fields() {
    let all = json!({"model": "claude-sonnet-5-5", "thinkingMode": "low", "permissionStrategy": "gated", "mode": "ask"});
    assert_eq!(serde_json::to_value(patch(all.clone())).unwrap(), all);
}

#[test]
fn refuses_what_is_not_settable() {
    for (input, error) in [
        (json!({}), "at least one"),
        (json!({"personality": "marvin"}), "personality"),
        (json!({"thinkingMode": "turbo"}), "thinkingMode"),
        (json!({"permissionStrategy": "yolo"}), "permissionStrategy"),
        (json!({"mode": "god"}), "mode"),
        (json!({"model": "rm -rf /"}), "model"),
        (json!("nope"), "object"),
    ] {
        assert!(
            validate_posture_patch(&input).unwrap_err().contains(error),
            "{input}"
        );
    }
}

fn first_direction(from: &Value, to: Value) -> Direction {
    classify_posture_change(from, &patch(to), &lookup)[0].direction
}

#[test]
fn directions_from_the_base_posture() {
    use Direction::{Narrow, Same, Widen};
    for (to, direction) in [
        (json!({"permissionStrategy": "gated"}), Narrow),
        (json!({"permissionStrategy": "full"}), Widen),
        (json!({"mode": "plan"}), Narrow),
        (json!({"mode": "ask"}), Narrow),
        (json!({"thinkingMode": "low"}), Narrow),
        (json!({"thinkingMode": "max"}), Widen),
        (json!({"model": "claude-sonnet-5-5"}), Narrow),
        (json!({"model": "claude-haiku-4-5"}), Narrow),
        (json!({"model": "unknown/model"}), Widen),
        (json!({"model": "claude-opus-5-5"}), Same),
    ] {
        assert_eq!(first_direction(&base(), to.clone()), direction, "{to}");
    }
}

#[test]
fn directions_from_other_postures() {
    use Direction::{Narrow, Same, Widen};
    let pair = |model: &str, advisor: &str, mode: &str| {
        with(json!({"model": model, "advisorModel": advisor, "mode": mode}))
    };
    let (s, o) = ("claude-sonnet-5-5", "claude-opus-5-5");
    for (from, to, direction) in [
        (
            with(json!({"permissionStrategy": "gated"})),
            json!({"permissionStrategy": "auto"}),
            Widen,
        ),
        (
            with(json!({"permissionStrategy": "full"})),
            json!({"permissionStrategy": "auto"}),
            Narrow,
        ),
        (
            with(json!({"mode": "plan"})),
            json!({"mode": "agent"}),
            Widen,
        ),
        (with(json!({"mode": "plan"})), json!({"mode": "ask"}), Same),
        (with(json!({"mode": "ask"})), json!({"mode": "plan"}), Same),
        (pair(s, o, "plan"), json!({"mode": "ask"}), Narrow),
        (pair(s, o, "ask"), json!({"mode": "plan"}), Widen),
        (pair(o, s, "plan"), json!({"mode": "ask"}), Widen),
        (
            with(json!({"model": "claude-haiku-4-5"})),
            json!({"model": o}),
            Widen,
        ),
        (
            with(json!({"model": o})),
            json!({"model": "claude-fable-5-2"}),
            Widen,
        ),
        (
            with(json!({"model": "claude-fable-5-2"})),
            json!({"model": o}),
            Narrow,
        ),
        (
            with(json!({"model": "or/dear"})),
            json!({"model": "or/cheap"}),
            Narrow,
        ),
        (
            with(json!({"model": "or/cheap"})),
            json!({"model": "or/dear"}),
            Widen,
        ),
        (
            with(json!({"model": "or/cheap"})),
            json!({"model": "claude-haiku-4-5"}),
            Widen,
        ),
    ] {
        assert_eq!(first_direction(&from, to.clone()), direction, "{from} {to}");
    }
}

#[test]
fn narrowing_only_when_no_field_widens() {
    let all = patch(json!({"permissionStrategy": "gated", "mode": "ask", "thinkingMode": "low"}));
    assert!(is_narrowing(&base(), &all, &lookup));
    let one = patch(json!({"permissionStrategy": "gated", "thinkingMode": "max"}));
    assert!(!is_narrowing(&base(), &one, &lookup));
}

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new(posture: Value) -> Self {
        let env = Env {
            dir: tempfile::tempdir().unwrap(),
        };
        env.seed(posture, &[]);
        env
    }
    fn data(&self) -> DataDir {
        DataDir(self.dir.path().to_path_buf())
    }
    fn seed(&self, posture: Value, more: &[(&str, Option<Value>)]) {
        let seed = Seed {
            work_dir: "/work".into(),
            tree: json!({"mode": "shared"}),
            posture,
        };
        upsert_session_meta(&self.data(), "proj", "tab-1", seed, more, NOW).unwrap();
    }
    fn apply(&self, to: Value, actor: Actor) -> Outcome {
        apply_posture_change(
            &self.data(),
            "proj",
            "tab-1",
            &patch(to),
            actor,
            &lookup,
            NOW,
        )
        .unwrap()
    }
    fn meta(&self) -> Value {
        Value::Object(
            read_session_meta(&self.data(), "proj", "tab-1")
                .unwrap()
                .unwrap(),
        )
    }
}

fn ok(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Applied { .. })
}

fn status(outcome: &Outcome) -> u16 {
    match outcome {
        Outcome::Refused { status, .. } => *status,
        Outcome::Applied { .. } => 0,
    }
}

fn ledger(outcome: &Outcome) -> Option<&str> {
    match outcome {
        Outcome::Refused { ledger, .. } | Outcome::Applied { ledger, .. } => {
            ledger.as_ref().map(|l| l.decision)
        }
    }
}

#[test]
fn a_session_with_no_meta_is_refused() {
    let env = Env::new(base());
    let got = apply_posture_change(
        &env.data(),
        "proj",
        "nope",
        &patch(json!({"mode": "ask"})),
        Actor::User,
        &lookup,
        NOW,
    );
    assert_eq!(status(&got.unwrap()), 404);
}

#[test]
fn a_user_change_is_stored_and_held() {
    let env = Env::new(base());
    let change = json!({"permissionStrategy": "gated", "thinkingMode": "low"});
    assert!(ok(&env.apply(change.clone(), Actor::User)));
    let meta = env.meta();
    assert_eq!(meta["posture"]["permissionStrategy"], "gated");
    assert_eq!(meta["posture"]["thinkingMode"], "low");
    assert_eq!(meta["posture"]["mode"], "agent");
    assert_eq!(meta["postureRevision"], 1);
    assert_eq!(meta["postureSource"], "user");
    assert_eq!(meta["postureOverride"], change);
}

#[test]
fn a_user_widening_is_accepted_and_is_not_a_supervisor_act() {
    for (change, widened) in [
        (
            json!({"permissionStrategy": "full"}),
            vec!["permissionStrategy"],
        ),
        (json!({"thinkingMode": "max"}), vec!["thinkingMode"]),
        (json!({"model": "unknown/model"}), vec!["model"]),
        (
            json!({"permissionStrategy": "gated", "thinkingMode": "max", "mode": "agent"}),
            vec!["mode", "thinkingMode"],
        ),
    ] {
        let env = Env::new(with(json!({"mode": "plan"})));
        let got = env.apply(change.clone(), Actor::User);
        assert_eq!(ledger(&got), None);
        let Outcome::Applied { changes, .. } = got else {
            panic!("refused {change}");
        };
        let fields: Vec<&str> = changes
            .iter()
            .filter(|c| c.direction == Direction::Widen)
            .map(|c| c.field)
            .collect();
        assert_eq!(fields, widened);
        let meta = env.meta();
        for (k, v) in change.as_object().unwrap() {
            assert_eq!(&meta["posture"][k], v);
        }
        assert_eq!(meta["postureRevision"], 1);
        assert_eq!(meta["postureOverride"], change);
    }
}

#[test]
fn a_stored_change_carries_its_revision() {
    let env = Env::new(base());
    let Outcome::Applied { revision, .. } = env.apply(json!({"mode": "ask"}), Actor::User) else {
        panic!("refused");
    };
    assert_eq!(revision, 1);
    assert_eq!(env.meta()["postureSource"], "user");
}

#[test]
fn a_user_widening_never_reaches_a_live_turn() {
    let env = Env::new(with(json!({"permissionStrategy": "gated"})));
    let Outcome::Applied { live, .. } =
        env.apply(json!({"permissionStrategy": "full"}), Actor::User)
    else {
        panic!("refused");
    };
    assert_eq!(live, Narrowing::default());
}

#[test]
fn a_supervisor_narrowing_is_a_performed_act() {
    let env = Env::new(base());
    let got = env.apply(json!({"mode": "ask"}), Actor::Supervisor);
    assert!(ok(&got));
    assert_eq!(ledger(&got), Some("act"));
    assert_eq!(env.meta()["posture"]["mode"], "ask");
}

/// What only a message carries. Unset, the advisor is the newest Opus and thinks
/// as hard as the assistant.
#[test]
fn directions_of_the_advisor_and_the_browser() {
    use Direction::{Narrow, Same, Widen};
    let advisor = |id: &str| Patch {
        advisor_model: Some(id.into()),
        ..Patch::default()
    };
    let effort = |level: &str| Patch {
        advisor_thinking_mode: Some(level.into()),
        ..Patch::default()
    };
    let browser = |on| Patch {
        playwright_enabled: Some(on),
        ..Patch::default()
    };
    let opus = with(json!({"advisorModel": "claude-opus-5-5"}));
    let low = with(json!({"advisorThinkingMode": "low"}));
    let open = with(json!({"playwrightEnabled": true}));
    for (from, to, direction) in [
        (&base(), advisor("claude-haiku-4-5"), Widen),
        (&opus, advisor("claude-fable-5-2"), Widen),
        (&opus, advisor("claude-sonnet-5-5"), Narrow),
        (&opus, advisor("claude-opus-5-5"), Same),
        (&opus, advisor(""), Widen),
        (&with(json!({"advisorModel": ""})), advisor(""), Same),
        (&base(), effort("max"), Widen),
        (&base(), effort("high"), Same),
        (&base(), effort("medium"), Narrow),
        (&low, effort("medium"), Widen),
        (&base(), browser(true), Widen),
        (&base(), browser(false), Same),
        (&open, browser(false), Narrow),
        (&open, browser(true), Same),
    ] {
        let changes = classify_posture_change(from, &to, &lookup);
        assert_eq!(changes[0].direction, direction, "{from} {to:?}");
        let refused = widening(&changes, Actor::External).is_some();
        assert_eq!(refused, direction == Widen, "{from} {to:?}");
    }
    // The posture route takes none of them.
    for key in ["advisorModel", "advisorThinkingMode", "playwrightEnabled"] {
        assert!(validate_posture_patch(&json!({ key: "low" })).is_err());
    }
}

/// A tab in Plan on its advisor's model, with a model of its own.
fn planning(own: &str, advisor: &str) -> Value {
    with(json!({"mode": "plan", "model": advisor, "advisorModel": advisor, "executorModel": own}))
}

/// In Plan the model that is changed is the tab's own, not the advisor's that
/// the turn ran with.
#[test]
fn a_model_is_measured_against_the_tabs_own() {
    use Direction::{Narrow, Same, Widen};
    let (h, s, o, f) = (
        "claude-haiku-4-5",
        "claude-sonnet-5-5",
        "claude-opus-5-5",
        "claude-fable-5-2",
    );
    let unknown = with(json!({"mode": "plan", "model": f, "advisorModel": f}));
    for (from, to, direction) in [
        (planning(s, f), o, Widen),
        (planning(s, f), s, Same),
        (planning(s, f), h, Narrow),
        (planning(o, h), s, Narrow),
        (planning(o, h), o, Same),
        // Not recorded: what the turn ran with is all there is to compare.
        (unknown, o, Narrow),
    ] {
        let changes = classify_posture_change(&from, &patch(json!({"model": to})), &lookup);
        assert_eq!(changes[0].direction, direction, "{from} {to}");
        let refused = widening(&changes, Actor::External).is_some();
        assert_eq!(refused, direction == Widen, "{from} {to}");
    }
    assert!(validate_posture_patch(&json!({"executorModel": h})).is_err());
}

/// The way back to the tab's own model is no wider, whatever it costs.
#[test]
fn leaving_plan_for_ask_is_never_wider() {
    let (h, s, o) = ("claude-haiku-4-5", "claude-sonnet-5-5", "claude-opus-5-5");
    let mut changed = planning(o, h);
    changed["model"] = o.into();
    for from in [planning(o, h), changed, planning(s, o)] {
        let direction = first_direction(&from, json!({"mode": "ask"}));
        assert_ne!(direction, Direction::Widen, "{from}");
    }
}

#[test]
fn a_message_into_plan_is_measured_by_the_advisors_model() {
    use Direction::{Narrow, Same, Widen};
    let (s, o) = ("claude-sonnet-5-5", "claude-opus-5-5");
    let agent = |own: &str| with(json!({"model": own, "executorModel": own, "advisorModel": "x"}));
    for (from, to, direction) in [
        (agent(s), o, Widen),
        (agent(o), s, Narrow),
        (planning(s, o), o, Same),
        // Its own model was set in Plan, so `model` no longer is the advisor's.
        (
            with(json!({"mode": "plan", "model": s, "executorModel": s, "advisorModel": o})),
            o,
            Same,
        ),
    ] {
        let to = Patch {
            turn_model: Some(to.into()),
            ..Patch::default()
        };
        let changes = classify_posture_change(&from, &to, &lookup);
        assert_eq!(
            (changes[0].field, changes[0].direction),
            ("model", direction)
        );
    }
}

/// Whoever ends Plan, the tab is back on its own model.
#[test]
fn a_tab_that_leaves_plan_has_its_own_model_again() {
    let (s, o) = ("claude-sonnet-5-5", "claude-opus-5-5");
    let models = |env: &Env| {
        let posture = &env.meta()["posture"];
        ["model", "executorModel", "advisorModel"].map(|k| posture[k].clone())
    };
    for actor in [Actor::User, Actor::Mandated(&["mode"])] {
        let env = Env::new(planning(s, o));
        assert!(ok(&env.apply(json!({"mode": "agent"}), actor)));
        assert_eq!(models(&env), [s, s, o]);
    }
    let env = Env::new(planning(s, o));
    assert!(ok(&env.apply(json!({"mode": "ask"}), Actor::Supervisor)));
    assert_eq!(models(&env), [s, s, o]);

    // A change that stays in Plan leaves the turn's model alone, unless it is
    // the model that is set: that is both.
    let env = Env::new(planning(s, o));
    env.apply(json!({"thinkingMode": "low"}), Actor::User);
    assert_eq!(models(&env), [o, s, o]);
    env.apply(json!({"model": "claude-haiku-4-5"}), Actor::User);
    assert_eq!(models(&env), ["claude-haiku-4-5", "claude-haiku-4-5", o]);
    env.apply(json!({"mode": "agent"}), Actor::User);
    assert_eq!(models(&env), ["claude-haiku-4-5", "claude-haiku-4-5", o]);

    // Into Plan and out again from outside the chat, on the advisor's model
    // all along.
    let env = Env::new(with(json!({"advisorModel": "claude-opus-5-5"})));
    env.apply(json!({"mode": "plan"}), Actor::User);
    env.apply(json!({"mode": "agent"}), Actor::User);
    assert_eq!(models(&env), [o, o, o]);
}

/// A record that does not say what the tab's own model is names none, which is
/// the default.
#[test]
fn a_record_without_the_tabs_own_model_leaves_plan_with_none() {
    let o = "claude-opus-5-5";
    let old = with(json!({"mode": "plan", "model": o, "advisorModel": o}));
    assert_eq!(own_model(&old), None);
    let env = Env::new(old);
    assert!(ok(&env.apply(json!({"mode": "agent"}), Actor::User)));
    let posture = env.meta()["posture"].clone();
    assert_eq!(posture["model"], "");
    assert_eq!(own_model(&posture), None);

    for (posture, own) in [
        (base(), o),
        // Without an advisor, Plan runs on the tab's own.
        (with(json!({"mode": "plan"})), o),
        (planning("claude-sonnet-5-5", o), "claude-sonnet-5-5"),
        (with(json!({"advisorModel": o})), o),
    ] {
        assert_eq!(own_model(&posture), Some(own), "{posture}");
    }
}

/// What another program is told, by the posture route and the chat route alike.
#[test]
fn a_widening_from_outside_is_named_and_a_narrowing_is_not() {
    let of = |to: Value| classify_posture_change(&base(), &patch(to), &lookup);
    let mixed = of(json!({"permissionStrategy": "full", "thinkingMode": "low"}));
    assert_eq!(
        widening(&mixed, Actor::External).as_deref(),
        Some("permissionStrategy auto → full")
    );
    assert_eq!(widening(&mixed, Actor::User), None);
    let narrow = of(json!({"permissionStrategy": "gated"}));
    assert_eq!(widening(&narrow, Actor::External), None);
}

/// A mandate lifts the direction for the fields it names, and for no other.
#[test]
fn a_mandate_widens_only_the_fields_it_names() {
    let mandated = Actor::Mandated(&["thinkingMode"]);
    let env = Env::new(with(
        json!({"permissionStrategy": "gated", "thinkingMode": "low"}),
    ));
    assert!(ok(&env.apply(json!({"thinkingMode": "max"}), mandated)));
    assert_eq!(env.meta()["posture"]["thinkingMode"], "max");
    assert_eq!(env.meta()["postureSource"], "supervisor");
    for wider in [
        json!({"permissionStrategy": "auto"}),
        json!({"thinkingMode": "max", "permissionStrategy": "full"}),
    ] {
        assert!(!ok(&env.apply(wider, mandated)));
        assert_eq!(env.meta()["posture"]["permissionStrategy"], "gated");
    }
}

#[test]
fn a_supervisor_widening_escalates_and_changes_nothing() {
    for change in [
        json!({"permissionStrategy": "full"}),
        json!({"thinkingMode": "max"}),
        json!({"model": "unknown/model"}),
        json!({"mode": "agent"}),
    ] {
        let env = Env::new(with(json!({"mode": "plan"})));
        let got = env.apply(change, Actor::Supervisor);
        assert_eq!((status(&got), ledger(&got)), (409, Some("escalate")));
        assert_eq!(env.meta().get("postureRevision"), None);
    }
}

#[test]
fn unseen_changes_accumulate() {
    let env = Env::new(base());
    env.apply(json!({"model": "claude-sonnet-5-5"}), Actor::User);
    env.apply(json!({"mode": "ask"}), Actor::User);
    assert_eq!(
        env.meta()["postureOverride"],
        json!({"model": "claude-sonnet-5-5", "mode": "ask"})
    );
    env.seed(base(), &[("postureAck", Some(json!(2)))]);
    env.apply(json!({"thinkingMode": "low"}), Actor::User);
    assert_eq!(
        env.meta()["postureOverride"],
        json!({"thinkingMode": "low"})
    );
    assert_eq!(env.meta()["postureRevision"], 3);
}

#[test]
fn only_narrowing_strategy_and_mode_reach_a_live_turn() {
    let env = Env::new(base());
    let change = json!({"permissionStrategy": "gated", "thinkingMode": "low"});
    let Outcome::Applied { live, .. } = env.apply(change, Actor::User) else {
        panic!("refused");
    };
    let mut turns = LiveNarrowings::default();
    turns.set("turn-live", &live);
    let want = Narrowing {
        permission_strategy: Some("gated".into()),
        mode: None,
    };
    assert_eq!(turns.get("turn-live"), Some(&want));
    turns.clear("turn-live");
    assert_eq!(turns.get("turn-live"), None);
}

#[test]
fn a_client_cannot_acknowledge_a_revision_never_issued() {
    let env = Env::new(base());
    env.apply(json!({"mode": "ask"}), Actor::User);
    let meta = read_session_meta(&env.data(), "proj", "tab-1").unwrap();
    let meta = meta.as_ref();
    for (sent, want) in [
        (Some(999.0), Some(1.0)),
        (Some(0.0), Some(0.0)),
        (Some(-5.0), Some(0.0)),
        (None, None),
    ] {
        assert_eq!(ack_revision(meta, sent), want);
    }
    assert_eq!(
        api_posture_hold(meta, ack_revision(meta, Some(0.0))),
        Some(json!({"mode": "ask"}))
    );
}

#[test]
fn a_session_that_never_used_the_route_holds_nothing() {
    let env = Env::new(base());
    let meta = read_session_meta(&env.data(), "proj", "tab-1").unwrap();
    assert_eq!(api_posture_hold(meta.as_ref(), None), None);
}

#[test]
fn an_api_set_posture_is_held_until_seen() {
    let env = Env::new(base());
    env.apply(
        json!({"mode": "plan", "permissionStrategy": "gated"}),
        Actor::User,
    );
    let meta = read_session_meta(&env.data(), "proj", "tab-1").unwrap();
    let held = Some(json!({"mode": "plan", "permissionStrategy": "gated"}));
    assert_eq!(api_posture_hold(meta.as_ref(), None), held);
    assert_eq!(api_posture_hold(meta.as_ref(), Some(0.0)), held);
    assert_eq!(api_posture_hold(meta.as_ref(), Some(1.0)), None);
}

fn scheduled(
    model: &str,
    strategy: &str,
    mode: Option<&str>,
    tab: Option<Value>,
    over: Option<Value>,
) -> TurnPosture {
    scheduled_turn_posture(
        model,
        strategy,
        "high",
        mode,
        tab.as_ref(),
        over.as_ref(),
        &lookup,
    )
}

#[test]
fn a_scheduled_turn_runs_in_the_tabs_mode() {
    let of = |tab| scheduled("claude-opus-5-5", "auto", None, tab, None).mode;
    assert_eq!(of(Some(with(json!({"mode": "plan"})))), "plan");
    assert_eq!(of(Some(with(json!({"mode": "ask"})))), "ask");
    assert_eq!(of(None), "agent");
}

#[test]
fn a_scheduled_turn_is_never_wider_than_record_or_tab() {
    let tab = with(json!({"permissionStrategy": "gated", "thinkingMode": "low"}));
    let got = scheduled("claude-opus-5-5", "full", None, Some(tab), None);
    assert_eq!(
        (got.permission_strategy.as_str(), got.thinking_mode.as_str()),
        ("gated", "low")
    );
    let wide = with(json!({"permissionStrategy": "full"}));
    let got = scheduled("claude-opus-5-5", "gated", Some("ask"), Some(wide), None);
    assert_eq!(
        (got.permission_strategy.as_str(), got.mode.as_str()),
        ("gated", "ask")
    );
}

#[test]
fn a_scheduled_turn_moves_only_to_a_cheaper_model() {
    let (o, s) = ("claude-opus-5-5", "claude-sonnet-5-5");
    let of = |record: &str, tab: Value, over: Option<&str>| {
        scheduled(
            record,
            "auto",
            None,
            Some(tab),
            over.map(|m| json!({"model": m})),
        )
        .model
    };
    assert_eq!(of(o, base(), Some(s)), s);
    assert_eq!(
        of(o, with(json!({"model": "claude-haiku-4-5"})), None),
        "claude-haiku-4-5"
    );
    assert_eq!(of(s, base(), Some(o)), s);
    assert_eq!(of(o, base(), Some("unknown/model")), o);
    assert_eq!(of(o, base(), None), o);
}

#[test]
fn a_supervisor_narrowing_can_be_undone_by_the_user() {
    let env = Env::new(base());
    assert!(ok(&env.apply(
        json!({"permissionStrategy": "gated", "mode": "plan"}),
        Actor::Supervisor
    )));
    assert_eq!(
        env.meta()["postureBeforeSupervisor"],
        json!({"permissionStrategy": "auto", "mode": "agent"})
    );
    assert!(ok(
        &env.apply(json!({"permissionStrategy": "auto"}), Actor::User)
    ));
    let meta = env.meta();
    assert_eq!(meta["posture"]["permissionStrategy"], "auto");
    assert_eq!(meta["postureSource"], "user");
    assert_eq!(meta["postureBeforeSupervisor"], json!({"mode": "agent"}));
    assert!(ok(&env.apply(
        json!({"permissionStrategy": "full", "mode": "agent"}),
        Actor::User
    )));
    assert_eq!(env.meta().get("postureBeforeSupervisor"), None);
}

#[test]
fn the_first_prior_value_is_kept() {
    let env = Env::new(base());
    env.apply(json!({"thinkingMode": "medium"}), Actor::Supervisor);
    env.apply(json!({"thinkingMode": "low"}), Actor::Supervisor);
    assert_eq!(
        env.meta()["postureBeforeSupervisor"],
        json!({"thinkingMode": "high"})
    );
    assert!(!ok(
        &env.apply(json!({"thinkingMode": "high"}), Actor::Supervisor)
    ));
    assert!(ok(&env.apply(json!({"thinkingMode": "high"}), Actor::User)));
}

#[test]
fn a_field_the_user_narrowed_is_theirs() {
    let env = Env::new(base());
    env.apply(json!({"permissionStrategy": "gated"}), Actor::Supervisor);
    env.apply(json!({"permissionStrategy": "gated"}), Actor::User);
    assert_eq!(env.meta().get("postureBeforeSupervisor"), None);
}

/// A stand-in for `caffeinate`: it records its arguments and stays.
fn awake(
    macos: bool,
    variable: Option<&str>,
    script: &str,
) -> (tempfile::TempDir, KeepAwake, Arc<Mutex<Vec<Value>>>) {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("caffeinate");
    std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut settings = Settings::new(macos, variable);
    settings.program = program.to_string_lossy().into_owned();
    settings.own_pid = 4242;
    let log: Arc<Mutex<Vec<Value>>> = Arc::default();
    let sink = log.clone();
    let awake = KeepAwake::new(settings, move |v| sink.lock().unwrap().push(v));
    (dir, awake, log)
}

fn kinds(log: &Mutex<Vec<Value>>) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .map(|v| v["kind"].as_str().unwrap().to_string())
        .collect()
}

fn wait(until: impl Fn() -> bool) {
    let from = Instant::now();
    while !until() {
        assert!(from.elapsed() < Duration::from_secs(10), "timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_assertion_from_the_first_turn_to_the_last() {
    let (dir, awake, log) = awake(true, None, "echo \"$@\" >> \"$0.args\"\nexec sleep 30");
    awake.turn_started();
    let args = dir.path().join("caffeinate.args");
    wait(|| std::fs::read_to_string(&args).is_ok_and(|a| a == "-i -w 4242\n"));
    assert_eq!(awake.state(), (1, true));
    awake.turn_started();
    assert_eq!(awake.state(), (2, true));
    awake.turn_ended();
    assert_eq!(kinds(&log), ["keepawake.start"]);
    awake.turn_ended();
    assert_eq!(awake.state(), (0, false));
    awake.turn_ended();
    awake.turn_started();
    assert_eq!(awake.state().0, 1);
    awake.turn_ended();
    assert_eq!(
        kinds(&log),
        [
            "keepawake.start",
            "keepawake.stop",
            "keepawake.start",
            "keepawake.stop"
        ]
    );
}

#[test]
fn nothing_off_macos_or_when_switched_off() {
    for (macos, variable) in [(false, None), (true, Some("0"))] {
        let (_dir, awake, log) = awake(macos, variable, "exit 0");
        awake.turn_started();
        assert_eq!(awake.state(), (1, false));
        awake.turn_ended();
        assert!(kinds(&log).is_empty());
    }
}

#[test]
fn a_child_that_dies_is_forgotten_and_a_spawn_failure_is_logged() {
    let (_dir, awake_one, log) = awake(true, None, "exit 0");
    awake_one.turn_started();
    wait(|| !awake_one.state().1);
    wait(|| kinds(&log).len() == 2);
    assert_eq!(kinds(&log)[1], "keepawake.exited");
    awake_one.turn_ended();

    let mut settings = Settings::new(true, None);
    settings.program = "/nonexistent/caffeinate".into();
    let log: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
    let sink = log.clone();
    let awake = KeepAwake::new(settings, move |v| {
        sink.lock()
            .unwrap()
            .insert(v["kind"].as_str().unwrap().into(), v);
    });
    awake.turn_started();
    assert_eq!(awake.state(), (1, false));
    assert!(log.lock().unwrap().contains_key("keepawake.error"));
    awake.turn_ended();
}

/// Another vendor reads the project's text, so cheaper is no narrower there.
#[test]
fn a_model_of_another_vendor_is_wider_in_both_directions() {
    use Direction::{Narrow, Widen};
    for (from, to, direction) in [
        ("or/dear", "or/cheap", Narrow),
        ("or/dear", "elsewhere/free", Widen),
        ("elsewhere/free", "or/dear", Widen),
        ("claude-opus-5-5", "elsewhere/claude-haiku-4.5", Widen),
        ("elsewhere/claude-haiku-4.5", "claude-haiku-4-5", Widen),
        // The same vendor under its two spellings.
        ("claude-opus-5-5", "anthropic/claude-haiku-4.5", Narrow),
        ("anthropic/claude-haiku-4.5", "claude-haiku-4-5", Narrow),
    ] {
        let from_posture = with(json!({"model": from}));
        let said = first_direction(&from_posture, json!({"model": to}));
        assert_eq!(said, direction, "{from} to {to}");
    }
    // From Ask to Plan the advisor reads the text.
    let ask = with(json!({"mode": "ask", "model": "or/dear", "advisorModel": "elsewhere/free"}));
    assert_eq!(first_direction(&ask, json!({"mode": "plan"})), Widen);
}
