# ADR-0114 — One vocabulary for the left pane

**Status:** Accepted · **Date:** 2026-09-11

## Context

Seven panes share the left side. When each draws its own header, empty state, badge and result line, a failure looks like an advice in one pane and like nothing in the next. A pane that asks for more width than it has pushes the activity rail out of the window.

## Decision

1. **The frame is shared, the content is not.** Header, section header, row shape, chips, badges, filter field, notice, empty state and loading state are the same parts everywhere. What a row says belongs to its pane.
2. **The rules are values in `MARVINLogic`, where tests can reach them.** The views `macos/MARVIN/Pane*.swift` draw and decide nothing.
3. **An empty pane says why.** There is a text for: no project, nothing yet, not a git repository, no results, everything filtered out, could not load, and waiting for input. "Could not load" is never shown as "empty".
4. **A notice has a kind, and the kind decides how long it stays.** A success stays 3 seconds, an information 4, a warning and an error until the user closes them. The sentence for the user comes first, the output of a program below it.
5. **A badge shows no zero and nothing above "999+".**
6. **A header fits by its number of actions, not by measuring.** Up to two actions have labels, up to four are icons, and with more there are three icons and a menu.
7. **A chip has one of three roles:** primary (at most one in a group), neutral, or tinted with the colour of its result. It shows the pointer over it and the press; the press shrinks it to 0.97, except with Reduce Motion.
8. **Width.**
   - No part asks for a minimum width.
   - The root of every pane takes the width that it gets and clips, so that the rail stays in the window.
   - A chip never wraps. A name wins over a description, both are cut and not wrapped, and a row clips.
9. **The focus ring is on the row, never around a whole pane.**
10. **Hover, press and notices may be animated. Layout is not** ([ADR-0062](./0062-update-constraints-loop-identified-mitigated.md)).
11. **An action on many files asks first.** Replace All names the number of files, and when it stops it names the file.

Sizes, radii and colours are in [ADR-0149](./0149-ui-standard.md).

## Consequences

- A new pane is built from these parts.
- A warning that nobody closes stays on screen. That is intended.

## Where it is enforced

- `macos/MARVINLogic/PaneChrome.swift` (`PaneEmptyState`, `PaneBadge`, `PaneHeaderOverflow`), `macos/MARVINLogic/PaneNotice.swift`; tests in `macos/MARVINTests/main.swift`.
- `macos/MARVIN/PaneHeader.swift`, `macos/MARVIN/PaneControls.swift`, `macos/MARVIN/PaneRow.swift`, `macos/MARVIN/PaneSectionHeader.swift`, `macos/MARVIN/PaneStateViews.swift`, `macos/MARVIN/PaneNoticeStrip.swift`, `macos/MARVIN/PaneFilterChips.swift`, `macos/MARVIN/InlineActionChip.swift`.
- No test checks the clipping of a pane's root.

## Alternatives not taken

- **One generic pane that is configured by data.** The panes differ too much inside.
- **Measuring the width to decide what a header shows.** Measuring during layout is what ADR-0062 warns about.
