//! `bash-source-access.test.ts` (commands of the shapes tabs run), the pure
//! cases of `own-consequence-close.test.ts` and the commit gate and close of
//! `plan-seed.test.ts`. Seeding and ticking a plan are the plan crate's; the
//! settling of own-change items is the runner's.

#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;

use common::*;
use marvin_hooks::*;
use serde_json::json;

const ROOT: &str = "/p/shop";

/// One line per access: kind, tool, `narrow`, files, directories.
fn kinds_of(command: &str) -> Vec<String> {
    let short = |p: &str| {
        if p == ROOT {
            ".".to_string()
        } else {
            p.replace(&format!("{ROOT}/"), "")
        }
    };
    classify_bash_source_access(command, ROOT, ROOT)
        .iter()
        .map(|a| {
            let kind = if a.kind == Kind::Read {
                "read"
            } else {
                "search"
            };
            let narrow = if a.narrow { " narrow" } else { "" };
            let list = |v: &[String]| v.iter().map(|p| short(p)).collect::<Vec<_>>().join(",");
            format!(
                "{kind} {}{narrow} [{}] [{}]",
                a.tool,
                list(&a.files),
                list(&a.dirs)
            )
        })
        .collect()
}

#[test]
fn reads_and_searches() {
    let cases: [(&str, &[&str]); 8] = [
        (
            "sed -n 36,46p src/x.tsx",
            &["read sed narrow [src/x.tsx] []"],
        ),
        ("sed -n 1,400p src/x.tsx", &["read sed [src/x.tsx] []"]),
        (
            "cd apps/web/src && cat routes/member.ts routes/types.ts && ls shell | head -200",
            &["read cat [apps/web/src/routes/member.ts,apps/web/src/routes/types.ts] []"],
        ),
        (
            "grep -rn \"403\\|x\" src/ui src/lib --include='*.ts' | grep -v \"test\\.\" | head",
            &["search grep [] [src/ui,src/lib]"],
        ),
        ("rg -n --glob '*.tsx' \"PageHero\" .", &["search rg [] [.]"]),
        (
            "head -n 60 src/Icon.tsx",
            &["read head narrow [src/Icon.tsx] []"],
        ),
        (
            "tail -n +200 src/Icon.tsx",
            &["read tail [src/Icon.tsx] []"],
        ),
        (
            "for f in src/a.ts src/b.ts; do cat $f; done",
            &["read cat [src/a.ts,src/b.ts] []"],
        ),
    ];
    for (command, want) in cases {
        assert_eq!(kinds_of(command), want, "{command}");
    }
    assert_eq!(
        kinds_of("sed -n 1,40p a.tsx; sed -n 130,270p a.tsx").len(),
        2
    );
    let three = kinds_of("cat a.tsx; sed -n 14,75p b.tsx; grep -n \"nav\\.\\|x\" c.tsx | head -40");
    assert_eq!(three.len(), 3, "{three:?}");
    assert!(three[1].contains("narrow") && three[2].starts_with("search grep"));
    assert_eq!(
        kinds_of("grep -nE \"FAIL|✗|×|Test Files\" src/q.ts | head -20").len(),
        1
    );
    let tab = format!(
        "cd {ROOT}/.marvin/worktrees/tab-b/apps && grep -rIl -i \"todo\" web/src --include=*.ts | head"
    );
    assert_eq!(
        kinds_of(&tab),
        ["search grep [] [.marvin/worktrees/tab-b/apps/web/src]"]
    );
    assert!(kinds_of("grep -rn \"PageHero\"")[0].ends_with("[.]"));
    assert!(kinds_of("awk 'NR>=10 && NR<=50' src/x.ts")[0].contains("narrow"));
    assert!(!kinds_of("awk '{print $1}' src/x.ts")[0].contains("narrow"));
    assert_eq!(
        kinds_of("find src -name '*.tsx' | xargs grep -l useQuery").len(),
        2
    );
    assert!(kinds_of("git ls-files | xargs grep -n TODO")[0].starts_with("search"));
    assert!(kinds_of("find apps/web/src -name '*.tsx'")[0].ends_with("[apps/web/src]"));
}

#[test]
fn what_is_no_source_read() {
    for command in [
        "rg -n --glob '*.tsx' \"PageHero\"",
        "rg -n --glob '*.md' \"Scope of Done\" docs",
        "grep -n \"0473\" INDEX.md | cut -c1-120; grep -n \"Scope of Done\" -A 12 0475-x.md",
        "grep -nE \"FAIL |ERROR\\]\" /tmp/d1.log | head",
        "tail -40 /tmp/d1.log | cut -c1-220",
        "sed -n 410,440p test-results/e2e/error-context.md | grep -n button",
        "cat node_modules/react/index.js",
        "grep -rn foo graphify-out",
        "cd apps/web && npx vitest run src/seed 2>&1 | tail -30",
        "pnpm test 2>&1 | grep -E 'FAIL|passed'",
        "git show HEAD:apps/web/src/x.tsx | grep -n Kebab",
        "git grep -l '^<<<<<<<'; git diff --name-only --diff-filter=U",
        "wc -l src/users.tsx; ls src/routes",
        "cat > src/x.test.tsx <<'EOF'\nimport x; cat src/secret.ts | grep x\nEOF",
        "cat >> src/queries.ts <<'EOF'\nexport const x = 1;\nEOF",
        "sed -i '' 's/a/b/' src/claims.tsx",
        "head -40 REVIEW.md",
        "find docs -name '*.md' | head",
        "python3 - <<'EOF'\ns=open('settings.tsx').read()\nEOF",
        "cat /etc/hosts; sed -n 1,20p ~/x.ts",
    ] {
        assert!(
            kinds_of(command).is_empty(),
            "{command}: {:?}",
            kinds_of(command)
        );
    }
}

