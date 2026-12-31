//! `supervisor-loop.test.ts`, `supervisor-m4-loop.test.ts`,
//! `supervisor-m5-loop.test.ts`, `supervisor-attention-loop.test.ts` and the
//! retry case 447 of `supervisor-m7-cards.test.ts`.
//!
//! The runtime runs on a real engine whose feed gets the events the original's
//! tests emit; the model's turn is replaced, as the original replaces
//! `runWake`, and the clock of the timers is paused. What a tab is like is read
//! from what is stored, so a test stores it.

#![allow(clippy::unwrap_used)]

mod engine_world;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use engine_world::*;
use marvin_supervisor::Loop;
use marvin_supervisor::dispatch::{Abort, WakeResult};
use marvin_supervisor::inbox::{Draft, build_raw_act};
use marvin_supervisor::verbs::Verbs;
use marvin_turns::answer::Hand;
use marvin_turns::confirms::{Card, Rule};
use marvin_turns::host::BoxFuture;
use marvin_turns::registry::{Event, Kind, LiveTurn, NewTurn};
use serde_json::{Value, json};
use tokio::sync::Notify;

const DEBOUNCE: u64 = 5_000;
const IDLE: u64 = 60_000;
const SILENT: u64 = 600_000;
const MINUTE: i64 = 60_000;
const SCOPE_AT: &str = "2026-11-02T10:00:00.000Z";
const DB: &str = "Which database should the billing tables use?";

#[derive(Default)]
struct Model {
    wakes: Mutex<Vec<(Vec<Value>, Abort)>>,
    /// The wake that came as far as the model.
    reached: Mutex<Option<Value>>,
    hold: Mutex<bool>,
    release: Notify,
    fail: Mutex<bool>,
    /// What the stand-in calls through the verbs before it ends.
    calls: Mutex<Vec<(&'static str, Value)>>,
}

struct Lab {
    w: World,
    model: Arc<Model>,
}

impl Lab {
    /// On, with `tab-1` and `tab-2` delegated at answer-questions.
    fn new() -> Self {
        let lab = Self::unstarted();
        lab.w
            .start_supervisor(json!({"charter": "Postgres, not SQLite.", "delegations": [
            {"sessionId": "tab-1", "level": "answer-questions"},
            {"sessionId": "tab-2", "level": "answer-questions"}]}));
        lab.quick();
        lab.w.runtime.ensure();
        lab
    }

    fn unstarted() -> Self {
        let w = World::new(scripts(json!([])));
        for tab in ["tab-1", "tab-2", "tab-3", "tab-off"] {
            w.tab(tab, "gated");
        }
        Self::over(w)
    }

    /// The engine starts again over the same files.
    fn restarted(self) -> Self {
        let lab = Self::over(self.w.restarted());
        lab.quick();
        lab.w.runtime.ensure();
        lab
    }

    fn quick(&self) {
        self.w.state_edit(|s| {
            s["caps"]["debounceMs"] = DEBOUNCE.into();
            s["caps"]["idleMs"] = IDLE.into();
            s["caps"]["silentMs"] = SILENT.into();
        });
    }

    fn over(w: World) -> Self {
        let model = Arc::new(Model::default());
        let m = model.clone();
        w.runtime.stand_in_for_wakes(Box::new(
            move |items, verbs: Arc<Verbs>, abort| -> BoxFuture<'static, WakeResult> {
                let m = m.clone();
                Box::pin(async move {
                    *m.reached.lock().unwrap() = verbs.cx.wake_id.as_deref().map(Value::from);
                    m.wakes.lock().unwrap().push((items, abort));
                    if *m.hold.lock().unwrap() {
                        m.release.notified().await;
                    }
                    let calls: Vec<_> = m.calls.lock().unwrap().drain(..).collect();
                    for (verb, args) in calls {
                        verbs.call(verb, &args).await;
                    }
                    let ok = !*m.fail.lock().unwrap();
                    WakeResult {
                        ok,
                        cost_usd: 0.0,
                        session: None,
                        error: (!ok).then(|| "model overloaded".into()),
                    }
                })
            },
        ));
        Self { w, model }
    }

    /// The timers' clock moves; what a wake reads from the disk and from git
    /// takes real time, so the runtime is given some.
    async fn settle(&self, ms: u64) {
        self.breathe().await;
        tokio::time::sleep(Duration::from_millis(ms)).await;
        self.breathe().await;
    }

    async fn breathe(&self) {
        let start = std::time::Instant::now();
        let mut turns = 0;
        while turns < 150 || (self.on_its_way() && start.elapsed() < Duration::from_secs(20)) {
            std::thread::sleep(Duration::from_millis(1));
            tokio::task::yield_now().await;
            turns += 1;
        }
    }

    /// A wake that began and is not at rest: its packet is still being read, or
    /// the model that nothing holds has not ended. A busy Mac takes longer to
    /// start git than any fixed time.
    fn on_its_way(&self) -> bool {
        let now = self.w.runtime.snapshot(PROJECT)["currentWake"]["wakeId"].clone();
        let reached = self.model.reached.lock().unwrap().as_ref() == Some(&now);
        now.is_string() && !(reached && *self.model.hold.lock().unwrap())
    }

    /// The wall clock, which the limits of a reason are counted on.
    fn later(&self, ms: i64) {
        self.w
            .ahead
            .0
            .fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
    }

    fn now(&self) -> String {
        let ahead = self.w.ahead.0.load(std::sync::atomic::Ordering::SeqCst);
        marvin_base::js::iso(marvin_base::js::now_ms() + ahead)
    }

