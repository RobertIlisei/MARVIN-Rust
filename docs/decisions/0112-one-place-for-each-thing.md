# ADR-0112 — One place for each thing in the chat window

**Status:** Accepted · **Date:** 2026-09-10

## Context

With several sessions open, a window easily gets three ways to switch a tab, two names for the same thing and four bars that report something. Each control looks reasonable alone. Together they hide the one that is needed.

Two rules help. Things that do the same job are in one place. A control that needs a sentence to explain it is the wrong control.

## Decision

1. **The tab strip is the only switcher.**
   - Tabs share the width, between 128 and 190 points each. When they no longer fit, the strip scrolls.
   - While it scrolls, up to three tabs that need the user are also shown beside it.
   - `‹` and `›` step through the tabs, as ⇧⌘[ and ⇧⌘] do. A list at the end shows every open tab with its full title.
   - Tabs with the same title get a number in front of it, where it is not cut off.
2. **The Sessions pane is where many sessions are managed.** Its groups are Needs you, Working, Waiting, Finished, Ready to integrate, Idle and History, for each project, and they can be folded. Finished shows five rows until "Show all". A finished session without a tab leaves that group after 60 minutes, or after 5 when it is merged. The keyboard moves with ↑ and ↓ and switches with ⏎.
3. **The History menu holds the sessions that are not open as tabs,** plus Previous, Next and "Show All in Sessions Pane".
4. **There is one New control,** the split button `+` beside the tabs. A click starts the default kind of tab, the menu offers the other.
5. **There is one vocabulary:** "own branch" and "shared" ([ADR-0107](./0107-one-worktree-per-tab-and-a-multi-session-watch.md)).
6. **Colour is never the only sign.** Each state has its own symbol beside the dot.
7. **The posture of a tab is one pill with one popover** ([ADR-0108](./0108-per-session-posture.md)).
8. **An error with nothing to retry goes away after 8 seconds.** One with Retry stays.
9. **A tool confirm is a card, not a sheet.** It is in the tray above the composer, does not block the rest of the window, and names the tab and branch that ask.
   - **Allow is ⌘⏎. Return alone never approves anything,** because the composer beside the card sends with Return.
   - Deny works with one click or Esc. "Deny With Reason…" opens a field for the reason.
   - A session that waits can also be answered in its row in the Sessions pane.
   - Only a question form is a sheet ([ADR-0040](./0040-interactive-ask-user-question.md)).
10. **A popover has a fixed width of 340 points and one main action over that full width.** What else it offers is a link. A form belongs in a sheet.
11. **A clickable thing looks like one.** Actions in a row are chips ([ADR-0114](./0114-one-vocabulary-for-the-left-pane.md)). What is rare or destroys something is in an overflow menu.

## Consequences

- A new entry point for a job that has one already replaces the old one or is not added.
- The strip shows fewer tabs than there are when many are open. The list and the Sessions pane show the rest.

## Where it is enforced

- `macos/MARVINLogic/SessionTabStrip.swift` (widths, pinned tabs), `macos/MARVINLogic/SessionGroups.swift` (groups, times), `macos/MARVINLogic/PaneNotice.swift`.
- `macos/MARVIN/ChatPreviewView.swift`, `macos/MARVIN/SessionsPane.swift`, `macos/MARVIN/SessionModeChip.swift`, `macos/MARVIN/InlineActionChip.swift`, `macos/MARVIN/ConfirmSheet.swift` (`ConfirmCard`).

## Alternatives not taken

- **A menu of open sessions beside the strip.** It is a second switcher.
- **A tool confirm as a sheet.** It stops the user from reading the conversation that the question is about.
