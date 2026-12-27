//! `plan-seed.test.ts`. The cases of the commit gate, the close hook and the
//! one reading the turn runner's source belong to units outside this crate.

use marvin_base::paths::DataDir;
use marvin_notes::plans::seed::*;
use marvin_notes::plans::spine::apply_todos_to_spine;
use marvin_notes::plans::state::{read_plan_state, write_plan_state};
use serde_json::{Value, json};

const PROJECT: &str = "seed-proj";
const SESSION: &str = "seed-sess";
const BRIEF: &str = "Work in ~/repo. Build the thing.

## What to build
A. Some context that is not a step.

## Definition of Done
- The design hook denies Bash source reads before a graph call
- In a worktree tab, graph_search finds a tab-added symbol
- Run the tests until green
- Playwright e2e suite passes
- Merge the branch into main
";

struct Fixture {
    _dir: tempfile::TempDir,
    data: DataDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("temp");
    let data = DataDir(dir.path().to_path_buf());
    Fixture { _dir: dir, data }
}

impl Fixture {
    fn seed(&self, message: &str) -> SeedResult {
        seed_spine_from_message(
            &self.data,
            PROJECT,
            SESSION,
            message,
            "2026-09-30T09:00:00.000Z",
        )
    }
    fn state(&self) -> Value {
        read_plan_state(&self.data, PROJECT, SESSION).expect("state")
    }
}

#[test]
fn reads_a_definition_of_done_list() {
    assert_eq!(
        parse_checklist(BRIEF).expect("list"),
        [
            "The design hook denies Bash source reads before a graph call",
            "In a worktree tab, graph_search finds a tab-added symbol",
            "Run the tests until green",
            "Playwright e2e suite passes",
            "Merge the branch into main",
        ]
    );
}

#[test]
fn prefers_steps_over_criteria_and_skips_nested_bullets() {
    let message = [
        "**Steps**",
        "1. [ ] **Tracer slice** \u{2014} wire the route",
        "   - a sub-bullet that is not a step",
        "2. Widen to the other layers",
        "",
        "Done when:",
        "- it works",
        "- it is tested",
    ]
    .join("\n");
    assert_eq!(
        parse_checklist(&message).expect("list"),
        [
            "Tracer slice \u{2014} wire the route",
            "Widen to the other layers"
        ]
    );
}

#[test]
fn a_bare_numbered_list_is_a_checklist_and_a_chore_is_not() {
    assert_eq!(
        parse_checklist("Please:\n1. bump the version\n2. redeploy dev").expect("list"),
        ["bump the version", "redeploy dev"]
    );
    for chore in [
        "redeploy dev please",
        "- just one bullet\n",
        "Can you check:\n- the logs\n- the build",
    ] {
        assert_eq!(parse_checklist(chore), None, "{chore}");
    }
}

#[test]
fn a_checklist_seeds_pending_steps_marks_the_session_and_reminds() {
    let f = fixture();
    let mut recorded = None;
    let r = seed_turn_spine(&f.data, PROJECT, SESSION, BRIEF, "t1", |c| {
        recorded = Some(c)
    });
    assert!(r.seeded);
    let state = f.state();
    assert_eq!(
        seeded_open_steps(&state),
        [
            "[1] The design hook denies Bash source reads before a graph call",
            "[2] In a worktree tab, graph_search finds a tab-added symbol",
            "[3] Run the tests until green",
            "[4] Playwright e2e suite passes",
            "[5] Merge the branch into main",
        ]
    );
    let checklist = recorded.expect("recorded");
    assert_eq!((checklist.steps, Some(checklist.plan_id)), (5, r.plan_id));
    let reminder = seeded_spine_reminder(&state, true).expect("reminder");
    assert!(reminder.contains("[3] Run the tests until green"));
    assert!(reminder.contains("TodoWrite"));
}

fn todo(content: &str, status: &str) -> Value {
    json!({"content": content, "status": status})
}

#[test]
fn the_seeded_spine_joins_a_tagged_batch() {
    let f = fixture();
    f.seed(BRIEF);
    let applied = apply_todos_to_spine(
        &f.state(),
        &json!([
            todo("[1] hook denies bash reads", "completed"),
            todo("[2] worktree graph", "in_progress")
        ]),
        "2026-09-30T10:00:00.000Z",
    );
    assert!(applied.joined);
    assert_eq!(seeded_open_steps(&applied.state).len(), 4);
}

