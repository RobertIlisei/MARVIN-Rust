//! `turn-registry.test.ts` and `turn-announcements.test.ts`.

use marvin_turns::registry::{
    Kind, LiveTurn, MAX_BEHIND, NewTurn, REPLACED_MESSAGE, Subscription, Terminal, Turns,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

fn new_turn(turn: &str, session: &str, project: &str) -> NewTurn {
    NewTurn {
        turn: turn.into(),
        session: session.into(),
        project: project.into(),
        kind: Kind::Human,
        by_supervisor: false,
        external: false,
    }
}

fn completed() -> Terminal {
    Terminal {
        name: "turn.completed",
        data: json!({}),
    }
}

fn drain(events: &mut Subscription) -> Vec<(&'static str, Value)> {
    std::iter::from_fn(|| events.try_recv())
        .map(|e| (e.name, (*e.data).clone()))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_live_turn_is_found_until_a_minute_after_it_ends() {
    let turns = Turns::default();
    let turn = turns.register(new_turn("t1", "s", "p"));
    assert!(Arc::ptr_eq(&turns.get("s").expect("live"), &turn));
    assert!(!turn.ended());
    assert!(turns.end(&turn, completed()));
    assert!(turns.get("s").expect("kept").ended());
    assert!(turns.live_in("p").is_empty());
    tokio::time::advance(Duration::from_secs(61)).await;
    assert!(turns.get("s").is_none());
}

#[tokio::test]
async fn evicting_a_live_turn_aborts_it_and_says_it_was_replaced() {
    let turns = Turns::default();
    let first = turns.register(new_turn("t1", "s", "p"));
    let mut events = first.subscribe();
    assert!(!first.aborted());
    let second = turns.register(new_turn("t2", "s", "p"));
    assert!(first.aborted() && first.ended() && !second.aborted());
    assert_eq!(
        drain(&mut events),
        [("turn.error", json!({"error": REPLACED_MESSAGE}))]
    );
    assert!(events.recv().await.is_none(), "its listeners are gone");
    assert!(Arc::ptr_eq(&turns.get("s").expect("live"), &second));
}

#[test]
fn an_ended_turn_is_not_aborted_by_the_next() {
    let turns = Turns::default();
    let first = turns.register(new_turn("t1", "s", "p"));
    turns.end(&first, completed());
    let second = turns.register(new_turn("t2", "s", "p"));
    assert!(!first.aborted());
    assert!(Arc::ptr_eq(&turns.get("s").expect("live"), &second));
}

#[test]
fn cancel_ends_at_once_and_only_once() {
    let turns = Turns::default();
    assert!(!turns.cancel("nobody", "test"));
    let turn = turns.register(new_turn("t1", "s", "p"));
    let mut events = turn.subscribe();
    let mut feed = turns.feed("p");
    assert!(turns.cancel("s", "test"));
    assert!(turn.aborted() && turn.ended());
    let terminal = (
        "turn.error",
        json!({"error": "cancelled by user", "cancelled": true}),
    );
    assert_eq!(drain(&mut events), [terminal]);
    assert!(!turns.end(&turn, completed()));
    assert!(drain(&mut events).is_empty());
    assert!(!turns.cancel("s", "test"));
    let ended = drain(&mut feed);
    assert_eq!(ended.len(), 1);
    assert_eq!(
        ended[0].1,
        json!({"marvinSessionId": "s", "projectId": "p", "turnId": "t1", "outcome": "error",
               "kind": "human", "error": "cancelled by user", "cancelled": true})
    );
}

#[test]
fn a_supervisor_cancel_says_who() {
    let turns = Turns::default();
    let turn = turns.register(new_turn("t1", "s", "p"));
    let mut events = turn.subscribe();
    turns.cancel("s", "supervisor");
    assert!(turn.cancelled_by_supervisor());
    assert_eq!(drain(&mut events)[0].1["cancelledBy"], "supervisor");
}

#[test]
fn every_reader_of_a_project_hears_a_new_turn_and_others_do_not() {
    let turns = Turns::default();
    let mut a = turns.feed("A");
    let mut b = turns.feed("A");
    let mut other = turns.feed("B");
    let mut all = turns.feed_all();
    drop(turns.feed("A"));
    let turn = turns.register(new_turn("t9", "s", "A"));
    for feed in [&mut a, &mut b, &mut all] {
        let seen = drain(feed);
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "turn.registered");
        assert_eq!(seen[0].1["turnId"], "t9");
        assert_eq!(seen[0].1["startedAt"], turn.started_at);
    }
    assert!(drain(&mut other).is_empty());
}

#[test]
fn a_reader_far_behind_is_cut_off_and_the_others_go_on() {
    let turns = Turns::default();
    let turn = turns.register(new_turn("t1", "s", "p"));
    let mut slow = turn.subscribe();
    let mut fast = turn.subscribe();
    let data = Arc::new(json!({}));
    for _ in 0..=MAX_BEHIND {
        turns.emit(&turn, "cli.event", data.clone());
        assert!(fast.try_recv().is_some());
    }
    assert_eq!(drain(&mut slow).len(), MAX_BEHIND);
    turns.emit(&turn, "cli.event", data);
    assert!(slow.try_recv().is_none());
    assert!(fast.try_recv().is_some());
}

/// Plan 5.2 point 2: from many threads there is one running turn per session,
/// and each one that was replaced is aborted.
#[test]
fn concurrent_registers_leave_one_running_turn() {
    let turns = Turns::default();
    for round in 0..200 {
        let session = format!("s{round}");
        let made: Vec<Arc<LiveTurn>> = std::thread::scope(|scope| {
            (0..4)
                .map(|i| {
                    let (turns, session) = (&turns, &session);
                    scope.spawn(move || turns.register(new_turn(&i.to_string(), session, "p")))
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|t| t.join().expect("thread"))
                .collect()
        });
        let running: Vec<_> = made.iter().filter(|t| !t.ended()).collect();
        assert_eq!(running.len(), 1);
        assert!(Arc::ptr_eq(running[0], &turns.get(&session).expect("live")));
        assert!(made.iter().all(|t| t.aborted() == t.ended()));
    }
}

#[test]
fn only_a_machine_turn_that_wrote_nothing_is_preemptible() {
    let turns = Turns::default();
    let human = turns.register(new_turn("t1", "h", "p"));
    assert!(!human.is_preemptible());
    let machine = turns.register(NewTurn {
        kind: Kind::Machine,
        ..new_turn("t2", "m", "p")
    });
    assert!(machine.is_preemptible());
    turns.mark_files_edited("m");
    assert!(machine.files_edited() && machine.is_preemptible());
    turns.mark_mutated("m");
    assert!(machine.mutated() && machine.mutated_at().is_some() && !machine.is_preemptible());
    turns.end(&machine, completed());
    assert!(!machine.is_preemptible());
}

/// `turn-preemption.test.ts`.
#[test]
fn a_call_is_mutating_unless_it_clearly_reads() {
    use marvin_turns::registry::is_mutating_call;
    for tool in ["Edit", "Write", "NotebookEdit", "MultiEdit"] {
        assert!(is_mutating_call(tool, &json!({})), "{tool}");
    }
    for tool in ["Read", "Grep", "Glob", "WebFetch"] {
        assert!(!is_mutating_call(tool, &json!({})), "{tool}");
    }
    let bash = |c: &str| is_mutating_call("Bash", &json!({"command": c}));
    for read in [
        "git status",
        "git log --oneline",
        "ls -la",
        "rg foo",
        "cat x.ts",
        "pwd",
    ] {
        assert!(!bash(read), "{read}");
    }
    for write in [
        "rm -rf build",
        "git commit -m x",
        "npm install",
        "make e2e",
        "./deploy.sh",
    ] {
        assert!(bash(write), "{write}");
    }
    assert!(is_mutating_call("Bash", &json!({})));
    assert!(is_mutating_call("Bash", &json!({"command": 42})));
}

/// Plan 5.2 point 9: a preemption and a write never both win.
#[test]
fn a_preemption_and_a_write_exclude_each_other() {
    let turns = Turns::default();
    for round in 0..500 {
        let turn = turns.register(NewTurn {
            kind: Kind::Machine,
            ..new_turn("t", &format!("s{round}"), "p")
        });
        let (wrote, preempted) = std::thread::scope(|scope| {
            let write = scope.spawn(|| turn.claim_write());
            let preempt = scope.spawn(|| turns.preempt(&turn));
            (
                write.join().expect("write"),
                preempt.join().expect("preempt"),
            )
        });
        assert_ne!(wrote, preempted);
        assert_eq!(turn.aborted(), preempted);
        assert!(!preempted || !turn.claim_write());
    }
}

#[test]
fn a_human_turn_is_never_preempted() {
    let turns = Turns::default();
    let turn = turns.register(new_turn("t", "s", "p"));
    assert!(!turns.preempt(&turn));
    assert!(!turn.ended() && !turn.aborted());
}
