# ADR-0004 — Every tool call passes one gate before it runs

**Status:** Accepted · **Date:** 2026-04-17

## Context

MARVIN edits files and runs commands on the user's machine. A review that happens after the call has run, or in the window that shows it, cannot undo anything. The decision has to be made before the tool runs, for each call, and it must be able to wait for a person.

The `claude` program asks its host before it runs a tool. The engine is that host, so it can answer allow or deny, or hold the question open until the user has answered a card.

## Decision

1. **One gate answers every permission question.** The engine starts the `claude` program with permission mode `default` in every posture, so the program always asks. There is one place in the engine that can allow a call, and a call that does not reach it is refused.
2. **The gate runs in every posture.** The permission strategy decides what happens to a call that needs consent, never whether the call is classified. The strategies are in [ADR-0015](./0015-auto-mode-policy-floor-and-audit-log.md) and [ADR-0115](./0115-full-auto-is-the-third-posture.md); the mode (Ask, Agent, Plan) is separate, see [ADR-0036](./0036-ask-agent-plan-modes.md).
3. **Three classes.** `auto` runs. `confirm` raises a card in `gated` and runs with an audit line in `auto` and `full`. `deny` is refused in every strategy, with no card.
4. **Classes of the built-in tools.** `Read`, `Grep` and `Glob` are `auto`. `Edit`, `Write`, `NotebookEdit`, `Bash`, `WebFetch`, `WebSearch` and a subagent dispatch (`Agent`, `Task`) are `confirm`, with these exceptions: a `Bash` command proven to only read this project's files is `auto`, a dispatch of a sanctioned subagent type is `auto`, and the refusals in ADR-0015 come first. MCP tools have their own rules, see [ADR-0117](./0117-mcp-trust-by-provenance.md) and [ADR-0045](./0045-playwright-mcp-gated.md).
5. **Other built-in tools of the `claude` program.** `Monitor` and `PowerShell` are judged as `Bash`. `Workflow`, `RemoteTrigger`, `CronCreate`, `CronDelete`, `PushNotification`, `Artifact`, `ClaudeDesign`, `SendUserFile`, `SendFeedback`, `ShareOnboardingGuide`, `SavePlugin`, `PublishPlugin`, `SendToProject`, `CodeHost` and `McpEvents` are `confirm` in the main loop and refused to a subagent and in a read-only turn. `ScheduleWakeup`, `EnterWorktree`, `ExitWorktree`, `ListAgents` and `Yield` are not offered to the main loop. A call that comes all the same is refused in every posture and mode, with no card, and the refusal says what to do instead. A list names the tools that only read, plan, track or talk to the user or to the subagents of the turn; they are `auto`, and `SendMessage` is one of them within [ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md). **A tool that is on no list asks in every posture,** is refused to a subagent, in a read-only turn and without a window, and is recorded as `gate.unknown_tool` with its name. When the program names such a tool as it starts, the engine logs it once per name and program version (`program.unknown_tool`).
6. **It fails closed.** A call without an id, an input a rule cannot read, a session tree that cannot be read, a fault inside the gate, and a call that arrives after its turn has ended are refused. A command that costs the classifier more than its work budget is refused, never allowed.
7. **In-process tools are checked again when they run.** A MARVIN tool other than a listed read runs only if it redeems a one-time grant for exactly the tool and the input that the gate allowed.
8. **The posture can narrow while a turn runs, never widen.** A change to a stricter strategy or mode applies to the next call of a running turn.
9. **A card is one question.** It is keyed by turn and tool call and waits in the engine. It carries the tool, the input and the reason. When several rules ask about one call, the user sees one card with all reasons, and in `gated` no second card follows.
10. **Answers.** `POST /api/confirm` takes `turnId`, `toolUseId`, `decision` (`allow` or `deny`) and optionally `message` and `updatedInput`. The first answer wins. An input edited in the card is judged again: the edit is consent to what was asked, never to a refusal. The end or the stop of a turn denies its open cards. A window that attaches later still gets the open cards.
11. **Who answered is recorded.** Each decision is written to the transcript as `confirm.decision` with `answeredBy` `user`, `supervisor` or `external`. When the app has given the engine the user's key, a request without that key is `external`: it cannot change the input of a card, and cannot allow a card that only the user may allow unless the user has set a switch for that. See [ADR-0151](./0151-a-mandate-lets-the-supervisor-act-for-the-user.md).
12. **Only the ordinary `gated` card has a time limit** (ADR-0015). Every other card waits for a person.

## Consequences

- A refused tool never runs. There is no moment in which the call runs before the user can say no.
- The gate reads what a call says. It is not a sandbox: a script that is already on disk can do more than its command line shows. The optional sandbox is [ADR-0150](./0150-an-opt-in-sandbox-for-the-shell-commands.md).
- Cards live in the memory of the engine. When the engine stops, open cards are gone with the turn.
- An engine started without the user's key cannot tell the user from another program on the machine and records every answer as `user`.
- Another program of the same user that reaches the port can allow an ordinary `gated` card as it stands. The answer is recorded as `external`.
- A new built-in tool of the `claude` program asks each time until the gate is taught about it.

## Where it is enforced

- `rust/runner/src/gate.rs`: `Gate`, `live`, `ladder`, `ask_once`, `ask_gated`, `refused_edit`; tests in `rust/runner/tests/gate.rs` and `rust/runner/tests/ungated.rs`.
- `rust/policy/src/gate.rs`: `classify_tool_call`, and `rust/policy/src/policy.rs`: `tool_policy`.
- `rust/policy/src/work.rs`: the work budget; `rust/policy/tests/work_budget.rs`.
- `rust/turns/src/confirms.rs`: the open cards; `rust/turns/src/answer.rs`: answers and their record; `rust/app/src/turn/routes.rs`: `confirm`, `confirm_answer`.
- `rust/app/src/user_key.rs`: whose request it is.
- `macos/MARVIN/ConfirmSheet.swift`: the cards in the app.

## Alternatives not taken

- Run the `claude` program with permissions skipped and filter in the window: the tool has already run when the window sees it.
- Let the `claude` program prompt by itself: it asks a person at a terminal, and has no class between "ask for everything" and "ask for nothing".
- Run the tools in the engine: a second copy of tools that Claude Code maintains.