#[test]
fn a_chore_and_a_wakeup_seed_nothing_and_an_open_plan_stays() {
    let f = fixture();
    let turn = |message: &str| seed_turn_spine(&f.data, PROJECT, SESSION, message, "t", |_| {});
    assert!(!turn("redeploy dev").seeded);
    assert_eq!(f.state(), Value::Null);
    assert!(!turn(&format!("[scheduled wakeup \u{2014} x]\n\n{BRIEF}")).seeded);
    assert!(f.seed(BRIEF).seeded);
    assert!(f.seed("1. another\n2. plan").reason.contains("open steps"));
}

fn tick(f: &Fixture, event: TickEvent) -> AutoTick {
    auto_tick_spine(&f.data, PROJECT, SESSION, event, "2026-09-30T11:00:00.000Z")
}

#[test]
fn maps_commands_to_the_step_kind_they_prove() {
    for (command, want) in [
        (
            "cd apps/web && npx playwright test tests/e2e",
            Some("playwright"),
        ),
        ("make fast-band", Some("fast-band")),
        ("pnpm -C sidecar test", Some("tests")),
        ("npx vitest run src", Some("tests")),
        ("pnpm build", None),
    ] {
        assert_eq!(
            command_tick_kind(command).map(TickKind::as_str),
            want,
            "{command}"
        );
    }
}

#[test]
fn a_green_run_ticks_the_one_step_that_names_it() {
    let f = fixture();
    f.seed(BRIEF);
    for (event, step, reason) in [
        (
            TickEvent::Job {
                command: "npx vitest run",
            },
            3,
            "tests",
        ),
        (
            TickEvent::Job {
                command: "npx playwright test",
            },
            4,
            "playwright",
        ),
        (TickEvent::Merge, 5, "merge"),
    ] {
        let r = tick(&f, event);
        assert_eq!((r.ticked, r.reason.as_str()), (Some(step), reason));
    }
    let state = f.state();
    assert_eq!(seeded_open_steps(&state).len(), 2);
    assert!(state.get("lastTodoAt").is_some());
}

#[test]
fn refuses_to_guess_between_two_candidates_or_none() {
    let f = fixture();
    f.seed("## Steps\n1. unit tests for the parser\n2. unit tests for the gate\n3. write docs");
    assert_eq!(
        tick(
            &f,
            TickEvent::Job {
                command: "pnpm test"
            }
        )
        .ticked,
        None
    );
    assert_eq!(tick(&f, TickEvent::Merge).ticked, None);
    assert_eq!(seeded_open_steps(&f.state()).len(), 3);
}

#[test]
fn never_touches_a_plan_it_did_not_seed() {
    let f = fixture();
    let plan = json!({"activePlanId": "p", "plans": [{"id": "p", "steps": [{"content": "run tests", "status": "pending"}]}]});
    write_plan_state(&f.data, PROJECT, SESSION, &plan).expect("write");
    let r = tick(
        &f,
        TickEvent::Job {
            command: "pnpm test",
        },
    );
    assert_eq!((r.ticked, r.reason.as_str()), (None, "no seeded plan"));
}

#[test]
fn client_saves_keep_the_seeded_flag_and_an_unseen_seeded_plan() {
    let f = fixture();
    f.seed(BRIEF);
    let state = f.state();
    let seeded = state["plans"][0].clone();
    let id = seeded["id"].clone();
    let echoed = json!({"plans": [{"id": id, "title": "t", "text": "", "steps": seeded["steps"]}], "activePlanId": id});
    assert_eq!(
        merge_client_plan_state(&state, &echoed)["plans"][0]["seeded"],
        true
    );
    let blind = merge_client_plan_state(
        &state,
        &json!({"plans": [{"id": "mine", "steps": []}], "activePlanId": "mine", "lastTodoAt": "2026-09-30T08:00:00.000Z"}),
    );
    let ids: Vec<&Value> = blind["plans"]
        .as_array()
        .expect("plans")
        .iter()
        .map(|p| &p["id"])
        .collect();
    assert_eq!(ids, [&json!("mine"), &id]);
    let removed = merge_client_plan_state(
        &state,
        &json!({"plans": [], "lastTodoAt": "2026-09-30T09:00:00.000Z"}),
    );
    assert_eq!(removed["plans"], json!([]));
}
