# The protocol between the engine and the bundled `claude` program

Agent SDK 0.3.354, program 2.1.354, macOS arm64, 2026-12-27. Described from
observed traffic and from reading `sdk.mjs` / `sdk.d.ts`; no SDK code is copied.
The protocol is not a public contract: re-check after every SDK bump (last
section).

Marks: **O** observed in real traffic with the real program. **F** observed
between the TypeScript SDK and a fake program (argv, environment, first
messages). **R** read only. **?** unknown.

Implementation: `rust/claude-cli` (`marvin-claude`).

## 1. Starting the program

The SDK runs the program directly (a `.js` / `.mjs` path is run with `node`),
with three pipes, the given `cwd` and the given environment. One program per
`query()`. **O**

### argv, in this order

| Argument | From option | Mark |
|---|---|---|
| `--output-format stream-json --verbose --input-format stream-json` | always | O |
| `--effort=` | `effort` | O |
| `--max-turns=` | `maxTurns` | F |
| `--model=` | `model` | O |
| `--permission-prompt-tool=stdio` | `canUseTool` set | O |
| `--resume=` | `resume` | O |
| `--allowedTools=a,b` | `allowedTools`, non-empty | O |
| `--disallowedTools=a,b` | `disallowedTools`, non-empty | O |
| `--tools=a,b` (`--tools=` for none) | `tools` | F |
| `--setting-sources=a,b` (`=` for none) | `settingSources` | O |
| `--permission-mode=` | `permissionMode` | O |
| `--include-partial-messages` | `includePartialMessages` | O |
| `--await-initialize` | servers or other values travel in `initialize` | O |
| `--plugin-dir=` (repeated) | `plugins` | O |
| `--fork-session`, `--resume-session-at=`, `--session-id=`, `--no-session-persistence` | same names | F |
| `--settings <json>` | `settings` with `settingsDelivery: "argv"`; `sandbox` is merged in as its `sandbox` key, `failIfUnavailable` defaulting to true | O |

A value starting with `-` is glued with `=`. Not used by MARVIN and not built in
the crate: `--thinking*`, `--max-budget-usd`, `--task-budget`, `--agent`,
`--betas`, `--json-schema`, `--debug*`, `--fallback-model`, `--add-dir`,
`--strict-mcp-config`, `--continue`, `--managed-settings`, `extraArgs`. **R**

External MCP servers (stdio, http) are **not** on argv: `mcpServersDelivery`
defaults to `initialize`. **O** (stdio; http **R**)

### Environment

