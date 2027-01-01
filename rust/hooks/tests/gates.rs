//! `graph-pointer-gate.test.ts`, `git-grep-binary-skip.test.ts`,
//! `hook-decisions.test.ts`, the design-hook part of `job-gate.test.ts` and of
//! `gate-fail-closed.test.ts`.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use marvin_hooks::*;
use serde_json::{Value, json};

const JOB: &str = "mcp__marvin-control__run_background_job";

fn source(n: usize) -> String {
    (0..n)
        .map(|i| format!("export const v{i} = {i};"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn project() -> Project {
    let p = Project::new();
    p.graph();
    p.write("src/feature/big.ts", &source(600));
    p.write("src/feature/small.ts", &source(40));
    p.write("src/other/far.ts", &source(300));
    p
}

async fn graph_call(p: &Project, ctx: &mut DesignCtx, tool: &str, text: &str) {
    let tool = format!("mcp__marvin-graph__{tool}");
    p.allowed(ctx, &tool, json!({"query": "x"})).await;
    let event = json!({"hook_event_name": "PostToolUse", "tool_name": tool, "tool_input": {},
        "tool_response": {"content": [{"type": "text", "text": text}]}});
    post_tool_use(ctx, &event).await;
}

#[tokio::test]
async fn shell_reads_wait_for_the_graph() {
    let p = project();
    let mut ctx = p.ctx();
    let deny = p
        .bash(&mut ctx, "cat src/feature/big.ts")
        .await
        .deny
        .unwrap();
    assert!(deny.contains("graphify-first: Bash read"), "{deny}");
    let deny = p
        .bash(&mut p.ctx(), "sed -n 1,20p src/feature/small.ts")
        .await
        .deny
        .unwrap();
    assert!(deny.contains("graphify-first"));
    let mut ctx = p.ctx();
    for command in [
        "npx vitest run src/feature 2>&1 | tail -30",
        "pnpm build",
        "git diff --stat HEAD -- src/feature/big.ts",
        "grep -n ERROR /tmp/build.log | head",
        "wc -l src/feature/big.ts",
        "ls src/feature",
    ] {
        assert_eq!(p.bash(&mut ctx, command).await.deny, None, "{command}");
    }
}

#[tokio::test]
async fn the_pointer_rule_ships_as_one_nudge() {
    let p = project();
    let mut ctx = p.ctx();
    graph_call(
        &p,
        &mut ctx,
        "graph_search",
        "hits: big [src/feature/big.ts]",
    )
    .await;
    let first = p.bash(&mut ctx, "cat src/other/far.ts").await;
    assert_eq!(first.deny, None);
    assert!(first.context.unwrap().contains("graph-pointer"));
    let second = p.bash(&mut ctx, "cat src/other/far.ts").await;
    assert_eq!((second.deny, second.context), (None, None));
}

/// A turn after one graph result, with the rule at `deny`.
async fn pointed(p: &Project, text: &str) -> DesignCtx {
    p.rows(vec![row(
        "builtin:graph-pointer",
        "deny",
        json!({"builtin": true,
        "message": marvin_practice::builtin_seed_message("builtin:graph-pointer")}),
    )]);
    let mut ctx = p.ctx();
    graph_call(p, &mut ctx, "graph_search", text).await;
    ctx
}

#[tokio::test]
async fn the_pointer_rule_at_deny() {
    let p = project();
    let mut ctx = pointed(&p, "- big [src/feature/big.ts:120]").await;
    let deny = p
        .bash(&mut ctx, "cat src/feature/big.ts")
        .await
        .deny
        .unwrap();
    for part in ["graph-pointer (ADR-0124)", "sed -n 'X,Yp'", "600 lines"] {
        assert!(deny.contains(part), "{deny}");
    }
    for narrow in [
        "sed -n 100,160p src/feature/big.ts",
        "head -n 80 src/feature/big.ts",
        "cat src/feature/small.ts",
        "rg -n \"v12\" src/feature",
        "grep -n \"v12\" src/other/far.ts",
    ] {
        assert_eq!(p.bash(&mut ctx, narrow).await.deny, None, "{narrow}");
    }
    let mut ctx = pointed(&p, "found in src/feature/big.ts").await;
    let whole = p.bash(&mut ctx, "rg -n \"v12\" .").await.deny.unwrap();
    assert!(whole.contains("rg over ."), "{whole}");
    let other = p
        .bash(&mut ctx, "grep -rn \"v12\" src/other")
        .await
        .deny
        .unwrap();
    assert!(other.contains("src/other"));
    // Two refusals a turn, then it passes.
    assert_eq!(p.bash(&mut ctx, "cat src/feature/big.ts").await.deny, None);
}

#[tokio::test]
async fn own_files_worktrees_and_measure_mode() {
    let p = project();
    let mut ctx = pointed(&p, "src/feature/big.ts").await;
    p.write("src/other/new.ts", &source(500));
    p.allowed(
        &mut ctx,
        "Write",
        json!({"file_path": p.path("src/other/new.ts"), "content": ""}),
    )
    .await;
    assert_eq!(p.bash(&mut ctx, "cat src/other/new.ts").await.deny, None);

    p.write(".marvin/worktrees/tab-x/src/feature/big.ts", &source(600));
    let mut ctx = DesignCtx::new(TurnSetup {
        session_cwd: p.path(".marvin/worktrees/tab-x"),
        ..p.setup()
    });
    graph_call(&p, &mut ctx, "graph_search", "src/feature/big.ts").await;
    let deny = p
        .bash(&mut ctx, "cat src/feature/big.ts")
        .await
        .deny
        .unwrap();
    assert!(deny.contains("src/feature/big.ts (600 lines)"), "{deny}");
    assert_eq!(p.bash(&mut ctx, "rg -n v1 src/feature").await.deny, None);

    let mut ctx = DesignCtx::new(TurnSetup {
        mode: Mode::Measure,
        ..p.setup()
    });
    graph_call(&p, &mut ctx, "graph_search", "src/feature/big.ts").await;
    assert_eq!(p.bash(&mut ctx, "cat src/feature/big.ts").await.deny, None);
}

#[tokio::test]
async fn usage_is_counted_and_paths_are_lifted() {
    let p = project();
    let mut ctx = p.ctx();
    graph_call(&p, &mut ctx, "graph_search", "src/feature/big.ts").await;
    p.bash(&mut ctx, "sed -n 1,40p src/feature/big.ts").await;
    p.bash(&mut ctx, "npx vitest run | tail").await;
    p.allowed(
        &mut ctx,
        "Read",
        json!({"file_path": p.path("src/feature/small.ts")}),
    )
    .await;
    assert_eq!(
        (ctx.graph_call_count, ctx.bash_reads, ctx.file_reads),
        (1, 1, 1)
    );
    let mut ctx = p.ctx();
    let text = "callers:\n  - run() · sidecar/src/app/route.ts:42\n  - x (apps/web/src/a.tsx)";
    graph_call(&p, &mut ctx, "graph_affected", text).await;
    let mut pointers: Vec<&str> = ctx.graph_pointers.iter().map(String::as_str).collect();
    pointers.sort_unstable();
    assert_eq!(pointers, ["apps/web/src/a.tsx", "sidecar/src/app/route.ts"]);
}

/// The search the engine makes before a turn names files with a line: they are
/// pointers like those of a call the model makes.
#[tokio::test]
async fn an_answer_the_engine_gave_counts_as_a_pointer() {
    let p = project();
    let mut ctx = p.ctx();
    let answer = json!("- **parse()** \u{2014} `src/feature/big.ts:L12` (3 edges)");
    marvin_hooks::note_graph_answer(&mut ctx, "mcp__marvin-graph__graph_search", &answer);
    assert!(ctx.graph_pointers.contains("src/feature/big.ts"));
}

async fn rewritten(p: &Project, command: &str) -> Option<String> {
    let said = p.bash(&mut p.ctx(), command).await;
    let h = &said.output["hookSpecificOutput"];
    assert_eq!(h["permissionDecision"], Value::Null, "{command}");
    h["updatedInput"]["command"].as_str().map(str::to_string)
}

#[tokio::test]
async fn git_grep_skips_binaries() {
    let p = Project::new();
    for (command, want) in [
        ("git grep -n foo -- src", "git grep -I -n foo -- src"),
        ("  git grep foo | head -20", "  git grep -I foo | head -20"),
        ("git -C /tmp/x grep -n foo", "git -C /tmp/x grep -I -n foo"),
        (
            "git -C \"/tmp/my dir\" grep foo",
            "git -C \"/tmp/my dir\" grep -I foo",
        ),
        ("git grep", "git grep -I"),
        (
            "git grep -n 'a b' > out.txt && echo ok",
            "git grep -I -n 'a b' > out.txt && echo ok",
        ),
        ("git grep -n -e Ia foo", "git grep -I -n -e Ia foo"),
        ("git grep foo -- -a", "git grep -I foo -- -a"),
        (
            "git grep -n foo | grep -a bar",
            "git grep -I -n foo | grep -a bar",
        ),
    ] {
        assert_eq!(
            rewritten(&p, command).await.as_deref(),
            Some(want),
            "{command}"
        );
    }
    for command in [
        "git grep -I foo",
        "git grep -nI foo",
        "git grep -In foo",
        "git grep -a foo",
        "git grep -na foo",
        "git grep --text foo",
        "git -C x grep -I foo",
        "git status",
        "git log --grep=foo",
        "grep -rn foo src",
        "echo git grep foo",
        "cd x && git grep foo",
        "git grepper foo",
        "gitk grep",
    ] {
        assert_eq!(rewritten(&p, command).await, None, "{command}");
    }
    let input = json!({"command": "git grep x", "description": "d", "timeout": 5});
    let said = p.pre(&mut p.ctx(), "Bash", input).await;
    assert_eq!(
        said.output["hookSpecificOutput"]["updatedInput"],
        json!({"command": "git grep -I x", "description": "d", "timeout": 5})
    );
}

#[tokio::test]
async fn a_project_skill_called_by_its_bare_name() {
    let p = Project::new();
    p.write(".marvin/skills/server-ssh/SKILL.md", "x\n");
    let mut ctx = DesignCtx::new(TurnSetup {
        spine_session: Some(("proj".into(), "s1".into())),
        ..p.setup()
    });
    let said = p
        .pre(
            &mut ctx,
            "Skill",
            json!({"skill": "server-ssh", "args": "x"}),
        )
        .await;
    assert_eq!(
        said.output,
        json!({"hookSpecificOutput": {"hookEventName": "PreToolUse",
            "updatedInput": {"skill": "marvin-project-local:server-ssh", "args": "x"}}})
    );
    assert!(
        said.effects.iter().any(
            |e| matches!(e, Effect::SkillRan(name) if format!("{name:?}").contains("server-ssh"))
        ),
        "{:?}",
        said.effects
    );
}

#[tokio::test]
async fn ordinary_jobs_pass_and_a_broken_one_is_refused() {
    let p = Project::new();
    p.graph();
    let mut ctx = p.ctx();
    for command in [
        "npm test",
        "npm run build",
        "npm ci",
        "npm install",
        "npm run lint",
        "npm run dev",
        "pnpm build",
        "pnpm test",
        "pnpm install --frozen-lockfile",
        "pnpm -r typecheck",
        "yarn test",
        "yarn build",
        "bun test",
        "bun run build",
        "npx playwright test",
        "npx playwright install chromium",
        "npx vitest run",
        "npx tsc --noEmit",
        "npx eslint .",
        "npx biome check",
        "cargo build",
        "cargo build --release",
        "cargo test",
        "cargo clippy --all-targets",
        "go build ./...",
        "go test ./...",
        "make",
        "make test",
        "make build",
        "make e2e",
        "mvn -q test",
        "mvn -B verify",
        "./mvnw verify",
        "gradle build",
        "./gradlew test",
        "pytest -q",
        "python -m pytest tests",
        "pip install -r requirements.txt",
        "uv sync",
        "poetry install",
        "swift build",
        "swift test",
        "xcodebuild -scheme App build",
        "docker build -t app:dev .",
        "docker compose up -d",
        "docker compose build",
        "terraform plan",
        "bundle install",
        "bundle exec rspec",
        "dotnet test",
        "CI=1 npm test",
        "NODE_ENV=production npm run build",
        "cd web && npm run build",
        "npm run build 2>&1 | tail -40",
        "npm test > /tmp/test.log 2>&1",
        "rm -rf dist && npm run build",
        "timeout 600 npm test",
        "for i in 1 2 3; do npm test; done",
        "until curl -sf localhost:5173; do sleep 2; done",
        "npm run dev & sleep 5; npx playwright test; kill $!",
    ] {
        let said = p
            .pre(
                &mut ctx,
                JOB,
                json!({"command": command, "reason": "a job"}),
            )
            .await;
        assert_eq!(said.deny, None, "{command}");
    }
}

/// `design-hooks.test.ts`, search-stdin gate: a search with no path reads an
/// input that never closes.
#[tokio::test]
async fn a_search_with_no_path_is_refused_twice() {
    let p = Project::new();
    let mut ctx = p.ctx();
    let refused = |said: Said| said.deny.is_some_and(|d| d.contains("search-stdin gate"));
    for command in [
        "rg foo .",
        "rg -l foo src/ apps/api",
        "rg -n -e Foo -g '*.ts' dir",
        "rg -A3 foo file.ts",
        "rg --type java Foo -- .",
        "echo x | rg foo",
        "cat f | grep -c x",
        "rg foo < file",
        "rg foo </dev/null",
        "rg foo <<'EOF'\nline\nEOF",
        "rg --files | head",
        "rg --version",
        "git grep foo",
        "find . -name '*.ts' | xargs grep -l foo",
        "rg 'a|b' .",
        "grep -e foo -e bar file",
        "ls",
    ] {
        assert!(!refused(p.bash(&mut ctx, command).await), "{command}");
    }
    for command in [
        "rg -l \"\\bX\\b\" --type java",
        "for A in X Y; do echo \"$(rg -l \"$A\" --type java | rg -v x)\"; done",
        "rg foo | head -5",
        "grep -rn TODO",
        "rg -n -i 'transfer' -g '*.ts'",
        "rg -tjava -e Foo",
        "cd /repo && rg -c foo",
        "JAVA_HOME=/x rg foo",
        "/opt/homebrew/bin/rg foo",
    ] {
        assert!(refused(p.bash(&mut p.ctx(), command).await), "{command}");
    }
    let mut ctx = p.ctx();
    for _ in 0..2 {
        assert!(refused(p.bash(&mut ctx, "rg -l Foo --type java").await));
    }
    assert!(!refused(p.bash(&mut ctx, "rg -l Foo --type java").await));
}

/// `design-hooks.test.ts`, command-retry nudge.
#[tokio::test]
async fn a_failed_command_run_again_is_remarked_once() {
    let p = Project::new();
    let mut ctx = p.ctx();
    assert_eq!(p.bash(&mut ctx, "npm test").await.context, None);
    let failed = |command: &str| json!({"tool_name": "Bash", "tool_input": {"command": command}});
    tool_failed(&mut ctx, &failed("npm   test"));
    let remark = p.bash(&mut ctx, "npm test").await.context.unwrap();
    assert!(remark.contains("already failed once"), "{remark}");
    assert_eq!(p.bash(&mut ctx, "npm test").await.context, None);
    assert_eq!(
        p.bash(&mut ctx, "npm test -- --runInBand").await.context,
        None
    );

    // A refused command did not run, so it did not fail.
    let first = p.bash(&mut ctx, "rg -l Foo").await.deny.unwrap();
    assert_eq!(p.bash(&mut ctx, "rg -l Foo").await.deny.unwrap(), first);
}

/// `hook-decisions.test.ts`: a changed input is dropped when one hook answers
/// `allow` with it and another asks, so none does.
#[test]
fn no_hook_answers_allow() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        for after in text.split("permissionDecision").skip(1) {
            let near: String = after.chars().take(12).collect();
            assert!(!near.contains("allow"), "{path:?}: {near}");
        }
    }
}

/// `practice.test.ts`: counters, the notice and the metric flow through.
#[tokio::test]
async fn an_accepted_nudge_reaches_the_model_and_is_counted() {
    let p = Project::new();
    let condition = json!({"counter": "sourceFilesRead", "op": "gte", "value": 2});
    let trigger = json!({"tool": "^Read$", "conditions": [condition]});
    p.rows(vec![row(
        "hook-r",
        "nudge",
        json!({"trigger": trigger, "message": "do the thing"}),
    )]);
    let mut ctx = p.ctx();
    for file in ["a.ts", "b.ts"] {
        p.allowed(&mut ctx, "Read", json!({"file_path": p.path(file)}))
            .await;
    }
    let said = p.read(&mut ctx, "c.ts").await;
    assert_eq!(said.deny, None);
    assert!(said.context.unwrap().contains("do the thing"));
    let fired = |e: &Effect| matches!(e, Effect::RuleFired { id, bypass: false } if id == "hook-r");
    assert!(said.effects.iter().any(fired));
}

#[tokio::test]
async fn a_long_document_read_whole_gets_one_note() {
    let p = project();
    let long = "# Guide\n\ntext\n".repeat(150);
    for file in ["docs/guide.md", "docs/plan.md", "docs/new.md"] {
        p.write(file, &long);
    }
    p.write(".marvin/notes.md", &long);
    p.write("docs/short.md", "# Short\n");
    let known = [
        "docs/guide.md",
        "docs/plan.md",
        "docs/short.md",
        ".marvin/notes.md",
    ]
    .map(|f| json!({"id": f, "label": f, "source_file": f}));
    p.write(
        "graphify-out/knowledge/graph.json",
        &json!({"nodes": known, "links": []}).to_string(),
    );
    // Never a refusal, whatever the tier of the rule.
    p.rows(vec![row(
        "builtin:graph-pointer",
        "deny",
        json!({"builtin": true, "message": ""}),
    )]);
    let mut ctx = p.ctx();
    let whole = |file: &str| json!({"file_path": p.path(file)});
    let part = json!({"file_path": p.path("docs/guide.md"), "limit": 40});
    let silent = [
        part,
        whole("docs/short.md"),
        whole("docs/new.md"),
        whole(".marvin/notes.md"),
    ];
    for input in silent {
        let said = p.pre(&mut ctx, "Read", input.clone()).await;
        assert_eq!((said.deny, said.context), (None, None), "{input}");
    }
    let first = p.pre(&mut ctx, "Read", whole("docs/guide.md")).await;
    assert_eq!(first.deny, None);
    let note = first.context.expect("a note");
    assert!(
        note.contains("'outline'") && note.contains("docs/guide.md"),
        "{note}"
    );
    // Once per session, not per turn.
    let mut later = p.ctx();
    let again = p.pre(&mut later, "Read", whole("docs/guide.md")).await;
    assert_eq!((again.deny, again.context), (None, None));
    let shell = p.bash(&mut later, "cat docs/plan.md").await;
    assert!(shell.context.expect("a note").contains("docs/plan.md"));
    let cut = p.bash(&mut later, "cat docs/plan.md | head -5").await;
    assert_eq!((cut.deny, cut.context), (None, None));
}
