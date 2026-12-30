# ADR-0022 — The user sees how full the context is, and logic is kept apart from views

**Status:** Accepted · **Date:** 2026-05-06

## Context

Each request of a long session makes the model walk everything the session has collected. The more there is, the slower and the more expensive every step gets. Without a sign of this, a slow session looks like a broken app, and nothing suggests that a fresh session would help.

The `claude` program compacts a session by itself when its window fills up. MARVIN does not need a second policy for that. What it needs is to show the load and to offer the fresh start at the right moment, which is the end of a piece of work.

The rules that decide such things (which band, which text, is the work finished) are small and easy to get wrong. In a view they cannot be tested without starting the app.

## Decision

### 1. Logic without a view lives in `MARVINLogic`

1. Everything in the app that decides, parses, formats or counts and does not need a view, a window or the main actor goes into the library `macos/MARVINLogic/`. The code calls this "pure (ADR-0022)". The views in `macos/MARVIN/` call it.
2. `macos/MARVINTests/` tests that library. It is a plain program that is run with `swift run MARVINTests` and answers with its exit code, because the Command Line Tools alone do not link the test frameworks of Xcode.

### 2. The status bar shows the context load

1. **The number is what the model walks in each request:** `cache_read_input_tokens` plus `input_tokens` of the latest answer. `cache_creation_input_tokens` is not added. It is shown apart, as new in this turn.
2. **The window is the real one.** It is taken from what the `claude` program reports for the model ([ADR-0087](./0087-newest-claude-cli-and-reported-context-window.md)), then from the engine's answer, and only then guessed from the model's name.
3. **The bands are shares of the window:** healthy below 20 %, climbing below 40 %, high below 70 %, critical from there. High and critical also carry a warning sign, so the colour is not the only signal.
4. **The bands inform, they do not limit.** Nothing is stopped or cleared because of them.
5. **A click opens the details,** with the button "Reset context for next message". It gives the next message a fresh `claude` session. The chat stays, and the choice can be taken back before the message is sent.
6. The counters belong to the session that is shown. They start empty when another session is selected.
7. **The session feed carries the same for every tab.** A row of `GET /api/sessions/watch` has `context`: the tokens, the window, the band by the shares of rule 3, and whether the program is compacting now. While a turn runs, `session.context` on the project's feed says it when the band or the compacting changes. The engine takes it from the events of the turn as they pass and keeps the last value on the session's record, so no conversation is read again for it. The context of a subagent is its own and does not count. There, full means where the program compacts the conversation, which comes long before the window of a model with a million tokens is used up.

### 3. At scope met the app offers the next step

1. MARVIN ends finished work with the hidden marker `<!-- marvin:scope-met -->`. The app looks for that marker and not for the wording around it, and does not show it. A message that says that the scope is not met does not count.
2. When the turn has ended, a strip above the input offers "Mark Reviewed", and "Review Changes" when there is a diff. Its menu has "Save Session Note", "Start Fresh Next Turn" (⌘⇧N, a new tab in the same project) and "Audit Session".
3. Nothing in the strip happens by itself. A follow-up on the same work is normal.

### 4. A session note is not a memory

"Save Session Note" adds one line to `.marvin/session-notes.md` in the project. Durable facts go through `remember` and nowhere else ([ADR-0042](./0042-memory-as-durable-facts.md)).

## Consequences

- The user can tell a slow session from a stuck one, and can act.
- A user who ignores the bands keeps the slow session. That is accepted.
- While the `claude` program compacts, a row above the input says so, and so does the input bar when the pane is wide enough. It goes when the program goes on or the turn ends.
- The engine knows the state of the other tabs too (rule 2.7). The rows of the Sessions pane say it from high on, in the words and the colour of the status bar, and so does the tooltip of a tab. Below that they say nothing.
- For a model that has not reported its window yet, the first band can be based on a guess.
- The rule of `MARVINLogic` costs a second file for many views. In return the test program covers the decisions without a window.

## Where it is enforced

- `macos/Package.swift`: the targets `MARVINLogic` and `MARVINTests`.
- `macos/MARVINLogic/ContextUsage.swift`, `macos/MARVIN/ContextUsageBridge.swift`, `macos/MARVIN/AppStatusBar.swift`, `macos/MARVIN/ContextDetailPopover.swift`: the load, the bands and the details.
- `macos/MARVINLogic/ScopeMetDetector.swift`, `macos/MARVINLogic/ScopeMetSummary.swift`, `macos/MARVIN/ChatPreviewView.swift` (`scopeMetVisible`, `scopeMetChipStrip`): the strip.
- `macos/MARVIN/MemoryLog.swift`: the session note.
- `macos/MARVINLogic/Compaction.swift`, `macos/MARVIN/ChatPreviewView.swift` (`isCompacting`): the row while the program compacts.
- `macos/MARVINLogic/ContextUsage.swift` (`SessionContextLoad`), `macos/MARVIN/SessionsPane.swift` (`contextMark`): the rows of the Sessions pane.
- `rust/sessions/src/context_load.rs`, `rust/turns/src/orch.rs`, `rust/followups/src/watch.rs`: rule 2.7. Tests: `rust/turns/tests/context_load.rs`, `a_row_says_how_full_the_tabs_context_is` in `rust/followups/tests/routes.rs`.
- Tests in `macos/MARVINTests/main.swift`: `context-tokens`, `context-band`, `compaction`, `scope-met`.

## Alternatives not taken

- Clear the session at every scope met: the user often continues on the same work.
- Stop a turn above a fixed number of tokens: a slow turn that finishes is better than one cut in the middle, and the program's own compaction is the safety net.
- Test the logic through the views: slow, and it needs a running app.