`options.env` replaces the environment (absent: the parent's is inherited).
On top of it the SDK: sets `CLAUDE_CODE_ENTRYPOINT=sdk-ts` and
`CLAUDE_AGENT_SDK_VERSION` when unset; `CLAUDE_CODE_SDK_READS_SESSION_STATE=1`
when absent; `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=true` with
`enableFileCheckpointing`; `BUN_ENABLE_CRASH_REPORTING=0` unless crash
reporting is configured; removes `NODE_OPTIONS`; removes `DEBUG`, or sets it to
`1` when `DEBUG_CLAUDE_AGENT_SDK` is truthy. **F** (the OpenTelemetry
`TRACEPARENT` injection is **R** and not built.)

## 2. Lines

One JSON object per line in each direction.

Host to program:

| `type` | Content | Mark |
|---|---|---|
| `control_request` | `request_id`, `request.subtype` | O |
| `control_response` | `response: {subtype: "success"\|"error", request_id, response\|error}` | O |
| `control_cancel_request` | `request_id` of a host request it gave up on | R |
| `user` | `message: {role, content}`, `parent_tool_use_id`, optional `uuid`, `session_id` | O |

Program to host: the same three control types, plus the message stream:
`system` (`init`, `status`, `thinking_tokens`, `session_state_changed`,
`compact_boundary`, `commands_changed`, `background_tasks_changed`,
`task_started` / `task_progress` / `task_updated` / `task_notification`), `assistant`, `user`
(tool results, interrupt notice), `result`, `stream_event`,
`rate_limit_event`, `command_lifecycle` (only for messages that carry a
`uuid`) **O**; `keep_alive`, `transcript_mirror` **R**.

The SDK does not hand to the caller: control lines, `keep_alive`,
`transcript_mirror`, and `session_state_changed` marked `sdk_host_only`. **O/R**

## 3. Order

1. Host writes `initialize`, then at once the first `user` line; it does not
   wait for the answer. Exception: with external servers, or other values that
   travel in `initialize`, the prompt is held until the program confirms
   (`mcp_servers_applied`). **O**
2. Program answers `initialize`, then `session_state_changed: running`,
   `system/init`, messages, `result`, `session_state_changed: idle`. **O**
3. String prompt: stdin is closed at the `result` when the host has nothing to
   answer (no hooks, `canUseTool` or in-process server), else at `idle`. A
   ceiling (`CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`, default 600000) ends the
   wait if `idle` never comes. **O** (ceiling **R**)
4. Streamed prompt: stdin stays open until the caller ends its input, then the
   same rule applies. Ending it early would make later permission questions
   unanswerable. **R**
5. A second user line written while a turn runs is folded into that turn: one
   `result`, and `command_lifecycle` reports the second message completed before
   the first. The transcript keeps it as a `queued_command` attachment. The
   model may read it as part of a tool result (one of two runs). **O**

### `initialize`

Fields in order: `subtype`, `hooks`, `sdkMcpServers`,
`sdkMcpServerManifests`, `systemPrompt` | `appendSystemPrompt` +
`systemPromptSnapshot`, `agents`, `mcpServers`. **O / F**

- No `systemPrompt` option sends `systemPrompt: [""]`; a string sends `[s]`; the
  `claude_code` preset sends only `appendSystemPrompt` (and `snapshot`). **F**
- Answer: `commands`, `agents`, `models`, `account` (e-mail and organisation:
  never log it), `pid`, `claude_code_version`, `current_permission_mode`,
  `hooks_applied`, output styles and more. `supportedCommands()`,
  `supportedModels()`, `accountInfo()` read this answer and send nothing. **O**

## 4. Requests from the program

| `request.subtype` | Fields | Answer (`response`) | Mark |
|---|---|---|---|
| `can_use_tool` | `tool_name`, `input`, `tool_use_id`, `permission_suggestions`, `display_name`, `description`, `mcp_server`, `agent_id`, `blocked_path`, `decision_reason*` | `{behavior:"allow", updatedInput, updatedPermissions?, toolUseID}` or `{behavior:"deny", message, interrupt, toolUseID}` | O |
| `hook_callback` | `callback_id`, `input` (event payload), `tool_use_id` | the hook's JSON output, `{}` for none | O |
| `mcp_message` | `server_name`, `message` (JSON-RPC) | `{mcp_response: <JSON-RPC reply>}`; a notification gets `{jsonrpc:"2.0",result:{},id:0}` | O |
| `elicitation`, `request_user_dialog`, `oauth_token_refresh`, `host_auth_token_refresh`, `remote_control_work_secret`, `ui_*` | only with callbacks MARVIN does not set | | R |

`control_cancel_request` cancels one of these; nothing is answered afterwards.
**O** (hook timeout).

A permission question is not asked for every call: read-only shell and reads
are allowed by the program itself, so MARVIN's PreToolUse hooks are what see
everything. **O** (reads; also any call an allow rule covers)

A denied call reaches the model as an error tool result with the message;
a denying PreToolUse hook as `PreToolUse:Bash hook error: <reason>`. **O**

### Subagents: what carries the id

Real runs, both SDKs, foreground and background subagent (`ts-`/`rs-subfg`,
`-subbg`). The id is the same string as `task_started.task_id`, which is what
`subagent-registry.ts` relies on. **O**

| Where | Field | Main-thread call |
|---|---|---|
| `can_use_tool` | `agent_id` (SDK `options.agentID`); no agent type | absent |
| PreToolUse, PostToolUse, PostToolUseFailure input | `agent_id`, `agent_type` | absent |
| `mcp_message` `tools/call` | **none**: only `params._meta["claudecode/toolUseId"]` (and `progressToken`) | same |
| message stream | `parent_tool_use_id` = the `Agent` call's id | null |

- **PreToolUse saw every subagent call** (7 of 7 per run, all with the id).
- **`can_use_tool` did not.** 4 of 7 were asked. Never asked: the `Read`, the
  `mkdir` covered by an allow rule, and the one the hook refused first.
- Refusing by id held: `Write` and `touch` in `can_use_tool`, a rule-allowed
  `mkdir` only in PreToolUse. A rule-allowed call that no hook refuses runs.
- **This reaches MARVIN today.** With `settingSources: ["user"]`, user plugins
  off and permission mode `default`, a subagent ran `node -e` that writes a file:
  the user's own `~/.claude/settings.json` allows it, `can_use_tool` was never
  sent, only PreToolUse saw it (`ts-rule`). `classifyToolCall` runs from
  `canUseTool` only, so its subagent rule, Ask mode and its other gates do not
  see calls a user allow rule covers. The fix belongs in a PreToolUse hook. **O**
- An in-process tool handler cannot know its caller: map the tool-use id from
  PreToolUse if it must.
- A background subagent's permission questions arrive after the first `result`;
  stdin must still be open. Its refusals are **not** in that or the next
  `result.permission_denials` (empty in both). **O**

Not observed: a subagent's subagent, dynamic workflows, implementer worktrees,
plugin agents.

### Hooks

Registered in `initialize`:
`{Event: [{matcher?, hookCallbackIds: ["hook_0"], timeout?}]}`. Ids count up in
registration order. `timeout` is seconds and the **program** enforces it: it
sends `control_cancel_request`, does **not** run the tool, and tells the model
the hook did not respond. **O**

### In-process MCP servers

Names in `sdkMcpServers`; each server's `initialize` result and `tools/list`
result travel in `sdkMcpServerManifests`, so the program asks only for
`tools/call`. A server with no tools has no manifest and is asked over
`mcp_message` (seen connecting in the zero-turn check). Protocol `2025-11-25`,
capabilities `{tools:{listChanged:true}}`. Each tool: `name`, `description`,
`inputSchema` (JSON Schema draft-07), `annotations?`,
`execution:{taskSupport:"forbidden"}`, `_meta?`. `alwaysLoad` is
`_meta["anthropic/alwaysLoad"]`; a tool's own `false` beats the server's
`true`. A handler error is a result with `isError: true`. **O**

Servers connect shortly after `initialize`; `mcp_status` is empty at first, in
both SDKs. **O**

## 4a. What happens when something fails (safety recordings)

Program 2.1.354, `claude-haiku-5-5`, one short turn each, 2026-12-27. Ten turns in
all. Recordings: `claude-cli/tests/fixtures/safety/ts-r*.jsonl`, checked by
`claude-cli/tests/safety.rs`; renew with `claude-cli/tools/record-safety.sh <scratch>`.

| Case | Observed |
|---|---|
| R1. PreToolUse callback answers with an **error**; an allow rule covers the call | **The call RAN.** An errored hook counts as no answer; no `can_use_tool` was sent |
| R1. Same, no allow rule covers it | falls through to `can_use_tool` |
| R1. `can_use_tool` answered with an error | not run; the model gets `Tool permission request failed: <text>`; listed in `permission_denials` |
| R2. One hook answers `ask`, an allow rule covers the call, the gate denies (main thread, `Agent`, a subagent's call) | `can_use_tool` sent for all three, the subagent's with its `agent_id`; neither command ran |
| R3. `allow` + `updatedInput` together with another hook's `ask` | `can_use_tool` carries the **original** input and that runs: the changed input is **dropped**. Same with either registration and finishing order (R3b) |
| R3b. `updatedInput` **without** `permissionDecision`, together with `ask` | the changed input reaches `can_use_tool` and runs |
| R3. `deny` together with `allow` + `updatedInput` | denied, `PreToolUse:Bash hook error: <reason>` |
| R4. Host closes stdin, `can_use_tool` open | not run; `AbortError: Tool permission stream closed before response received`; the turn **goes on** to a `success` result |
| R4. Host closes stdin, hook open, allow rule covers the call | not run; the model gets "The user doesn't want to take this action right now. STOP …" |
| R5. Host SIGKILLed with a question open | nothing ran; the program was gone within 40 s |
| R5. Host SIGKILLed while a shell command runs | the program exits, **the command runs to its end** (finished 18 s after the host died) |
| Shell commands | each leads its **own process group**, not the program's (R3b) |
| R6. `AskUserQuestion` allowed | `updatedInput` = the input plus `answers: {question text: label}`; several labels joined with `, `. The result reads `Your questions have been answered: "Q"="A", …`. `can_use_tool` options include `requiresUserInteraction` |
| R10. Hook with no `timeout` answering after 70 s | waited, no cancel; its `deny` held. The program's own limit is above 70 s, its value unknown |

Also seen: the callbacks of one event are asked **at once** (both requests before
either answer); a denied or refused call fires neither PostToolUse nor
PostToolUseFailure.

What follows from it:

- A hook that throws is fail-open. Every error and panic in a hook must become an
  explicit `deny`.
- A hook that rewrites input must not say `allow` while another hook says `ask`.
  The project-skill name rewrite of the 1.4.2 `design-hooks.ts` does.
- Ending the program's process group does not end its running shell commands.

### Offline probes: the real program without a model

`claude-cli/tools/probe-offline.sh <scratch>` starts the real program against a
server on this machine that names the tool calls (`ANTHROPIC_BASE_URL`, an
invented key, an empty `HOME`, every other network address refused). No model
call and no sign-in. Recordings: `tests/fixtures/offline/`. All hooks answered at
once, so "which of two wins" is for that case only.

Hooks of one matcher entry, on a call that an allow rule covers
(`n` no answer `{}`, `a` ask, `d` deny, `E` throws, `u` updatedInput only):

| Answers | Gate asked | Ran |
|---|---|---|
| n n, allow n, E n | no | yes |
| a n, a allow, n n a | yes | as the gate says |
| d with n, a or d, in either order; n d a; E d | no | **no**; reason of the deny (two denies: the second) |
| E a, a E, n E a | **yes** | as the gate says |
| u n | no | yes, changed |
| u u | no | yes, the second's input |
| E u | no | yes, changed |
| allow with updatedInput, n | no | yes, changed |

A `Stop` hook that answers `{decision: "block", reason}` makes the program write a
`user` line `Stop hook feedback:\n<reason>`, ask the model again and call `Stop`
again with `stop_hook_active: true`; it did so twice in a row (`ts-stop`).

So a constant `ask` hook keeps the gate in the way whatever another hook does,
including throwing. Without it (1.4.1) a throwing hook leaves a rule-covered call
ungated.

A shell command of the program inherits `MARVIN_ENGINE_CHILD` and
`MARVIN_SESSION_ID` from the program's environment (`ts-env`).

## 4b. Real turns on the Rust engine (2.1.354, haiku, 2026-12-28)

Shapes only, no values. Every message the stand-in sends was also sent by the program. The program also
sent these, which the stand-in never does:

| Message | Fields read by the engine | Other fields seen |
|---|---|---|
| `system/task_started` | `task_id`, `subagent_type`, `prompt` | `task_type` (`local_agent`, `local_bash` for a long foreground command), `tool_use_id`, `is_backgrounded`, `spawn_depth`, `run_id`, `description`, `accepts_messages`, `wakes_on_message` |
| `system/task_progress` | none | `task_id`, `tool_use_id`, `subagent_type`, `last_tool_name`, `description`, `usage`, `run_id` |
| `system/task_updated` | none | `task_id`, `patch.status`, `patch.end_time`, `run_id` |
| `system/task_notification` | `task_id` | `status` (`completed`, `stopped`), `summary`, `summary_is_report`, `output_file`, `report_message_uuids`, `usage`, `duration_ms`, `tool_use_id` |
| `system/background_tasks_changed` | `tasks[].task_id`, `.task_type`, `.description` | `.subagent_type`, `.run_id`, `.start_time`, `.accepts_messages`, `.wakes_on_message` |
| `system/session_state_changed` | `state`, `sdk_host_only` | |
| `system/commands_changed` | `commands` | |
| `system/thinking_tokens`, `system/notification`, `system/vcs_state_changed`, `rate_limit_event` | forwarded | |

R9, an implementer in a worktree: `worktree_create`, `Agent` with the path in its prompt, `task_started`
(with the fields the stand-in's scripted one has), the helper's calls with `agent_id` on `can_use_tool`
and `agent_id` + `agent_type` on the hooks, `task_notification` `completed`, then `worktree.finished`
with one commit. The engine bound the worktree and the gate pinned the helper's shell to it.

Before 2026-12-28 a scout had no `Glob` or `Grep` in this program and no Bash (ADR-0098); its definition names them now. It was offered `Read`,
`ToolSearch`, `Skill`, `Agent` and MARVIN's graph and control tools, more of them deferred, among them
whatever MCP servers the user has set up for themselves. The control tools that change something are refused
to a helper by the gate.

Seen with the names in (one turn, a scout and an advisor, gated, no card): both had `Read`, `Grep`, `Glob`,
`ToolSearch` and MARVIN's graph tools loaded, the advisor also `Skill` (the scout named none), `LSP` and
the other MARVIN tools deferred, no `Bash` in either list. The scout's `Glob` and `Grep` and the advisor's
`Grep` answered. Both dispatches said `run_in_background: false`; the scout ran in the background all the
same (its definition says `background: true`), the advisor in the foreground. A `Grep` or `Glob` before the
turn's first graph call is refused by the graph-first rule, in a helper too (seen with the stand-in).

## 5. Requests from the host

| `subtype` | Fields | Answer | Mark |
|---|---|---|---|
| `interrupt` | | `{still_queued: []}` | O |
| `set_permission_mode` | `mode` | `{mode}` | O |
| `set_model` | `model` | `{model}` | O |
| `rewind_files` | `user_message_id`, `dry_run?` | `{canRewind, filesChanged, insertions, deletions}` / `{canRewind, skippedLinks}` | O |
| `get_context_usage` | `detail` | categories, totals | O |
| `mcp_status` | | `{mcpServers:[{name,status,…}]}` | O |
| `stop_task`, `background_tasks`, `apply_flag_settings` and many more | | | R |

An unknown subtype is answered with an error. **O** (zero-turn check)

After `interrupt` the program writes a `user` line "[Request interrupted by
user]", a `result` with `subtype: error_during_execution`,
`terminal_reason: aborted_streaming`, and exits with code **1** when stdin
closes; the SDK reports `Claude Code process exited with code 1`. **O**

## 6. Ending

- Normal: host closes stdin, program exits 0. **O**
- `close()` / abort: stdin closed, SIGTERM after 2 s, SIGKILL 5 s later. **R**
  (the crate's version is tested against the fake program)
- stderr is read throughout; the last ~2 KB, without `cli_exit_cause=` lines, is
  appended to the exit error as `. stderr: …`. **R**
- A non-zero exit after an error `result` is reported as
  `Claude Code returned an error result: <text>`, unless other messages came
  after that result. **R**

## 7. What MARVIN uses, and where

Paths under `sidecar/packages/`.

| Feature | MARVIN | Wire | Crate |
|---|---|---|---|
| Main turn `query()`, streamed prompt | `runtime/src/sdk-runner.ts:3025`, `turn-input.ts:29` | §3 | `Query`, `Prompt::Stream`, `Handle::send` / `end_input` |
| model, cwd, effort | `sdk-runner.ts:2671-2672, 2876` | argv | `Options` |
| env per turn | `sdk-runner.ts:2370-2430, 2679` | §1 | `Options::env` |
| `settingSources: ["user"]`, inline settings, `autoCompactWindow`, `enabledPlugins`, `skillOverrides`, `advisorModel` | `sdk-runner.ts:2687-2716` | `--setting-sources`, `--settings` | `setting_sources`, `settings` |
| command sandbox | `command-sandbox.ts:178`, `sdk-runner.ts:2717` | inside `--settings` | `sandbox` |
| permission mode, `disallowedTools` | `sdk-runner.ts:2721-2750` | argv | same names |
| `canUseTool` | `sdk-runner.ts:2724`; `supervisor-dispatch.ts:253` | `can_use_tool` | `can_use_tool` |
| hooks PreToolUse / PostToolUse / PostToolUseFailure / Stop | `sdk-runner.ts:2756-2795`; `side-door-hook.ts:14`; `turn-close-hook.ts:347`; `output-governor.ts:169` (`updatedToolOutput`); `advisor-verdict.ts:318`; `nested-instructions.ts:96` | `hook_callback` | `hooks` (outputs pass through as JSON) |
| system prompt append + snapshot | `sdk-runner.ts:1409, 2796` | `initialize` | `SystemPrompt::ClaudeCode` |
| system prompt string | `session-auditor.ts:662`, `supervisor-*.ts`, `practice-draft.ts:122` | `initialize` | `SystemPrompt::Text` |
| in-process MCP servers, `alwaysLoad` per server and tool | `graphify-bridge/src/mcp-server.ts:197-229`; `memory-mcp.ts:263`; `backlog-mcp.ts:474`; `obsidian-mcp.ts:185`; `wakeup-tools.ts:299`; `supervisor-mcp.ts:1953` | §4 | `McpServer`, `Tool` |
| external and plugin MCP servers (external stdio observed; a plugin's own servers not) | `sdk-runner.ts:2807-2825` | `initialize.mcpServers` | `mcp_servers` |
| plugins | `sdk-runner.ts:2836-2841` | `--plugin-dir` | `plugins` |
| agents | `sdk-runner.ts:578-860, 2850-2869` | `initialize.agents` | `agents` |
| resume | `sdk-runner.ts:2881`; `supervisor-dispatch.ts:246` | `--resume` | `resume` |
| one-shot queries, `maxTurns`, `tools: []`, `bypassPermissions` | `project-skill-discoverer.ts:214-241`, `session-auditor.ts:662-690`, `supervisor-audit.ts:206`, `practice-draft.ts:122` | argv | `Prompt::Text` |
| abort | `sdk-runner.ts:2432-2436, 2944` | §6 | `Handle::abort` |
| `accountInfo()`, `supportedCommands()` | `sdk-runner.ts:3189, 3246` | `initialize` answer | `account_info`, `supported_commands` |
| `getContextUsage()` | `sdk-runner.ts:3230` | `get_context_usage` | `context_usage` |
| `getSessionMessages()`, `forkSession()` | `runtime/src/rewind.ts:367-370, 549` | none: the files themselves (§8) | `get_session_messages`, `fork_session` |
| orphaned program clean-up | `orphan-cli.ts:145-171` | none (process list) | engine's job |

MARVIN does not call `interrupt()`, `setModel()`, `setPermissionMode()` or
`rewindFiles()` (a turn is stopped by abort; rewind uses its own checkpoints
plus `forkSession`). The crate has them anyway.

The sandbox, a local plugin's skill, `settingSources: ["user"]` with the user's
plugins off (only built-in plugins stayed) were observed in `ts-`/`rs-full`: a
write under `denyWrite` failed with "Operation not permitted".

## 8. Session files

`<config>/projects/<cwd with non-alphanumerics as ->/<session>.jsonl`; config is
`CLAUDE_CONFIG_DIR` or `~/.claude`. No wire traffic: both calls are file work.
The rules are in `claude-cli/src/sessions.rs`. Checked with
`tools/session-diff.mjs`: identical on 751 comparisons over crafted files
(branches, compactions, sidechains, damaged lines) and 493 over the sessions of
these runs; also identical on two files of 56 MB. A crate-made fork was resumed
by the real program and knew what its source knew. **O**

- A list is one chain: from the newest entry nothing follows, back along
  `parentUuid`; kept-after-compaction messages are spliced in; parallel tool
  calls' side lines are added back; a mid-turn prompt is listed as a user message
  under its `source_uuid`.
- A fork copies **every** branch in file order, without sidechains or progress
  lines, with new ids, `forkedFrom`, and a title ending ` (fork)`; mode 0600.

Weak spots, all from observation with no documentation behind them: the
`data-flow-incomplete` codes (11, 12, 13), which values of `api-request-route`
survive (others become `other`), the metadata fields added to listed tool
results (`tool_result_meta`), and `isCompletedLocalCommand`. A newer SDK can add
record types a fork must carry. Not built: looking for a session under the other
worktrees of `dir`'s repository, `getSubagentMessages`, `parent_agent_id`
(always null).

## 9. Differences in the crate

- A cancelled or closing request **drops the callback's future**; there is no
  `AbortSignal`. Code that must clean up (the confirm registry) holds a
  `CancelGuard`.
- Tool arguments are handed over unchecked; the TypeScript side validates them
  with zod and answers with zod's error text. Each ported tool needs its schema
  (same key order as zod's output) and its checks.
- `request_id`s are `marvin_N` instead of random strings.
- `sandbox` together with a `sandbox` key inside `settings` is refused (the SDK
  merges them).

## 10. After an SDK bump

Change `SDK_VERSION` in `claude-cli/src/lib.rs` and the checksums in `scripts/fetch-claude.sh`, then run
`scripts/fetch-claude.sh` (the program) and `scripts/fetch-claude.sh --sdk` (the SDK).

```bash
cd rust
# 1. argv, environment, first messages against the new SDK (no model)
MARVIN_SDK_DIR=$PWD/../vendor/claude/node_modules/@anthropic-ai/claude-agent-sdk cargo test --test parity
# 2. the real program, no model turn
MARVIN_CLAUDE_BIN=<bundled claude> cargo test --test live -- --ignored
# 3. recorded sessions (no network)
cargo test
# 4. session files against the new SDK (no model); then --golden
CLAUDE_CONFIG_DIR=<folder with projects/*/*.jsonl> MARVIN_SDK_DIR=<sdk> \
  node claude-cli/tools/session-diff.mjs target/debug/examples/sessions
# 5. new recordings (short real turns): tools/real-ts.mjs and
#    examples/real_run.rs through tools/relay.mjs, then tools/scrub.mjs
```

