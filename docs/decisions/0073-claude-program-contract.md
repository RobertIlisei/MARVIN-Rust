# ADR-0073 — One pinned `claude` program, started with everything said out loud

**Status:** Accepted · **Date:** 2026-08-25

## Context

The model works through the `claude` program of Claude Code. The engine starts one for each turn and speaks its line protocol over standard input and output. Options, defaults and messages of that program change between versions, and most changes make no error: a tool is missing, a setting is read from another place, a reminder is frozen. MARVIN's plan, its gate and its prompt depend on such details.

The user may also have a `claude` of their own on the machine, in another version.

## Decision

**Which program runs**

1. **A turn runs only the program inside the app,** `Contents/Resources/claude`, or, in the build for download, the one that the app got from Anthropic's package ([ADR-0023](./0023-engine-bundled-in-the-app.md) rules 8 to 11). The app passes its path in `MARVIN_RUST_CLAUDE`. An installed one is never used in its place, because the engine speaks the protocol of one version.
2. **The version is pinned in the source** (`SDK_VERSION` in `rust/claude-cli/src/lib.rs`). The build takes exactly that package and stops when the program names another version. It writes the program's size into the app, and the app refuses a program of another size.
3. **Without it no turn runs,** and the app and the engine say so. There is no fallback. The message says what helps: get the program from the app menu, or install MARVIN again.
4. **The program's folder comes first on the `PATH` of the turn,** before the usual tool folders (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`) and what was inherited. A `claude` called by a tool is therefore the same one.
5. **`MARVIN_CLAUDE_BIN` never decides what a turn runs.** It only names the program that the health check looks at when no bundled one is there ([ADR-0087](./0087-newest-claude-cli-and-reported-context-window.md)).

**What is said explicitly, so that no default decides**

6. **Permission mode `default`, and every question goes to MARVIN's gate** over the protocol. An error in the gate is an error, never a yes ([ADR-0004](./0004-structural-confirm-gate.md)).
7. **Only the user's settings are read** (`setting_sources: user`), the user's plugins are switched off, and Claude Code's own memory is off (`CLAUDE_CODE_DISABLE_AUTO_MEMORY=1`) ([ADR-0118](./0118-one-prompt-per-session-and-settings-isolation.md)).
8. **The system prompt is Claude Code's own plus MARVIN's text, recorded once per session** (`snapshot: true`). What changes from turn to turn goes with the message (ADR-0118).
9. **Task lists are `TodoWrite`:** `CLAUDE_CODE_ENABLE_TODO_TOOLS=1` and `CLAUDE_CODE_ENABLE_TASKS=0`. The plan is built from these lists by their `[N]` numbers ([ADR-0046](./0046-plan-as-durable-spine.md)). Without both variables every plan would stand still, with no error.
10. **`marvin-graph` and `marvin-control` are in the first request,** except tools that they list as deferred. The rules that ask for a graph call before a file search would otherwise block a turn that cannot see the graph tools. The servers for memory, backlog and vault are found through the tool search.
11. **Subagents:** no forked ones (`CLAUDE_CODE_FORK_SUBAGENT=0`), at most 2 levels and 8 at a time. The last two (`CLAUDE_CODE_MAX_SUBAGENT_SPAWN_DEPTH`, `CLAUDE_CODE_MAX_CONCURRENT_SUBAGENTS`) are defaults that the user's environment can change.
12. **Not offered to the main session:** `ScheduleWakeup`, `EnterWorktree`, `ExitWorktree`, because MARVIN has its own, `ListAgents`, which lists other sessions on the machine, and `Yield`, which is not documented and which the program offers only at times; in `ask` and `plan` mode also `Edit`, `Write`, `NotebookEdit`.
13. **The context is compacted as if the window had 400,000 tokens** (`autoCompactWindow`), also when the model's own is larger. `MARVIN_AUTO_COMPACT_WINDOW` can set a whole number from 200,000 to 1,000,000; anything else is ignored with a warning.
14. **A skill cannot run shell commands while it is loaded** (`disableSkillShellExecution`). This setting is written after everything that could change it.

**The environment of the program**

15. **It is put together in a fixed order, and the later part wins:** what the engine inherited, the variables of the project's worktree file, the sign-in ([ADR-0096](./0096-provider-aware-model-resolution.md)), telemetry, MARVIN's own names, the models of the helper roles, the sandbox. So a project cannot set a sign-in or one of MARVIN's names ([ADR-0110](./0110-worktrees-isolate-the-filesystem-not-the-machine.md)).
16. **Internal names are not passed on:** `MARVIN_RUST_*`, a port block that belongs to another tab, `NODE_OPTIONS`, `CLAUDECODE`. A program that MARVIN starts must not believe that it runs inside another one.
17. **It carries the mark by which it can be found and stopped** ([ADR-0142](./0142-the-app-restarts-its-engine.md)).

**The conversation with it**

18. **One line of output is at most 64 MB,** and at most 64 MB wait to be read. A line that cannot be read ends the run.
19. **A stop goes in steps:** the input is closed, after 2 seconds SIGTERM, after 5 more SIGKILL.
20. **A result is not always the end.** A turn stays open while messages, background subagents or a promised answer are pending. After the last result the program has 5 seconds without output (`MARVIN_RESULT_WATCHDOG_MS`), and 15 minutes without output while background work runs (`MARVIN_BACKGROUND_DRAIN_MAX_MS`). Then the turn is ended, and work that was cut off is said to be cut off.
21. **A refused model gets a clear message:** the model is not available to this sign-in.
22. **A session belongs to the account or key it was started with.** After a change of the sign-in the program refuses to send its history. The turn ends with a message that says so: nothing was sent; sign in with the first one again, or start a new tab. Only the user can let one turn go on with the new sign-in (`allowAccountSwitch` in `POST /api/chat`, passed as `--allow-account-switch`). A turn that MARVIN starts never does.
23. **After the start the engine records how full the context is** before the first message, for the telemetry and the status bar.

## Consequences

- A new model can need a newer program. The answer is a new build with a new pin, never the installed program.
- A change of the pin is checked against real messages of the program, not only against the list it prints at the start: that list can use another name for a tool than the calls do ([ADR-0079](./0079-subagent-tool-rename-and-rails.md)).
- The app is larger by one program.
- The notice that shows the error has the button for rule 22.

## Where it is enforced

- `rust/claude-cli/src`: `options.rs` (arguments and environment), `query.rs` (limits, stop), `callbacks.rs` (questions). Tests: `rust/claude-cli/tests`.
- `rust/runner/src/options.rs`: `turn_env`, `tool_path`, `settings`, `disallowed_tools`, `auto_compact_window`, `options`. `rust/runner/src/run.rs`: `program_env`, `set_up`, `init`. `rust/runner/src/friendly.rs`.
- `rust/turns/src/turn_end.rs`; tests in `rust/turns/tests/turn_end.rs`.
- `rust/graph/src/mcp.rs`, `rust/followups/src/control.rs`: tools of the first request.
- `macos/MARVINLogic/RustEngine.swift`: `claudeProgram`, `environment`; `macos/MARVIN/SidecarManager.swift`: `makeProcess`; tests in `macos/MARVINTests/main.swift`. `scripts/build-rust-app.sh`: the package, its version, its size.

## Alternatives not taken

- **Run the newest `claude` on the machine:** each update of the user's program could change MARVIN without an error.
- **Rely on the program's defaults and correct what breaks:** what breaks is silent.
- **Task lists with ids from the program (`TaskCreate`):** the plan would need another way to join steps; that is a decision of its own.
