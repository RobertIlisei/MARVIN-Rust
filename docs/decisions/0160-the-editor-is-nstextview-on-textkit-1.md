# ADR-0160 — The editor is AppKit's own text view, on TextKit 1

**Status:** Accepted · **Date:** 2027-01-01

## Context

The editor needs line numbers, change marks, syntax colours, a find bar, undo, input methods and accessibility. Text view packages for code exist, but a dependency of MARVIN needs a permissive licence ([CONTRIBUTING.md](../../CONTRIBUTING.md)), and a GPL text view would put the whole app under the GPL. AppKit's `NSTextView` has all of it except line numbers and marks, and comes with macOS.

`NSTextView` runs on TextKit 1 or on TextKit 2. Measured on plain text views, drawn off-screen:

| | TextKit 1, lazy layout | TextKit 2 |
|---|---|---|
| 50,000 lines: open | 25 ms | 861 ms |
| 50,000 lines: a key in the middle | 7 ms | 105 ms |
| 50,000 lines: slowest scroll step | 12 ms | 1,462 ms |
| 50,000 lines: memory | 23 MB | 184 MB |
| One line of 1 MB: a key | 131 ms | 319 ms |
| One line of 1 MB: memory | 180 MB | 1,084 MB |

At 200 lines they are equal.

## Decision

1. **`NSTextView` with TextKit 1, made that way from the start.** A view that began with TextKit 2 changes over by itself as soon as something reads `layoutManager`.
2. **Layout is lazy** (`allowsNonContiguousLayout`), **and a file is laid out once as a whole when it opens.** What is not laid out has an estimated height, by half too low at times, and the scroll bar and the text jump when it is looked at. Lazy, a key or a new width costs only what is in view. A jump lays out everything above its goal first.
3. **Colours, squiggles and swatch marks are temporary attributes** of the layout manager. They are not in the text, so they are never an edit, never undone, never copied and never saved.
4. **The editor holds plain text.** Pasting drops fonts and colours. Quotes, dashes, spelling, links, completion and every other automatic change are off.
5. **The gutter is one `NSRulerView`** that draws numbers and change marks from the text view's layout. Its width follows the number of lines in the file and is set when the text changes, never while drawing or laying out ([ADR-0062](./0062-update-constraints-loop-identified-mitigated.md)).
6. **Line starts are counted once and follow each edit** (`EditorLines`). Nobody counts line breaks from the top for a key or a frame.
7. **Each open file keeps its selection and its scroll position,** as a line and a distance, because a height means another line once the text wraps differently. Its history of undo ends when another text takes its place.

## Consequences

- A very long single line stays the slow case: AppKit lays out a whole paragraph at once.
- In a file whose colours take longer than 50 ms, they are not worked out again while typing. New text takes the colour of the text before it.
- AppKit can move the newest text features to TextKit 2 alone. The editor needs none of them today.

## Where it is enforced

- `macos/MARVIN/EditorTextView.swift`, `macos/MARVIN/EditorGutter.swift`, `macos/MARVIN/FileViewerView.swift` (`FileViewerNSView`), `macos/MARVINLogic/EditorLines.swift`; tests: suite `editor-lines` in `macos/MARVINTests/main.swift`, and `scripts/editor-check.sh` with the real view.

## Alternatives not taken

- TextKit 2, for the numbers above. Its heights are also estimates that change while scrolling, and a mark in the gutter needs the real ones.
- Change marks in a view of their own beside the numbers: two views that follow the same layout can disagree.