    /// Git takes real time while the timers' clock stands still.
    async fn soon(&self, what: &str, done: impl Fn() -> bool) {
        let start = std::time::Instant::now();
        while !done() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "never: {what}\n{}",
                self.w.dump()
            );
            std::thread::sleep(Duration::from_millis(1));
            tokio::task::yield_now().await;
        }
    }

    fn waits(&self) -> u64 {
        self.w.runtime.snapshot(PROJECT)["queuedEvents"]
            .as_u64()
            .unwrap()
    }

    /// The tab falls silent; the timers go to the look at its tree and no
    /// further, and something is found.
    async fn found_silent(&self, tab: &str) {
        self.ended(tab, "human");
        self.settle(SILENT).await;
        self.soon("a silent tab is found", || self.waits() == 1)
            .await;
    }

    /// `tab-1` in a worktree of its own, with `commits` on its branch.
    fn own_tree(&self, commits: usize) -> std::path::PathBuf {
        let repo = self.w.repo();
        let path = repo.join(".marvin/worktrees/one");
        let shown = path.display().to_string();
        git(&repo, &["worktree", "add", "-q", "-b", "side", &shown]);
        for n in 0..commits {
            std::fs::write(path.join(format!("part{n}.txt")), "made up\n").unwrap();
            git(&path, &["add", "."]);
            git(&path, &["commit", "-qm", "part"]);
        }
        let tree = json!({"mode": "worktree", "path": shown, "branch": "side", "base": "main"});
        self.meta("tab-1", &[("tree", Some(tree))]);
        path
    }

    fn merge_record(&self, record: Value) {
        self.w
            .supervisor
            .update_merge(PROJECT, "branch", |m| {
                m["branches"] = json!([record]);
                Ok(())
            })
            .unwrap();
    }

    /// One wake's items as `trigger:toolUseId`, or the trigger alone.
    fn wakes(&self) -> Vec<Vec<String>> {
        self.model
            .wakes
            .lock()
            .unwrap()
            .iter()
            .map(|(items, _)| {
                items
                    .iter()
                    .map(|i| {
                        let trigger = i["trigger"].as_str().unwrap_or_default();
                        match i["toolUseId"].as_str().filter(|t| !t.is_empty()) {
                            Some(t) => format!("{trigger}:{t}"),
                            None => trigger.to_string(),
                        }
                    })
                    .collect()
            })
            .collect()
    }

    fn emit(&self, name: &'static str, data: Value) {
        let mut data = data;
        data["projectId"] = PROJECT.into();
        self.w.engine.turns.announce(Event {
            name,
            data: Arc::new(data),
        });
    }

    fn ended(&self, tab: &str, kind: &str) {
        self.emit(
            "turn.ended",
            json!({"marvinSessionId": tab, "turnId": format!("turn-{tab}"),
                "outcome": "completed", "kind": kind}),
        );
    }

    fn registered(&self, tab: &str, turn: &str, kind: &str) {
        self.emit(
            "turn.registered",
            json!({"marvinSessionId": tab, "turnId": turn, "kind": kind}),
        );
    }

    fn meta(&self, tab: &str, patch: &[(&str, Option<Value>)]) {
        self.w.tab_with(tab, "gated", patch);
    }

    fn scope_met(&self, tab: &str) {
        self.meta(tab, &[("scopeMetAt", Some(SCOPE_AT.into()))]);
    }

    fn plan(&self, tab: &str, done: usize, total: usize, at: &str) {
        let steps: Vec<Value> = (0..total)
            .map(|n| json!({"status": if n < done { "completed" } else { "pending" }}))
            .collect();
        marvin_notes::plans::state::write_plan_state(
            &self.w.engine.data,
            PROJECT,
            tab,
            &json!({"activePlanId": "p", "lastTodoAt": at, "plans": [{"id": "p", "steps": steps}]}),
        )
        .unwrap();
    }

    fn attention(&self, tab: &str, since: Option<&str>) {
        let value = since.map(|at| json!({"kind": "chain-cap", "since": at, "detail": "d"}));
        self.meta(tab, &[("attention", value)]);
    }

    /// A card the tab's turn waits on. The receiver keeps it open.
    fn card(&self, tab: &str, id: &str, tool: &str, rule: Rule, input: Value) -> Box<dyn Send> {
        Box::new(self.w.engine.confirms.ask(Card {
            turn: format!("turn-{tab}"),
            tool_use: id.into(),
            tool_name: tool.into(),
            input,
            raised_by: Some(rule),
            timeout: None,
            timeout_message: None,
        }))
    }

    fn announce_card(&self, tab: &str, id: &str, tool: &str) {
        self.emit(
            "confirm.pending",
            json!({"marvinSessionId": tab, "turnId": format!("turn-{tab}"), "toolUseId": id,
                "toolName": tool}),
        );
    }

    /// A question of the tab's, asked and announced.
    fn asks(&self, tab: &str, id: &str) -> Box<dyn Send> {
        let card = self.card(
            tab,
            id,
            "AskUserQuestion",
            Rule::AskUserQuestion,
            json!({"questions": [{"question": DB, "header": "Database", "multiSelect": false,
                "options": [{"label": "Postgres"}, {"label": "SQLite"}]}]}),
        );
        self.announce_card(tab, id, "AskUserQuestion");
        card
    }

    fn resolved(&self, tab: &str, id: &str) {
        self.w.engine.confirms.clear(&format!("turn-{tab}"));
        self.emit(
            "confirm.resolved",
            json!({"marvinSessionId": tab, "turnId": format!("turn-{tab}"), "toolUseId": id,
                "decision": "allow"}),
        );
    }

    fn live(&self, tab: &str) -> Arc<LiveTurn> {
        self.w.engine.turns.register(NewTurn {
            turn: format!("turn-{tab}"),
            session: tab.into(),
            project: PROJECT.into(),
            kind: Kind::Human,
            by_supervisor: false,
            external: false,
        })
    }

    fn apply(&self, action: Value) {
        let mut body = action;
        body["projectId"] = PROJECT.into();
        self.w
            .supervisor
            .apply_action(&body, Some(&self.w.token))
            .unwrap();
    }

    fn ledger(&self, pick: impl Fn(&Value) -> bool) -> Vec<Value> {
        self.w.ledger().into_iter().filter(|l| pick(l)).collect()
    }
}

macro_rules! paused {
    ($name:ident, $body:expr) => {
        #[tokio::test(flavor = "current_thread", start_paused = true)]
        async fn $name() {
            let run: fn() -> BoxFuture<'static, ()> = || Box::pin($body);
            run().await;
        }
    };
}

// ── supervisor-loop ─────────────────────────────────────────────────────────

paused!(one_question_is_one_wake_after_the_debounce, async {
    let lab = Lab::new();
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE - 100).await;
    assert!(lab.wakes().is_empty());
    lab.settle(200).await;
    assert_eq!(lab.wakes(), [["question:q1"]]);
});

paused!(confirms_strangers_and_itself_wake_nothing, async {
    let lab = Lab::new();
    let _c = lab.card("tab-1", "c1", "Bash", Rule::Gated, json!({"command": "ls"}));
    lab.announce_card("tab-1", "c1", "Bash");
    let _off = lab.asks("tab-off", "q-off");
    let own = lab.w.supervisor.state(PROJECT)["supervisorSessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let _own = lab.asks(&own, "q-own");
    lab.settle(DEBOUNCE * 2).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
});

paused!(two_tabs_are_coalesced_into_one_wake, async {
    let lab = Lab::new();
    let _a = lab.asks("tab-1", "q1");
    lab.settle(1000).await;
    let _b = lab.asks("tab-2", "q2");
    lab.settle(DEBOUNCE).await;
    assert_eq!(lab.wakes(), [["question:q1", "question:q2"]]);
});

paused!(a_question_answered_before_the_wake_is_dropped, async {
    let lab = Lab::new();
    let _q = lab.asks("tab-1", "q1");
    lab.settle(100).await;
    lab.resolved("tab-1", "q1");
    lab.settle(DEBOUNCE * 2).await;
    assert!(lab.wakes().is_empty());
});

paused!(what_arrives_during_a_wake_reaches_the_next, async {
    let lab = Lab::new();
    *lab.model.hold.lock().unwrap() = true;
    let _a = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
    let _b = lab.asks("tab-2", "q2");
    lab.settle(DEBOUNCE * 2).await;
    assert_eq!(lab.wakes().len(), 1, "one wake at a time");
    *lab.model.hold.lock().unwrap() = false;
    lab.model.release.notify_waiters();
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes()[1], ["question:q2"]);
});

