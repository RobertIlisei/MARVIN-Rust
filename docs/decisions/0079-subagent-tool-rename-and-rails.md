# ADR-0079 — The dispatch tool has two names, and subagents have limits

**Status:** Accepted · **Date:** 2026-08-29

## Context

Claude Code calls its subagent tool `Agent`. It also has an older name, `Task`, and the program's start-up message can still say `Task` while the calls say `Agent`. A check that knows only one of the names stops matching without any error, and then a subagent of any type starts unchecked.

Subagents also need limits that do not depend on the prompt: how deep they may nest, how many may run, and when a runaway one stops.

## Decision

1. **Both names mean a dispatch.** `is_subagent_dispatch` accepts `Task` and `Agent`. The gate, the graph-extraction change, the advisor rules and the verdict reader all use it. An unknown tool that looks like a dispatch is handled by [ADR-0088](./0088-rename-canary-for-the-dispatch-tool.md).
2. **Which types start without asking:** `scout`, `advisor`, `general-purpose`, `graph-extractor`, `Explore`, `Plan`, `implementer`. The list is closed; adding a type needs a decision record.
3. **Everything else asks.** A dispatch without a type, and a type that is not on the list, such as a plugin's agent or `claude`, is a `confirm`: a card in `gated` mode, allowed in `auto` and `full`, refused when a subagent makes it.
4. **Depth and number.** Each turn runs with `CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH=2` and `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS=8`. A value that is already in the engine's environment is kept.
5. **No forks.** `CLAUDE_CODE_FORK_SUBAGENT=0`: a subagent starts with its brief, not with a copy of the conversation.
6. **A turn limit for every registered agent:** scout 40, advisor 20, graph extractor 15, implementer 60.
7. **Helpers that may start no subagent have both names on their refused list:** the supervisor and the session auditor.
8. **Check a tool name against a real tool call**, never against the start-up message. This is a rule for people who change MARVIN.

## Consequences

- A runaway subagent stops at its limit, not when the user notices.
- `Explore`, `Plan`, `general-purpose` and plugin agents have no turn limit from MARVIN.
- There is no spending limit per subagent.
- The two names are also written out in the supervisor's and the auditor's lists and in the app. A third name has to be added there too.

## Where it is enforced

- `rust/policy/src/policy.rs`: `is_subagent_dispatch`, `SANCTIONED_SUBAGENT_TYPES`, `KNOWN_TOOL_NAMES`.
- `rust/runner/src/options.rs`: `turn_env`. Test: `the_environment_pins` in `rust/runner/tests/originals.rs`.
- `rust/runner/src/agents.json`: `maxTurns`. Test: `the_agents` in the same file.
- `rust/supervisor/src/gate.rs`: `DISALLOWED_TOOLS`. `rust/practice/loop/src/audit.rs`: `disallowed_tools`.
- `macos/MARVINLogic/SubagentLedger.swift`: counts dispatches under both names.

## Alternatives not taken

- **A spending limit for the whole turn:** it would stop long, legitimate work of the main session.
- **A lower effort for scouts by default:** a loss of quality that nobody asked for.
