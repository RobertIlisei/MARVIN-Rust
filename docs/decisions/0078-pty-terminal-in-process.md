# ADR-0078 — The terminal is a real one, and the app owns it

**Status:** Accepted · **Date:** 2026-08-29

## Context

A pane that runs one command at a time is not a terminal: `cd` does not last, Ctrl-C does nothing, there are no colours and no `vim`.

## Decision

1. **Each terminal tab is a login shell on a pseudo-terminal,** started by the app with `forkpty`. The terminal is the controlling one of its session, so Ctrl-C reaches the program in the foreground, and signals have their default meaning.
2. **SwiftTerm draws and reads keys, nothing more.** Starting, ending and environment are MARVIN's own code, where they are tested.
3. **The shell does not get what MARVIN holds:** `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_CUSTOM_HEADERS`, `CLAUDE_CODE_OAUTH_TOKEN`, `HONEYCOMB_API_KEY`, `OTEL_EXPORTER_OTLP_HEADERS`, `MARVIN_DATA_DIR` and `MARVIN_APP_VERSION` are removed. Everything else that the user set stays, tokens included.
4. **It gets what a shell expects:** `TERM`, `COLORTERM`, a UTF-8 `LANG` when there is none, and Homebrew and `~/.local/bin` on `PATH`.
5. **Tabs belong to the project and live outside the view.** A hidden pane does not end a shell. Whatever types into "the terminal", such as a build task, uses the active tab of that project.
6. **No shell outlives its tab or the app.** SIGHUP goes to its whole process group, SIGKILL follows after 1.5 seconds. Ending one project's shells never touches another's.
7. **A shell that ends says so, and Enter starts a new one.**

## Consequences

- What the user types here does not pass the permission gate. It is the user's own shell.
- MARVIN's own commands run elsewhere and do not appear here.

## Where it is enforced

- `macos/MARVINLogic/PTYProcess.swift`, `macos/MARVINLogic/TerminalEnvironment.swift`, `macos/MARVIN/TerminalSessionStore.swift`, `macos/MARVIN/PTYTerminalView.swift`, `macos/MARVIN/TerminalPaneView.swift`, `macos/MARVIN/MARVINApp.swift` (`terminateAll`). Tests: `macos/MARVINTests/main.swift`.

## Alternatives not taken

- **The shell in the engine.** Every key would be a request, and a shell would survive a crash of the app.
- **`posix_spawn`.** The shell gets the terminal as a file but not as its controlling terminal, and Ctrl-C has nobody to go to.