// The emergency stop (ADR-0151).
paused!(what_arrives_during_a_stop_waits_for_the_release, async {
    let lab = Lab::new();
    lab.apply(json!({"action": "stop-all"}));
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE * 3).await;
    assert!(lab.wakes().is_empty());
    lab.apply(json!({"action": "release"}));
    lab.settle(DEBOUNCE + 200).await;
    assert_eq!(lab.wakes(), [["question:q1"]]);
});

paused!(a_wake_a_stop_ended_comes_back_after_the_release, async {
    let lab = Lab::new();
    *lab.model.hold.lock().unwrap() = true;
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 200).await;
    assert_eq!(lab.wakes(), [["turn-ended"]]);
    lab.apply(json!({"action": "stop-all"}));
    assert!(lab.model.wakes.lock().unwrap()[0].1.aborted());
    *lab.model.hold.lock().unwrap() = false;
    lab.model.release.notify_waiters();
    lab.settle(DEBOUNCE * 3).await;
    assert_eq!(lab.wakes().len(), 1);
    lab.apply(json!({"action": "release"}));
    lab.settle(DEBOUNCE + 200).await;
    assert_eq!(lab.wakes(), [["turn-ended"], ["turn-ended"]]);
});

paused!(
    a_release_before_the_wake_has_ended_loses_no_message,
    async {
        let lab = Lab::new();
        *lab.model.hold.lock().unwrap() = true;
        let body = json!({"projectId": PROJECT, "text": "How far are you?"}).to_string();
        let sent = lab
            .w
            .supervisor
            .message_post(Some(&lab.w.token), Hand::User, body.as_bytes());
        assert_eq!(sent.status, 200);
        lab.settle(200).await;
        assert_eq!(lab.wakes().len(), 1);
        lab.apply(json!({"action": "stop-all"}));
        lab.apply(json!({"action": "release"}));
        *lab.model.hold.lock().unwrap() = false;
        lab.model.release.notify_waiters();
        lab.settle(200).await;
        assert_eq!(lab.wakes().len(), 2);
    }
);

paused!(off_it_reads_and_starts_nothing, async {
    let lab = Lab::new();
    lab.apply(json!({"action": "disable"}));
    let before = lab.w.ledger().len();
    let _q = lab.asks("tab-1", "q1");
    lab.ended("tab-1", "human");
    lab.settle(IDLE * 3).await;
    assert!(lab.wakes().is_empty());
    assert_eq!(lab.w.ledger().len(), before);
    assert_eq!(lab.w.runtime.snapshot(PROJECT)["queuedEvents"], 0);
});

paused!(pause_holds_and_resume_picks_up, async {
    let lab = Lab::new();
    lab.apply(json!({"action": "pause"}));
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE * 2).await;
    assert!(lab.wakes().is_empty());
    lab.apply(json!({"action": "resume"}));
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
});

paused!(
    a_start_and_a_tab_switched_on_take_what_already_waits,
    async {
        let lab = Lab::unstarted();
        lab.quick();
        lab.w.runtime.ensure();
        lab.live("tab-1");
        lab.live("tab-2");
        let _q = lab.asks("tab-1", "q1");
        let _r = lab.asks("tab-2", "q2");
        lab.settle(DEBOUNCE * 2).await;
        assert!(lab.wakes().is_empty());

        let on = |tab: &str| json!({"action": "delegate", "marvinSessionId": tab, "level": "answer-questions"});
        lab.apply(on("tab-1"));
        lab.apply(json!({"action": "start"}));
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes(), [["question:q1"]]);
        lab.apply(on("tab-2"));
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes()[1..], [["question:q2"]]);
        // What it was asked once is not asked again by the same switch.
        lab.apply(on("tab-2"));
        lab.settle(DEBOUNCE * 2).await;
        assert_eq!(lab.wakes().len(), 2);
    }
);

paused!(what_a_wake_left_undecided_is_the_users, async {
    let lab = Lab::new();
    lab.live("tab-1");
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    let cards = lab.w.supervisor.list_inbox(PROJECT);
    assert_eq!(cards.len(), 1, "{}", lab.w.dump());
    assert_eq!(
        (&cards[0]["linkedConfirm"]["toolUseId"], &cards[0]["state"]),
        (&json!("q1"), &json!("open"))
    );
    assert_eq!(cards[0]["question"]["questions"][0]["question"], DB);
});

paused!(a_corrected_second_try_is_heard, async {
    let lab = Lab::new();
    lab.live("tab-1");
    let mut told = json!({"marvinSessionId": "tab-1", "toolUseId": "q1", "answers": {DB: "Postgres"},
        "grounds": [{"kind": "charter", "ref": "Something the charter never said."}]});
    let mut calls = vec![("answer", told.clone())];
    told["grounds"][0]["ref"] = "Postgres, not SQLite.".into();
    calls.push(("answer", told));
    *lab.model.calls.lock().unwrap() = calls;
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    let said = lab.ledger(|l| l["kind"] == "verb" && l["verb"] == "answer");
    let how: Vec<&Value> = said.iter().map(|l| &l["decision"]).collect();
    assert_eq!(how.last(), Some(&&json!("propose")), "{said:?}");
    assert!(lab.w.supervisor.list_inbox(PROJECT).is_empty());
});

paused!(kill_stops_the_wake_in_flight_and_no_other_starts, async {
    let lab = Lab::new();
    *lab.model.hold.lock().unwrap() = true;
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    let abort = lab.model.wakes.lock().unwrap()[0].1.clone();
    assert!(!abort.aborted());
    lab.apply(json!({"action": "kill"}));
    assert!(abort.aborted());
    *lab.model.hold.lock().unwrap() = false;
    lab.model.release.notify_waiters();
    let _r = lab.asks("tab-2", "q2");
    lab.settle(DEBOUNCE * 2).await;
    assert_eq!(lab.wakes().len(), 1);
});

paused!(over_budget_it_pauses_and_escalates_once, async {
    let lab = Lab::new();
    lab.w.state_edit(|s| {
        let cap = s["caps"]["dailyBudgetUsd"].clone();
        s["spend"] = json!({"day": &marvin_base::js::iso(marvin_base::js::now_ms())[..10],
            "usd": cap, "wakes": 1});
    });
    let _a = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    let _b = lab.asks("tab-2", "q2");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
    let state = lab.w.supervisor.state(PROJECT);
    assert_eq!(
        (&state["paused"], &state["pause"]["reason"]),
        (&json!(true), &json!("budget"))
    );
    let escalated = lab.ledger(|l| l["decision"] == "escalate" && l["reasonCode"] == "budget");
    assert_eq!(escalated.len(), 1);
});

