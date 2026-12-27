# ADR-0149 — The UI standard after the 2026-12 overhaul

- **Status:** Accepted — implemented 2026-12-27; open points are in the [audit](../design/ui-audit-2026-12-27.md)
- **Date:** 2026-12-27
- **Extends:** [ADR-0114](./0114-one-vocabulary-for-the-left-pane.md), [ADR-0112](./0112-one-place-for-each-thing.md)

## Context

The owner asked for the UI/UX Pro Max rules to be applied to every screen.
ADR-0114 gave the left pane one vocabulary; the rest of the app had none.
Measured on 2026-12-27, before this work:

- About 660 text sites below 11 pt (`.caption`, `.caption2`, fixed 9 to 10.5 pt).
- `.secondary` in light mode 3.80 to 3.98:1, `.tertiary` 1.86 to 1.88:1,
  system orange and green as text 1.79 to 2.31:1, dark "deleted" 2.98:1 on a
  selected row.
- No spacing, type or icon tokens; corner radii of nine different sizes.
- Icon-only buttons with no name or tooltip, some with a hit area of a 9 pt glyph.
- No complete list of the app's screens, so no review could claim to be complete.

The skill's advice is mostly for touch and web. What applies to a dense
pointer-and-keyboard Mac app is: AA contrast in both appearances, a legible
type scale, visible states and focus, named controls, Esc and Return behaving,
reduced motion, and consistent wording. 44 pt touch targets, web fonts and
landing-page patterns do not apply. Native controls, SF fonts, SF Symbols, the
system accent, the orb and the dry voice stay.

## Decision

1. **The values are data** in `MARVINLogic/UIStandard.swift`; `MarvinTheme` is
   their SwiftUI face (`MarvinFont`, `MarvinSpace`, `MarvinIcon`, `Radius`,
   colours). `DESIGN.md` is the prose.
2. **Type:** 22 / 15 / 13 / 12 / 11. Nothing a person reads is below 11 pt.
3. **Colour:** two text greys (primary, secondary), a disabled grey that is not
   for words, and `success` / `warning` / `danger` / `info` / `plan`, each at
   least 4.5:1 on every surface in both appearances. `controlBorder` for the
   edge of an unfilled control.
4. **Hit area** at least 22 by 22 pt; every icon-only button has a tooltip and
   an accessibility label.
5. **Sheets and popovers** share `SheetKit.swift` (header, footer, padding,
   badge, floating panel). Every sheet closes on Esc.
6. **Every screen is listed** in `docs/design/screen-inventory.md`, and a test
   fails when a new View type is missing from it.
7. **Checked, not asked:** `MARVINTests` holds the ratios, the floor and a
   source scan for small text and low-contrast colours. A real exception is
   marked `ui-standard:allow <reason>` on its line.

### What this changes in ADR-0114

- The 11 pt floor was a rule for the panes it migrated; it is now app-wide and
  scanned.
- The radius scale gains `panel` 10.
- Chips are 11 pt (compact included) with 4 pt vertical padding; icon buttons
  are never under 22 pt.
- `PaneEmptyView`'s symbol is 28 pt in `textDisabled`.

### What this changes in DESIGN.md

- Status colours are no longer the
  system's `.red` / `.orange` / `.green` as text, because their light values
  cannot be read; they are the tokens above.
- `textMuted` changes from `#6E6E6E` / `#9D9D9D` to `#5C5C5C` / `#ABABAB`, and
  replaces `.secondary` and `.tertiary`.
- The dark git "deleted" colour changes from `#D95440` to `#FF8571`.
- Its consent rules (no Return on a confirm's Allow) are unchanged.

## Consequences

- Text is larger in the densest places (status bar, tool rows, pane metadata),
  so a narrow pane truncates sooner. Each row keeps one line and its tooltip.
- Two text greys instead of three: hierarchy inside 11 pt comes from weight and
  position.
- State colours are darker in light mode than the system's and no longer follow
  Increase Contrast by themselves.
- The syntax and file-type palettes and the Brain visualisation are outside the
  standard.

## Alternatives considered

- **Keep system semantic colours.** They adapt to accessibility settings, but
  `.tertiary` and the status colours fail contrast at the default setting, on
  our greys, for everyone.
- **A component library rewrite.** Rejected: native controls are the identity,
  and a rewrite puts the layout history (ADR-0062) at risk.
- **Rename tokens** (`textMuted` to `textSecondary` in Swift). Rejected as
  churn across parallel branches.

## Scope of Done

- [x] Every surface listed, with a test that keeps the list complete
- [x] Offscreen snapshots for every surface that can be rendered, light and dark
- [x] Audit written, ranked, with measured contrast
- [x] Tokens in `MarvinTheme` and `DESIGN.md`; contrast, floor and scan in `MARVINTests`
- [x] Shared kit on the standard; mechanical replacement across the views
- [ ] Areas A, B and C of the audit's split

## Related

- [`docs/design/screen-inventory.md`](../design/screen-inventory.md),
  [`docs/design/ui-audit-2026-12-27.md`](../design/ui-audit-2026-12-27.md),
  [`docs/design/pane-standard.md`](../design/pane-standard.md)
