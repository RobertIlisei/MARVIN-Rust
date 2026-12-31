# ADR-0062 — A layout loop may cost a frame, not the app

**Status:** Accepted · **Date:** 2026-08-07

## Context

AppKit counts how often a window asks for another update-constraints pass or another layout pass while it is in one. When a counter goes past the number of views in the window, it raises an exception, and on this path the exception ends the app. SwiftUI can get into such a loop by itself: a pass changes a hosting view, and the change asks for the next pass. The crash report names neither the reason nor the view.

The loops start from many places, and removing one leaves the others. So MARVIN keeps the count below the limit, records what it saw, and builds its views so that loops do not start.

## Decision

**The breaker**

1. **Inside a pass, requests over a budget wait for the next turn of the run loop.** The budget of a window is the number of its views less 16, and at least 16. A waiting view is asked again once, when the counters have started from zero.
2. **There are two counters and both are held:** `setNeedsUpdateConstraints:` and `setNeedsLayout:`. Only a change to "needed" counts.
3. **A pass is recognised at both of its entrances:** `updateConstraintsIfNeeded` and `layoutIfNeeded` of the window. Requests outside a pass are never held back.
4. **Exceptions that AppKit catches in the main loop are logged and do not end the app.** `NSApplicationCrashOnExceptions` is registered as `false`, as a default that `defaults write` can turn over. It does not cover the layout path; that is what rule 1 is for.

**The record**

5. **`~/Library/Logs/MARVIN/exceptions.log` gets every exception** with name, reason and stack, written at once, before the process can end. Three hooks feed it, because each of them alone misses cases. At every start it gets a line that says which hooks are in place.
6. **It also gets early signs, each with a limit** so that the record cannot become the problem: 150 requests within half a second (5 reports per launch, at least 20 seconds apart, 2 with a stack), a breaker that held something back (3 per launch), a split view that is built again and again, and a marked view that changes its size 40 times in a second.
7. **The app is stripped with `strip -S` only,** so that the frames in this file keep their names.

**How views are built**

8. **No measured size decides the structure that produces it.** What the window shows follows from state: what is open and what was chosen.
9. **A size is read with `onGeometryChange`,** which adds no view. A `GeometryReader` in the background adds views, and the number of views is what AppKit measures against.
10. **A value that comes from layout is written on the next turn of the run loop,** and only if it is different.
11. **No `.textSelection(.enabled)` in a list or a pane.** It is for sheets and for short text outside of them.
12. **No split view is animated or nested in a pane,** and nothing animates the height of a pane's content. A movement without an end belongs to Core Animation: drawn by SwiftUI, each step asks for a layout pass of the whole window (`PulsingDot`).
13. **What changes with every event of every tab is not part of a state that the whole window reads.** It is kept beside it, published at most twice a second and read only by the view that says it (`SessionActivities`, `WorkingFact`). States that a person reacts to (needs you, failed, finished) are not held back. A write that changes nothing is not made: with `@Observable` it draws every reader again (`SessionRegistry.change`).

**How to look for a fault**

13. **After one fix that did not help, measure.** `sample <pid>` for a process at full load, `exceptions.log` for a loop, `.layoutOscillationProbe(…)` for a view that does not settle.

## Consequences

- A layout that never settles costs one frame per turn and shows in the log.
- A loop within SwiftUI's lazy stacks does not go through these counters. The breaker cannot stop it; the probe of rule 6 can name it.
- The hooks replace methods of AppKit at run time. A new macOS version can move the entrances of rule 3, and the start line of rule 5 is where that shows.

## Where it is enforced

- `macos/MARVIN/CrashDiagnostics.swift` (`ExceptionLog`, `ConstraintPassBreaker`, `ConstraintStorm`, `SplitViewRebuilds`), `macos/MARVINLogic/ConstraintPassBudget.swift`, `macos/MARVIN/LayoutOscillationProbe.swift`.
- `macos/MARVIN/LiveCheckPace.swift` counts the requests of a window with a working tab, and of one with six.
- Rules 8 to 13: `macos/MARVINLogic/SessionActivities.swift`, `macos/MARVINLogic/ShellLayout.swift`, `macos/MARVIN/LeftPane.swift`, `macos/MARVIN/SplitViewAutosave.swift`, and review. Some views still use `GeometryReader`.

## Alternatives not taken

- **Find and remove each loop.** Every one that was removed left another, because the last step is inside SwiftUI.
- **An `NSApplication` subclass for the hooks.** A SwiftUI app creates its own application object and ignores the subclass, without a word.