paused!(in_shadow_a_wakes_answer_is_only_proposed, async {
    let lab = Lab::new();
    lab.model.calls.lock().unwrap().push((
        "answer",
        json!({"marvinSessionId": "tab-1", "toolUseId": "q1", "answers": {DB: "Postgres"},
            "grounds": [{"kind": "charter", "ref": "Postgres, not SQLite."}]}),
    ));
    lab.live("tab-1");
    let _q = lab.asks("tab-1", "q1");
    lab.settle(DEBOUNCE + 100).await;
    let verbs = lab.ledger(|l| l["kind"] == "verb" && l["verb"] == "answer");
    assert_eq!(verbs.len(), 1);
    assert_eq!(
        (
            &verbs[0]["decision"],
            &verbs[0]["tab"],
            &verbs[0]["grounds"][0]["provenance"]
        ),
        (&json!("propose"), &json!("tab-1"), &json!("strong")),
        "{}",
        verbs[0]
    );
    assert!(lab.w.engine.confirms.raised("turn-tab-1", "q1").is_some());
});

// ── supervisor-m4-loop ──────────────────────────────────────────────────────

paused!(a_users_turn_ending_wakes_once, async {
    let lab = Lab::new();
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["turn-ended"]]);
});

paused!(a_turn_it_authored_ending_wakes_it_too, async {
    let lab = Lab::new();
    lab.emit(
        "turn.ended",
        json!({"marvinSessionId": "tab-1", "turnId": "t", "outcome": "completed",
            "kind": "machine", "author": "supervisor"}),
    );
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
});

