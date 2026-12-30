# ADR-0045 — Browser tools are opt-in and have their own rules at the gate

**Status:** Accepted · **Date:** 2026-06-19

## Context

Checking a web interface often needs steps that depend on each other: open, look, click, check. The Playwright MCP server gives the model such tools. The same server can also load any address, act in a page as the user, and run any code on the machine. A server like that cannot be trusted as a whole, and most projects do not need it.

## Decision

1. **Off by default.** Settings has the switch "Browser tools for MARVIN". It is one choice for the whole app, not for a tab, and it goes with each turn as `playwrightEnabled`.
2. **When it is on,** the engine registers one stdio server with the key `playwright`, started as `npx @playwright/mcp@0.0.88`. The version is fixed in the source, because the table below is written for its tools.
3. **Classes of its tools:**

| Class | Tools |
|---|---|
| `auto` | `browser_snapshot`, `browser_take_screenshot`, `browser_console_messages`, `browser_network_requests`, `browser_wait_for`, `browser_tabs` |
| `deny` | `browser_run_code_unsafe`, in every strategy |
| `confirm` | every other tool of the server, also one the gate does not know: navigation, clicks, typing, forms, uploads, dialogs, `browser_evaluate` |

4. **`confirm` means a card only in `gated`.** In `auto` and `full` these tools run without asking, like every other `confirm` call.
5. **Subagents and read-only turns get the `auto` tools only.** Everything else is refused to them ([ADR-0030](./0030-dynamic-workflows-read-only-fan-out.md)).
6. **The command line stays the other way.** `npx playwright` through `Bash` serves a single screenshot, a project's own test suite and the recorded check of [ADR-0148](./0148-browser-checks-leave-a-recording.md). The skill `marvin:browser` tells the model when to use which: the MCP tools for steps that depend on each other, the command line for a single capture, a recording or a suite. Nothing enforces that choice.
7. **`npx` has to be found.** An app started from the Finder has a short `PATH`. The app and the engine put the usual places in front (`/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`), for the turn and for this server.

## Consequences

- The model can test a flow in a real browser, and the one tool that runs code on the machine never runs.
- `browser_evaluate` runs code inside the page, and navigation can send data out. In `auto` and `full` both run without a card.
- The switch starts another process for each turn that has it on.
- MARVIN does not bring `npx`. Without it on the machine the server does not start and the tools are missing.
- A newer version comes only with a change of the source, after a look at its tools.

## Where it is enforced

- `rust/policy/src/policy.rs`: `mcp_tool_policy`, `PLAYWRIGHT_SERVER_KEY`; `rust/policy/src/gate.rs`: `classify_tool_call`; tests in `rust/policy/tests/originals.rs`.
- `rust/runner/src/run.rs`: `PLAYWRIGHT_MCP`, the server's registration; `rust/runner/src/options.rs`: `tool_path`.
- `macos/MARVIN/SettingsView.swift`: the switch; `macos/MARVIN/SidecarManager.swift`: the `PATH` of the engine.
- `rust/context/src/texts.rs`: `SKILL_BROWSER`.

## Alternatives not taken

- Always on: a browser process in every turn of every project.
- Allow the whole server: code execution without a question, also for subagents.
- The command line only: no steps that depend on each other.
