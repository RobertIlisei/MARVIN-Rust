# ADR-0149 — The UI standard

**Status:** Accepted · **Date:** 2026-12-27

## Context

A standard that is only described is followed until the next screen. The system's own grey and state colours do not reach a readable contrast on MARVIN's surfaces in light mode, and text of 9 or 10 points is hard to read for everyone.

## Decision

1. **The values are data** in `macos/MARVINLogic/UIStandard.swift`. `macos/MARVIN/MarvinTheme.swift` gives them to SwiftUI. `DESIGN.md` explains them.
2. **Type:** 22, 15, 13, 12 and 11 points. Nothing that is read is smaller than 11. A symbol may be.
3. **Colour:** two greys for text, and `success`, `warning`, `danger`, `info` and `plan`. Each has at least 4.5:1 on every surface, light and dark. A third grey is for disabled things and never for words.
4. **Space:** 2, 4, 6, 8, 12, 16 and 24 points, and 20 inside a sheet. **Corners:** 3 for a badge, 5 for a chip, 6 for a card, 10 for a panel.
5. **A click target is at least 22 by 22 points.** A button with only an icon has a tooltip and a name for VoiceOver.
6. **Sheets and popovers use `SheetKit.swift`.** Every sheet closes with Esc.
7. **Light and dark both ship.** MARVIN follows the system until the user picks one with the theme command.
8. **Every screen is listed** in `docs/design/screen-inventory.md`. A test fails when a view is missing there.
9. **The source is scanned for text below 11 points and for the system's low-contrast colours.** An exception carries `ui-standard:allow <reason>` on its line. Files that draw their own palette, for code and file types, are exempt by name.

## Consequences

- Text takes more room in narrow panes and is cut sooner. A row keeps one line and has a tooltip.
- With two greys, order comes from weight and position.
- The state colours do not follow the system's Increase Contrast setting by themselves.
- The scan knows the font and colour patterns that it was given. Spacing, corners, click targets and Esc are checked by eye.

## Where it is enforced

- `macos/MARVINLogic/UIStandard.swift`, `macos/MARVINLogic/UIStandardScan.swift`, `macos/MARVINLogic/ScreenInventory.swift`; tests "The UI standard" and "Screen inventory covers every view" in `macos/MARVINTests/main.swift`.
- `macos/MARVIN/MarvinTheme.swift`, `macos/MARVIN/SheetKit.swift`.

## Alternatives not taken

- **The system's semantic colours.** They follow accessibility settings, but fail the contrast at the default setting.
- **An own component library.** Native controls are what makes the app feel like a Mac app.