paused!(a_machine_turn_of_its_own_wakes_nothing, async {
    let lab = Lab::new();
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(an_observe_tab_is_not_woken_for_ending_or_idling, async {
    let lab = Lab::new();
    lab.apply(json!({"action": "delegate", "marvinSessionId": "tab-1", "level": "observe"}));
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.ended("tab-1", "human");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(stopped_scope_met_and_undelegated_wake_nothing, async {
    let lab = Lab::new();
    lab.emit(
        "turn.ended",
        json!({"marvinSessionId": "tab-1", "turnId": "t", "kind": "human", "cancelled": true}),
    );
    lab.settle(DEBOUNCE + 100).await;
    lab.meta(
        "tab-2",
        &[("lastTurn", Some(json!({"outcome": "stopped"})))],
    );
    lab.ended("tab-2", "human");
    lab.ended("tab-off", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(an_idle_open_plan_wakes_once_per_signature, async {
    let lab = Lab::new();
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["idle"]]);
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
    lab.plan("tab-1", 2, 4, "2026-10-30T11:00:00Z");
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 2);
});

paused!(a_scope_met_tab_is_never_woken_however_long, async {
    let lab = Lab::new();
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.scope_met("tab-1");
    lab.ended("tab-1", "machine");
    lab.settle(IDLE * 3).await;
    assert!(lab.wakes().is_empty());
});

paused!(no_idle_wake_without_something_open_and_free, async {
    for case in [
        "no open plan",
        "no plan",
        "stopped",
        "waiting on its own job",
        "a question pending",
    ] {
        let lab = Lab::new();
        if case != "no plan" {
            let done = if case == "no open plan" { 4 } else { 1 };
            lab.plan("tab-1", done, 4, "2026-10-30T10:00:00Z");
        }
        let mut held: Vec<Box<dyn Send>> = Vec::new();
        match case {
            "stopped" => lab.meta(
                "tab-1",
                &[("lastTurn", Some(json!({"outcome": "stopped"})))],
            ),
            "waiting on its own job" => {
                lab.w
                    .followups
                    .wakeups
                    .schedule(&json!({"marvinSessionId": "tab-1", "projectId": PROJECT,
                        "delaySeconds": 3600, "prompt": "look again", "reason": "the job",
                        "cwd": lab.w.repo(), "workDir": lab.w.repo(),
                        "model": "claude-opus-5-5", "advisorModel": null, "personality": "marvin",
                        "permissionStrategy": "gated", "thinkingMode": "high", "depth": 0}))
                    .unwrap_or_else(|e| panic!("{e:?}"));
            }
            "a question pending" => held.push(lab.card(
                "tab-1",
                "q",
                "AskUserQuestion",
                Rule::AskUserQuestion,
                json!({"questions": []}),
            )),
            _ => {}
        }
        if case == "a question pending" {
            lab.live("tab-1");
        }
        lab.ended("tab-1", "machine");
        lab.settle(IDLE + DEBOUNCE + 100).await;
        assert!(lab.wakes().is_empty(), "{case}: {:?}", lab.wakes());
    }
});

paused!(a_new_turn_clears_the_idle_timer, async {
    let lab = Lab::new();
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.ended("tab-1", "machine");
    lab.settle(IDLE / 2).await;
    lab.registered("tab-1", "t2", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(the_users_answer_pairs_the_open_proposal, async {
    let lab = Lab::new();
    let line = lab
        .w
        .followups
        .ledger
        .append(
            PROJECT,
            &json!({"kind": "verb", "verb": "answer", "tab": "tab-1", "wakeId": "w",
                "mode": "shadow", "decision": "propose", "reason": "ok", "turnId": "turn-tab-1",
                "toolUseId": "tu-1", "answer": ["Postgres"]}),
        )
        .unwrap();
    lab.emit(
        "confirm.resolved",
        json!({"marvinSessionId": "tab-1", "turnId": "turn-tab-1", "toolUseId": "tu-1",
            "decision": "allow", "answeredBy": "user", "answerValues": ["Postgres"]}),
    );
    lab.settle(100).await;
    let raw = std::fs::read_to_string(lab.w.supervisor.dir(PROJECT).unwrap().join("ledger.jsonl"))
        .unwrap();
    let pairing: Value = raw
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|l| l["kind"] == "pairing")
        .unwrap_or_else(|| panic!("{raw}"));
    assert_eq!(pairing["proposalId"], line["id"]);
    assert_eq!(pairing["pairing"]["agreement"], "agree");
});

paused!(
    a_human_only_confirm_after_an_answer_is_a_heuristic_miss,
    async {
        let lab = Lab::new();
        lab.w.followups.ledger.append(
            PROJECT,
            &json!({"kind": "verb", "verb": "answer", "tab": "tab-1", "wakeId": "w",
            "mode": "shadow", "decision": "propose", "reason": "ok", "turnId": "turn-tab-1",
            "toolUseId": "tu-1", "answer": ["Yes"]}),
        );
        let _c = lab.card(
            "tab-1",
            "tu-ci",
            "Bash",
            Rule::MeteredCi,
            json!({"command": "glab ci run"}),
        );
        lab.announce_card("tab-1", "tu-ci", "Bash");
        lab.settle(100).await;
        let raw =
            std::fs::read_to_string(lab.w.supervisor.dir(PROJECT).unwrap().join("ledger.jsonl"))
                .unwrap();
        assert_eq!(raw.matches("\"heuristic-miss\"").count(), 1, "{raw}");
    }
);

paused!(the_snapshot_shows_the_wake_and_the_last_one, async {
    let lab = Lab::new();
    *lab.model.hold.lock().unwrap() = true;
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(
        lab.w.runtime.snapshot(PROJECT)["currentWake"]["itemCount"],
        1
    );
    let woke = json!(["turn-ended"]);
    assert_eq!(
        lab.w.runtime.snapshot(PROJECT)["currentWake"]["triggers"],
        woke
    );
    assert!(lab.w.supervisor.state(PROJECT)["lastWake"].is_null());
    // These wait for the wake that runs.
    let _a = lab.asks("tab-1", "q1");
    let _b = lab.asks("tab-2", "q2");
    lab.ended("tab-2", "human");
    lab.settle(DEBOUNCE + 100).await;
    *lab.model.hold.lock().unwrap() = false;
    lab.model.release.notify_waiters();
    lab.settle(1).await;
    assert!(lab.w.runtime.snapshot(PROJECT)["currentWake"].is_null());
    let last = lab.w.supervisor.state(PROJECT)["lastWake"].clone();
    assert_eq!((&last["outcome"], &last["triggers"]), (&json!("ok"), &woke));

    // Each reason once, however many tabs it is about.
    lab.settle(DEBOUNCE + 100).await;
    let mut last = lab.w.supervisor.state(PROJECT)["lastWake"]["triggers"].clone();
    last.as_array_mut()
        .unwrap()
        .sort_by_key(|t| t.as_str().unwrap().to_string());
    assert_eq!(last, json!(["question", "turn-ended"]));
});

paused!(queued_events_are_counted_with_their_age, async {
    let lab = Lab::new();
    let _q = lab.asks("tab-1", "tu-1");
    lab.settle(100).await;
    let snapshot = lab.w.runtime.snapshot(PROJECT);
    assert_eq!(snapshot["queuedEvents"], 1);
    assert!(snapshot["oldestQueuedAt"].is_number());
});

paused!(
    wake_now_rescans_pending_questions_without_the_debounce,
    async {
        let lab = Lab::new();
        lab.live("tab-1");
        let _q = lab.card(
            "tab-1",
            "tu-1",
            "AskUserQuestion",
            Rule::AskUserQuestion,
            json!({"questions": []}),
        );
        lab.apply(json!({"action": "wakeNow"}));
        lab.settle(10).await;
        assert_eq!(lab.wakes(), [["question:tu-1"]]);
    }
);

// ── supervisor-m5-loop ──────────────────────────────────────────────────────

paused!(a_scope_met_turn_wakes_once_to_read_the_claim, async {
    let lab = Lab::new();
    lab.scope_met("tab-1");
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["scope-met"]]);
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
});

paused!(a_machine_turn_ending_scope_met_does_not, async {
    let lab = Lab::new();
    lab.scope_met("tab-1");
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

/// `tab-3` is an observe tab: no wake, but the close is offered.
fn finished(lab: &Lab) {
    lab.apply(json!({"action": "delegate", "marvinSessionId": "tab-3", "level": "observe"}));
    lab.scope_met("tab-3");
    lab.ended("tab-3", "human");
}

paused!(a_finished_idle_tab_is_offered_for_closing_once, async {
    let lab = Lab::new();
    finished(&lab);
    lab.settle(IDLE + 100).await;
    let items = lab.w.supervisor.open_inbox(PROJECT);
    assert_eq!(items.len(), 1);
    assert_eq!(
        (
            &items[0]["sessionId"],
            &items[0]["kind"],
            &items[0]["act"]["type"],
            &items[0]["act"]["worktree"]
        ),
        (
            &json!("tab-3"),
            &json!("scope"),
            &json!("close"),
            &json!("keep")
        )
    );
    assert!(lab.wakes().is_empty());
    let line = &lab.ledger(|l| l["verb"] == "propose-close")[0];
    assert_eq!(
        (&line["decision"], &line["inboxItemId"]),
        (&json!("escalate"), &items[0]["id"])
    );
    lab.ended("tab-3", "human");
    lab.settle(IDLE + 100).await;
    lab.w
        .supervisor
        .propose_close_keep(PROJECT, "tab-3", SCOPE_AT)
        .await;
    assert_eq!(lab.w.supervisor.list_inbox(PROJECT).len(), 1);
    assert_eq!(lab.ledger(|l| l["verb"] == "propose-close").len(), 1);
});

paused!(not_offered_while_the_tab_is_busy, async {
    for case in ["live", "pending", "waiting on its own job"] {
        let lab = Lab::new();
        let mut held: Vec<Box<dyn Send>> = Vec::new();
        match case {
            "live" => {
                lab.live("tab-3");
            }
            "pending" => {
                lab.live("tab-3");
                held.push(lab.card("tab-3", "c", "Edit", Rule::Gated, json!({})));
            }
            _ => {
                lab.w
                    .followups
                    .wakeups
                    .schedule(&json!({"marvinSessionId": "tab-3", "projectId": PROJECT,
                        "delaySeconds": 3600, "prompt": "look again", "reason": "the job",
                        "cwd": lab.w.repo(), "workDir": lab.w.repo(),
                        "model": "claude-opus-5-5", "advisorModel": null, "personality": "marvin",
                        "permissionStrategy": "gated", "thinkingMode": "high", "depth": 0}))
                    .unwrap_or_else(|e| panic!("{e:?}"));
            }
        }
        finished(&lab);
        lab.settle(IDLE + 100).await;
        assert!(lab.w.supervisor.list_inbox(PROJECT).is_empty(), "{case}");
    }
});

paused!(
    a_users_message_supersedes_the_offer_and_a_machine_turn_does_not,
    async {
        let lab = Lab::new();
        finished(&lab);
        lab.settle(IDLE + 100).await;
        let id = lab.w.supervisor.list_inbox(PROJECT)[0]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let state = || lab.w.supervisor.inbox_item(PROJECT, &id).unwrap()["state"].clone();
        lab.registered("tab-3", "t-machine", "machine");
        lab.settle(100).await;
        assert_eq!(state(), "open");
        lab.registered("tab-3", "t-user", "human");
        lab.settle(100).await;
        assert_eq!(state(), "superseded");
    }
);

paused!(
    an_ordinary_confirm_wakes_for_answer_confirms_a_containment_one_not,
    async {
        let lab = Lab::new();
        lab.apply(
            json!({"action": "delegate", "marvinSessionId": "tab-3", "level": "answer-confirms"}),
        );
        let _e = lab.card(
            "tab-3",
            "tu-edit",
            "Edit",
            Rule::Gated,
            json!({"file_path": "a.ts"}),
        );
        let _h = lab.card(
            "tab-3",
            "tu-head",
            "Bash",
            Rule::SharedTree,
            json!({"command": "git checkout main"}),
        );
        lab.announce_card("tab-3", "tu-head", "Bash");
        lab.announce_card("tab-3", "tu-edit", "Edit");
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes(), [["confirm:tu-edit"]]);
    }
);

paused!(
    an_ordinary_confirm_does_not_wake_for_answer_questions,
    async {
        let lab = Lab::new();
        let _e = lab.card(
            "tab-1",
            "tu-edit",
            "Edit",
            Rule::Gated,
            json!({"file_path": "a.ts"}),
        );
        lab.announce_card("tab-1", "tu-edit", "Edit");
        lab.settle(DEBOUNCE + 100).await;
        assert!(lab.wakes().is_empty());
    }
);

fn push_item(lab: &Lab, act: Value, confirm: Option<&str>) -> String {
    let because = json!({"code": "human-only", "label": "push"});
    let mut draft = Draft::new(confirm.map(|_| "tab-3"), "integration", because, "shadow");
    draft.raw_act = build_raw_act("Bash", &json!({"command": "git push"}));
    if let Some(id) = confirm {
        draft.linked_confirm = json!({"sessionId": "tab-3", "turnId": "turn-tab-3",
            "toolUseId": id, "raisingRule": "gated"});
    }
    draft.act = act;
    let item = lab.w.supervisor.add_inbox_item(PROJECT, draft).unwrap();
    item["id"].as_str().unwrap().to_string()
}

paused!(
    an_item_the_user_answered_in_the_tab_resolves_itself,
    async {
        let lab = Lab::new();
        let act = json!({"type": "confirm", "turnId": "turn-tab-3", "toolUseId": "tu-push"});
        let id = push_item(&lab, act, Some("tu-push"));
        lab.emit(
            "confirm.resolved",
            json!({"marvinSessionId": "tab-3", "turnId": "turn-tab-3", "toolUseId": "tu-push",
            "decision": "allow", "answeredBy": "user"}),
        );
        lab.settle(100).await;
        let item = lab.w.supervisor.inbox_item(PROJECT, &id).unwrap();
        assert_eq!(
            (&item["state"], &item["resolvedBy"]),
            (&json!("resolved"), &json!("tab"))
        );
    }
);

paused!(
    a_users_message_wakes_with_the_message_and_moves_nothing,
    async {
        let lab = Lab::new();
        let id = push_item(
            &lab,
            json!({"type": "worktrees", "op": "merge", "slugs": ["x"]}),
            None,
        );
        let message = lab
            .w
            .supervisor
            .add_user_message(PROJECT, "how is it going?", &[])
            .unwrap();
        let message = message["id"].as_str().unwrap();
        lab.w.runtime.note_user_message(PROJECT, message);
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes()[0], [format!("message:{message}")]);
        assert_eq!(
            lab.w.supervisor.inbox_item(PROJECT, &id).unwrap()["state"],
            "open"
        );
    }
);

// ── supervisor-attention-loop ───────────────────────────────────────────────

paused!(an_attention_item_wakes_once_and_a_new_one_again, async {
    let lab = Lab::new();
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["attention"]]);
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
    lab.attention("tab-1", Some("2026-11-11T11:00:00Z"));
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 2);
});

paused!(a_machine_turns_attention_wakes_too, async {
    let lab = Lab::new();
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["attention"]]);
});

