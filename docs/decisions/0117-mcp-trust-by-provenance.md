# ADR-0117 — An MCP server is trusted for where it comes from, not for its name

**Status:** Accepted · **Date:** 2026-09-21

## Context

MARVIN's own MCP servers run inside the engine and do not ask before each call. A tool call carries only a name such as `mcp__marvin-memory__remember`. A plugin or a settings file could bring a server with the same name, and a rule that looks at the name would trust it. The `claude` program says with each permission question where a server was configured, so the gate can ask for the origin.

## Decision

1. **Trust needs a name and an origin.** The names are `marvin-graph`, `marvin-memory`, `marvin-backlog`, `marvin-control` and `marvin-obsidian`. The origin must be `sdk`, which is how the program reports a server that its host serves itself. Then the call is `auto`.
2. **A server with one of these names and any other origin is `confirm`.** So is one whose origin cannot be read. `gate.mcp_provenance` is recorded.
3. **When the program does not say the origin at all, the name decides**, and `gate.mcp_provenance_missing` is recorded. Refusing would stop every MARVIN tool if the program ever left the field out.
4. **Every other MCP server is `confirm`**, plugins included ([ADR-0053](./0053-plugins-as-local-plugin-loader.md)). The Playwright server has its own table in [ADR-0045](./0045-playwright-mcp-gated.md), and it counts only for the server that MARVIN starts: one of that name from a settings file or a plugin is `confirm` as a whole.
5. **Trust has exceptions:**
   - `obsidian_init` is `confirm`, because it writes outside the project ([ADR-0089](./0089-obsidian-trust-with-a-consent-exception.md));
   - `worktree_remove` with `force` asks in `gated` and `auto`, because it discards work;
   - a subagent may not use `schedule_wakeup`, `run_background_job`, `cancel_wakeup`, `cancel_background_job`, `worktree_create`, `worktree_merge`, `worktree_sweep`, `worktree_remove`, `remember`, `backlog_add`, `backlog_resolve`, `backlog_update` or `backlog_claim`;
   - a control tool that the gate does not know is refused to a subagent and in a read-only turn.
6. **`marvin-supervise` is refused in every turn this gate classifies.** These are the supervisor's tools, and a tab has no use for them ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)).
7. **`confirm` means here what it means everywhere:** a card in `gated`, a run without a card in `auto` and `full`, and a refusal for a subagent and in a read-only turn.
8. **Who may answer a card of an MCP tool is stricter than whether there is one.** The gate writes on the card whether the server is MARVIN's (`foreignServer`), from the origin. A server with a borrowed name counts as foreign, the Playwright name included, and so does one whose origin the program does not say. Only the user allows such a card: not the supervisor, not a mandate, not another program ([ADR-0127](./0127-a-supervisor-session-oversees-the-tabs.md)). In a turn the supervisor touched, such a call always asks. Point 3 stays as it is for the question whether a call needs a card at all.

## Consequences

- A plugin cannot take MARVIN's trust by taking its name.
- In `auto` and `full` a foreign server runs without a question. The origin decides about a card, and only `gated` shows one. For a subagent and in Ask and Plan turns the call is refused.
- Without the origin field the check falls back to the name. The record shows that this happened; nothing alerts the user.

## Where it is enforced

- `rust/policy/src/policy.rs`: `mcp_tool_policy`, `is_trusted_mcp_name`, `TRUSTED_MCP_CONFIRM_EXCEPTIONS`, `marvin_tool_refusal`, `discards_work`.
- `rust/policy/src/gate.rs`: `classify_tool_call`, the two records.
- `rust/runner/src/gate.rs`: the origin as the program reports it, and what the card says of it (`rust/policy/src/mcp_words.rs`: `from_own_server`).
- Tests: `rust/policy/tests/marvin_tools.rs`, `rust/policy/tests/originals.rs`, `rust/runner/tests/gate.rs`.

## Alternatives not taken

- Names only: any plugin can choose a name.
- Refuse when the origin is missing: one change in the program would stop every MARVIN tool.