fn own(id: &str) -> OwnConsequence {
    OwnConsequence {
        id: id.into(),
        title: "t".into(),
        because: "b".into(),
    }
}

#[test]
fn an_answered_item_and_a_spent_one() {
    let line = "Handed over: first-item to the supervisor — it waits on the export branch merging";
    let found = parse_handovers(line);
    assert_eq!(found["first-item"].who, "the supervisor");
    assert_eq!(
        found["first-item"].reason,
        "it waits on the export branch merging"
    );
    for loose in [
        "Handed over: first-item",
        "Handed over: first-item to x",
        "I handed over: a to b — c",
    ] {
        assert!(parse_handovers(loose).is_empty(), "{loose}");
    }
    let items = [own("first-item"), own("second-item")];
    let p = partition_own_consequences(&items, line, &HashMap::new(), 2);
    let ids = |v: &[OwnConsequence]| v.iter().map(|o| o.id.clone()).collect::<Vec<_>>();
    assert_eq!(p.handed_over[0].0.id, "first-item");
    assert_eq!(
        (ids(&p.ask), ids(&p.bypassed)),
        (vec!["second-item".to_string()], vec![])
    );
    let blocks = |n| HashMap::from([("first-item".to_string(), n)]);
    let once = partition_own_consequences(&items[..1], "", &blocks(1), 2);
    assert_eq!(ids(&once.ask), ["first-item"]);
    let spent = partition_own_consequences(&items[..1], "", &blocks(2), 2);
    assert_eq!(
        (ids(&spent.ask), ids(&spent.bypassed)),
        (vec![], vec!["first-item".to_string()])
    );
    let gap = WorkflowGap {
        own_consequences: vec![own("first-item")],
        ..WorkflowGap::default()
    };
    let (_, prompt) = build_reconcile_prompt(&gap);
    for part in [
        "Handed over: <item-id> to <who> — <reason>",
        "stays provisional",
    ] {
        assert!(prompt.contains(part), "{part}");
    }
}

fn seeded(p: &Project, session: &str) -> DesignCtx {
    DesignCtx::new(TurnSetup {
        spine_session: Some(("proj".into(), session.into())),
        ..p.setup()
    })
}

async fn commit(p: &Project, ctx: &mut DesignCtx, open: &[&str]) -> Option<String> {
    p.pre_with(
        ctx,
        "Bash",
        json!({"command": "git commit -m x"}),
        None,
        open,
    )
    .await
    .deny
}

#[tokio::test]
async fn the_plan_spine_gate() {
    let p = Project::new();
    p.gives_way("builtin:plan-spine");
    let open = ["[1] a"];
    let mut ctx = seeded(&p, "s1");
    assert_eq!(commit(&p, &mut ctx, &open).await, None);
    let deny = commit(&p, &mut ctx, &open).await.unwrap();
    assert!(
        deny.contains("plan-spine gate (ADR-0124)") && deny.contains("TodoWrite"),
        "{deny}"
    );
    p.allowed(
        &mut ctx,
        "TodoWrite",
        json!({"todos": [{"content": "[1] x", "status": "completed"}]}),
    )
    .await;
    assert_eq!(commit(&p, &mut ctx, &open).await, None);
    // Two refusals a turn, then it passes.
    assert!(commit(&p, &mut ctx, &open).await.is_some());
    assert_eq!(commit(&p, &mut ctx, &open).await, None);
    // The state is the tab's, not the turn's; a tab with no plan is never held.
    assert_eq!(commit(&p, &mut seeded(&p, "s2"), &open).await, None);
    assert!(commit(&p, &mut seeded(&p, "s2"), &open).await.is_some());
    let mut chore = seeded(&p, "chore");
    assert_eq!(commit(&p, &mut chore, &[]).await, None);
    assert_eq!(commit(&p, &mut chore, &[]).await, None);
}

#[test]
fn a_close_with_seeded_steps_open() {
    let close = "All done.\n\n**Scope met:** everything.\n<!-- marvin:scope-met -->";
    let open = vec!["[3] Run the tests until green".to_string()];
    assert_eq!(
        decide_seeded_close(close, &open).unwrap().kind,
        CloseKind::SeededStepsOpen
    );
    assert_eq!(decide_seeded_close(close, &[]), None);
    assert_eq!(decide_seeded_close("Still working on [3].", &open), None);
    let p = Project::new();
    let mut ctx = p.ctx();
    let stop = |ctx: &mut DesignCtx, active| {
        let facts = CloseFacts {
            last_message: close,
            stop_hook_active: active,
            turn: TurnFacts {
                machine_turn: true,
                seeded_open: vec!["[5] Merge".into()],
                ..TurnFacts::default()
            },
            backlog: None,
            skills: None,
        };
        turn_close(ctx, &facts).output
    };
    assert_eq!(stop(&mut ctx, false)["decision"], "block");
    for _ in 0..4 {
        assert_eq!(stop(&mut ctx, true)["decision"], "block");
    }
    // Two refusals a turn when the user lets it give way.
    p.gives_way("builtin:plan-spine");
    let mut ctx = p.ctx();
    assert_eq!(stop(&mut ctx, false)["decision"], "block");
    assert_eq!(stop(&mut ctx, true)["decision"], "block");
    assert_eq!(stop(&mut ctx, true), json!({}));
}