paused!(no_attention_wake_for_a_tab_it_may_not_act_on, async {
    let lab = Lab::new();
    lab.apply(json!({"action": "delegate", "marvinSessionId": "tab-1", "level": "observe"}));
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.attention("tab-off", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "human");
    lab.ended("tab-off", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(an_attention_cleared_before_the_wake_is_dropped, async {
    let lab = Lab::new();
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "human");
    lab.settle(100).await;
    lab.attention("tab-1", None);
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(a_turn_starting_clears_a_queued_attention_wake, async {
    let lab = Lab::new();
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "human");
    lab.settle(10).await;
    lab.registered("tab-1", "t2", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert!(lab.wakes().is_empty());
});

paused!(an_open_attention_does_not_also_fire_idle, async {
    let lab = Lab::new();
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["attention"]]);
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
});

// ── supervisor-m7-cards, the retries of an unanswered message ───────────────

paused!(
    the_retries_stop_at_the_cap_and_wake_now_starts_them_again,
    async {
        let lab = Lab::new();
        *lab.model.fail.lock().unwrap() = true;
        let message = lab
            .w
            .supervisor
            .add_user_message(PROJECT, "status?", &[])
            .unwrap();
        let message = message["id"].as_str().unwrap().to_string();
        lab.w.runtime.note_user_message(PROJECT, &message);
        lab.settle(10 * 60_000).await;
        assert_eq!(lab.wakes().len(), 4, "one wake and three retries");
        let retry = lab.w.runtime.snapshot(PROJECT)["messageRetry"].clone();
        assert_eq!(
            (&retry["state"], &retry["messageIds"], &retry["nextRetryAt"]),
            (&json!("failed"), &json!([message]), &Value::Null)
        );
        lab.settle(60 * 60_000).await;
        assert_eq!(lab.wakes().len(), 4);
        *lab.model.fail.lock().unwrap() = false;
        lab.model
            .calls
            .lock()
            .unwrap()
            .push(("reply", json!({"text": "Answered."})));
        lab.apply(json!({"action": "wakeNow"}));
        lab.settle(100).await;
        assert_eq!(lab.wakes().len(), 5);
        assert!(lab.w.runtime.snapshot(PROJECT)["messageRetry"].is_null());
    }
);

paused!(a_limit_that_is_over_wakes_once_for_what_waits, async {
    let lab = Lab::new();
    lab.w
        .state_edit(|s| s["caps"]["perTabActsPer10Min"] = 1.into());
    let close = |tree: &str| {
        let args = json!({"marvinSessionId": "tab-1", "worktree": tree});
        lab.model
            .calls
            .lock()
            .unwrap()
            .push(("close_session", args));
    };
    let said = |code: &str| {
        let all = lab.w.ledger();
        all.iter()
            .filter(|l| l["verb"] == "close_session" && l["reasonCode"] == code)
            .count()
    };
    close("keep");
    close("merge");
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(said("rate-limit"), 1, "{}", lab.w.dump());
    assert_eq!(lab.wakes(), [["turn-ended"]]);
    // The user's own message is not held back by it.
    let message = lab
        .w
        .supervisor
        .add_user_message(PROJECT, "close it and merge", &[])
        .unwrap();
    close("discard");
    let answer = json!({"text": "There is a card for it."});
    lab.model.calls.lock().unwrap().push(("reply", answer));
    let id = message["id"].as_str().unwrap();
    lab.w.runtime.note_user_message(PROJECT, id);
    lab.settle(100).await;
    assert_eq!(said("rate-limit"), 1, "{}", lab.w.dump());
    lab.settle(10 * 60_000 + DEBOUNCE + 1_100).await;
    let over = || {
        let all = lab.wakes();
        all.iter().filter(|w| **w == ["limit-over"]).count()
    };
    assert_eq!(over(), 1, "{:?}", lab.wakes());
    let detail = {
        let wakes = lab.model.wakes.lock().unwrap();
        let mut items = wakes.iter().flat_map(|(items, _)| items);
        items.find(|i| i["trigger"] == "limit-over").unwrap()["detail"].clone()
    };
    assert_eq!(
        detail["acts"],
        json!([{"verb": "close_session", "tab": "tab-1"}])
    );
    lab.settle(60 * 60_000).await;
    assert_eq!(over(), 1);
});

/// The replies the user reads: of which wake, and the cards under them.
fn replies(lab: &Lab) -> Vec<Value> {
    let all = lab.w.supervisor.list_messages(PROJECT, None);
    all.into_iter()
        .filter(|m| m["from"] == "supervisor")
        .collect()
}

paused!(a_wake_about_what_ended_tells_the_user, async {
    let lab = Lab::new();
    let says = |text: &str| {
        let args = json!({"text": text, "items": ["another"]});
        lab.model.calls.lock().unwrap().push(("reply", args));
    };
    // A tab that is only idle is not the user's concern.
    says("still idle");
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["turn-ended"]]);
    assert_eq!(replies(&lab).len(), 0, "{}", lab.w.dump());
    // The chain of a tab stands still.
    says("The build does not go on.");
    lab.attention("tab-1", Some("2026-11-11T10:00:00Z"));
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(replies(&lab).len(), 1, "{}", lab.w.dump());
    // A merge failed; the card this wake raises stands under the words.
    let raise = json!({"action": "merge", "branch": "side", "recommendation": "look at it"});
    lab.model.calls.lock().unwrap().push(("worktrees", raise));
    says("One branch was not merged.");
    lab.merge_record(
        json!({"branch": "side", "status": "failed", "code": "gate-failed",
        "reason": "the gate said no", "at": lab.now()}),
    );
    lab.settle(DEBOUNCE + 100).await;
    let told = replies(&lab);
    assert_eq!(told.len(), 2, "{}", lab.w.dump());
    assert_eq!(
        told[0]["origin"],
        json!({"kind": "event", "trigger": "chain-cap"})
    );
    assert_eq!(
        told[1]["origin"],
        json!({"kind": "event", "trigger": "merge-failed"})
    );
    assert_eq!(told[1]["kind"], "report");
    let cards: Vec<Value> = lab
        .w
        .supervisor
        .open_inbox(PROJECT)
        .iter()
        .filter(|i| i["wakeId"] == told[1]["wakeId"])
        .map(|i| i["id"].clone())
        .collect();
    assert_eq!(
        told[1]["items"].as_array().cloned().unwrap_or_default(),
        cards
    );
});

// ── supervisor-m7-follow 147: only the triggers carry a follow ──────────────

paused!(a_follow_travels_with_a_trigger_and_not_with_idling, async {
    let lab = Lab::new();
    let opened = lab
        .w
        .supervisor
        .open_follow(PROJECT, "tab-1", "scope-met", "m1")
        .unwrap();
    assert!(matches!(
        opened,
        marvin_supervisor::follows::Opened::Follow { .. }
    ));
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    lab.scope_met("tab-1");
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    lab.meta("tab-1", &[("scopeMetAt", None)]);
    lab.plan("tab-1", 1, 4, "2026-10-30T10:00:00Z");
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    let carried: Vec<(String, bool)> = lab
        .model
        .wakes
        .lock()
        .unwrap()
        .iter()
        .map(|(items, _)| {
            (
                items[0]["trigger"].as_str().unwrap().to_string(),
                items[0]["follow"].is_object(),
            )
        })
        .collect();
    assert_eq!(
        carried,
        [
            ("turn-ended".into(), true),
            ("scope-met".into(), true),
            ("idle".into(), false)
        ]
    );
});

// ── supervisor-m4-status 205, 217: the two statuses only the loop can make ──

paused!(status_reads_waking_while_a_wake_runs, async {
    let lab = Lab::new();
    *lab.model.hold.lock().unwrap() = true;
    let _card = lab.asks("tab-1", "tu-1");
    lab.settle(DEBOUNCE + 100).await;
    let state = lab.w.supervisor.state(PROJECT);
    let s = lab.w.supervisor.status(&state);
    assert_eq!(s["run"], "waking", "{s}");
    assert_eq!(s["currentWake"]["itemCount"], 1);
    assert_eq!(s["health"], "ok");
});

paused!(status_reads_stale_when_events_wait_with_no_wake, async {
    let lab = Lab::new();
    let _card = lab.asks("tab-1", "tu-1");
    lab.breathe().await;
    lab.w
        .ahead
        .0
        .fetch_add(10 * 60_000, std::sync::atomic::Ordering::SeqCst);
    let state = lab.w.supervisor.state(PROJECT);
    let s = lab.w.supervisor.status(&state);
    assert_eq!(s["queuedEvents"], 1, "{s}");
    assert_eq!(s["health"], "stale");
    assert!(s["healthSince"].is_string());
});

// ── The reasons of the mandate's step 2.2 ───────────────────────────────────

fn detail(lab: &Lab, wake: usize) -> Value {
    lab.model.wakes.lock().unwrap()[wake].0[0]["detail"].clone()
}

paused!(a_silent_tab_with_uncommitted_work_wakes_once, async {
    let lab = Lab::new();
    std::fs::write(lab.w.repo().join("half done.txt"), "x\n").unwrap();
    lab.found_silent("tab-1").await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["turn-ended"], ["silent"]]);
    let told = detail(&lab, 1);
    assert_eq!(told["files"], json!(["half done.txt"]), "{told}");
    assert_eq!(told["count"], 1);
    // The same tree again, a day later: nothing new.
    lab.later(24 * 60 * MINUTE);
    lab.ended("tab-1", "machine");
    lab.settle(SILENT + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 2, "{:?}", lab.wakes());
});

paused!(a_silent_tab_with_a_clean_tree_wakes_nothing, async {
    let lab = Lab::new();
    lab.ended("tab-1", "machine");
    lab.settle(SILENT).await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
});

paused!(a_tab_that_goes_on_is_not_silent, async {
    let lab = Lab::new();
    std::fs::write(lab.w.repo().join("half.txt"), "x\n").unwrap();
    lab.ended("tab-1", "machine");
    lab.settle(SILENT - 1_000).await;
    lab.registered("tab-1", "turn-b", "human");
    lab.settle(SILENT * 3).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
});

paused!(
    a_changed_tree_wakes_again_only_after_the_tabs_own_pause,
    async {
        let lab = Lab::new();
        let file = lab.w.repo().join("half.txt");
        std::fs::write(&file, "x\n").unwrap();
        lab.found_silent("tab-1").await;
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes().len(), 2);
        std::fs::write(lab.w.repo().join("more.txt"), "x\n").unwrap();
        lab.later(20 * MINUTE);
        lab.ended("tab-1", "machine");
        lab.settle(SILENT + DEBOUNCE + 100).await;
        assert_eq!(lab.wakes().len(), 2, "inside the pause");
        // It was held back, not lost.
        lab.later(41 * MINUTE);
        lab.settle(41 * 60_000).await;
        lab.settle(DEBOUNCE + 100).await;
        assert_eq!(lab.wakes().len(), 3, "{:?}", lab.wakes());
        assert_eq!(detail(&lab, 2)["count"], 2);
    }
);

paused!(a_git_that_fails_wakes_nothing_and_is_said_once, async {
    let lab = Lab::new();
    std::fs::rename(lab.w.repo().join(".git"), lab.w.repo().join("gone")).unwrap();
    lab.ended("tab-1", "machine");
    for _ in 0..5 {
        lab.settle(SILENT + 100).await;
    }
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
    assert_eq!(lab.w.says("look", "git-failed"), 1, "{}", lab.w.dump());
});

paused!(a_finished_branch_nobody_will_merge_wakes_once, async {
    let lab = Lab::new();
    lab.own_tree(2);
    lab.scope_met("tab-1");
    lab.ended("tab-1", "human");
    lab.settle(IDLE).await;
    lab.soon("the branch is found", || lab.waits() == 1).await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["scope-met"], ["unqueued"]]);
    assert_eq!(detail(&lab, 1), json!({"branch": "side", "commits": 2}));
    lab.later(24 * 60 * MINUTE);
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 2);
});

paused!(a_branch_the_merge_answers_for_wakes_nothing, async {
    let lab = Lab::new();
    let path = lab.own_tree(1);
    lab.scope_met("tab-1");
    for (status, code) in [
        ("held", "window"),
        ("skipped", "conflict"),
        ("failed", "gate-failed"),
    ] {
        // Older than what a failed merge is told for.
        lab.merge_record(json!({"branch": "side", "status": status, "code": code,
            "reason": "r", "at": "2026-01-01T00:00:00.000Z"}));
        lab.ended("tab-1", "machine");
        lab.settle(IDLE + DEBOUNCE + 100).await;
        assert_eq!(lab.wakes(), Vec::<Vec<String>>::new(), "{status}");
    }
    // Merged by hand: git says so.
    lab.merge_record(
        json!({"branch": "other", "status": "merged", "code": "merged",
        "reason": "r", "at": lab.now()}),
    );
    git(&lab.w.repo(), &["merge", "-q", "side"]);
    assert!(path.is_dir());
    lab.ended("tab-1", "machine");
    lab.settle(IDLE + DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
});

paused!(a_merge_that_failed_wakes_once_even_without_a_tab, async {
    let lab = Lab::new();
    let at = lab.now();
    let record = json!({"branch": "gone", "status": "failed", "code": "gate-failed",
        "reason": "the gate said no", "at": at});
    lab.merge_record(record.clone());
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["merge-failed"]]);
    assert_eq!(detail(&lab, 0)["reason"], "the gate said no");
    lab.merge_record(record);
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
    // A skip that is no conflict is no failure.
    lab.merge_record(json!({"branch": "b", "status": "skipped", "code": "scope",
        "reason": "r", "at": at}));
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().len(), 1);
});

paused!(a_job_that_ended_wakes_and_a_plain_wakeup_does_not, async {
    let lab = Lab::new();
    let says = |message: &str| {
        lab.w
            .engine
            .append(
                PROJECT,
                "tab-1",
                &marvin_turns::orch::user_record(message, false),
            )
            .unwrap();
    };
    says("[scheduled wakeup — look at the build]\n\nGo on.");
    lab.ended("tab-1", "machine");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
    says(
        "[scheduled wakeup — background job done: build]\n\nA background job you started earlier has finished.\n\nCommand: `make`\nResult: exited with code 2\n\nLast output:\n```\nsecret noise\n```\n\nGo on.",
    );
    lab.ended("tab-1", "machine");
    lab.soon("the job's end is found", || lab.waits() == 1)
        .await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["job-ended"]]);
    let report = detail(&lab, 0)["report"].as_str().unwrap().to_string();
    assert!(
        report.contains("exited with code 2") && !report.contains("noise"),
        "{report}"
    );
    // What a person typed is no report of the runtime's.
    lab.ended("tab-1", "human");
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes()[1], ["turn-ended"]);
});

paused!(a_source_has_its_own_limit_per_hour, async {
    let lab = Lab::new();
    let fails = |n: usize| {
        let at = lab.now();
        lab.merge_record(json!({"branch": format!("b{n}"), "status": "failed",
            "code": "gate-failed", "reason": "r", "at": at}));
    };
    for n in 0..8 {
        fails(n);
        lab.settle(DEBOUNCE + 100).await;
    }
    assert_eq!(lab.wakes().len(), 6, "{:?}", lab.wakes());
    // The hour is not begun anew by a restart, and what waited comes later.
    let lab = lab.restarted();
    lab.settle(DEBOUNCE * 2).await;
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
    lab.later(61 * MINUTE);
    lab.settle(61 * 60_000).await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes().iter().flatten().count(), 2, "{:?}", lab.wakes());
});

paused!(what_the_reasons_find_at_once_is_one_wake, async {
    let lab = Lab::new();
    std::fs::write(lab.w.repo().join("half.txt"), "x\n").unwrap();
    lab.ended("tab-1", "machine");
    lab.ended("tab-2", "machine");
    lab.settle(SILENT).await;
    lab.soon("both are found", || lab.waits() == 2).await;
    lab.settle(DEBOUNCE + 100).await;
    assert_eq!(lab.wakes(), [["silent", "silent"]]);
});

paused!(a_quiet_hour_costs_no_wake, async {
    let lab = Lab::new();
    std::fs::write(lab.w.repo().join("half.txt"), "x\n").unwrap();
    lab.own_tree(1);
    lab.scope_met("tab-1");
    lab.ended("tab-1", "machine");
    lab.ended("tab-2", "machine");
    for _ in 0..4 {
        lab.later(5 * MINUTE);
        lab.settle(300_000).await;
    }
    let before = lab.wakes().len();
    assert!(before > 0);
    for _ in 0..12 {
        lab.later(5 * MINUTE);
        lab.settle(300_000).await;
    }
    assert_eq!(lab.wakes().len(), before, "{:?}", lab.wakes());
    // Nor does a restart of the engine.
    let lab = lab.restarted();
    for _ in 0..12 {
        lab.later(5 * MINUTE);
        lab.settle(300_000).await;
    }
    assert_eq!(lab.wakes(), Vec::<Vec<String>>::new());
});
