---
name: MARVIN (native macOS app)
description: A dense, flat, hairline-separated macOS IDE shell in close greys, built on native AppKit/SwiftUI controls with the system accent and AA-checked text colours.
colors:
  chrome-dark: "#181818"
  chrome-light: "#F3F3F3"
  content-dark: "#1F1F1F"
  content-light: "#FFFFFF"
  inset-dark: "#262626"
  inset-light: "#F7F7F7"
  hairline-dark: "#2B2B2B"
  hairline-light: "#E5E5E5"
  control-border-dark: "#737373"
  control-border-light: "#8A8A8A"
  text-primary-dark: "#D4D4D4"
  text-primary-light: "#1F1F1F"
  text-muted-dark: "#ABABAB"
  text-muted-light: "#5C5C5C"
  text-disabled-dark: "#686868"
  text-disabled-light: "#9E9E9E"
  row-selected-dark: "#37373D"
  row-selected-light: "#E4E6F1"
  row-hover-dark: "#2A2D2E"
  row-hover-light: "#F0F0F0"
  success-dark: "#6BD18F"
  success-light: "#1E6E38"
  warning-dark: "#F0A94E"
  warning-light: "#865000"
  danger-dark: "#FF8D80"
  danger-light: "#B0301E"
  info-dark: "#75BBFF"
  info-light: "#0A58A6"
  plan-dark: "#C9A0F5"
  plan-light: "#7332AE"
  git-added-dark: "#6BD18F"
  git-added-light: "#257641"
  git-modified-dark: "#E8BD78"
  git-modified-light: "#8B5E18"
  git-deleted-dark: "#FF8571"
  git-deleted-light: "#BC3925"
typography:
  display:
    fontFamily: "SF Pro (system)"
    fontSize: "22px"
    fontWeight: 600
  title:
    fontFamily: "SF Pro (system)"
    fontSize: "15px"
    fontWeight: 600
  body:
    fontFamily: "SF Pro (system)"
    fontSize: "13px"
  label:
    fontFamily: "SF Pro (system)"
    fontSize: "12px"
  detail:
    fontFamily: "SF Pro (system)"
    fontSize: "11px"
  code:
    fontFamily: "SF Mono (system monospaced)"
    fontSize: "12px"
  code-small:
    fontFamily: "SF Mono (system monospaced)"
    fontSize: "11px"
rounded:
  badge: "3px"
  chip: "5px"
  card: "6px"
  panel: "10px"
spacing:
  xxs: "2px"
  xs: "4px"
  s: "6px"
  m: "8px"
  l: "12px"
  xl: "16px"
  xxl: "24px"
  sheet: "20px"
  pane-header-height: "38px"
  rail-width: "44px"
  status-bar-height: "22px"
  hit-minimum: "22px"
components:
  chip-neutral:
    backgroundColor: "{colors.inset-dark}"
    textColor: "{colors.text-primary-dark}"
    typography: "{typography.detail}"
    rounded: "{rounded.chip}"
    padding: "4px 8px"
  chip-neutral-hover:
    backgroundColor: "{colors.row-hover-dark}"
  chip-neutral-pressed:
    backgroundColor: "{colors.row-selected-dark}"
  pane-row:
    rounded: "{rounded.chip}"
    padding: "3px 10px"
  pane-row-selected:
    backgroundColor: "{colors.row-selected-dark}"
  pane-row-hover:
    backgroundColor: "{colors.row-hover-dark}"
  pane-header:
    height: "{spacing.pane-header-height}"
    padding: "0 10px"
  notice-strip:
    rounded: "{rounded.card}"
    padding: "6px 10px"
  user-bubble:
    backgroundColor: "{colors.inset-dark}"
    rounded: "{rounded.panel}"
    padding: "8px 12px"
  activity-rail:
    backgroundColor: "{colors.chrome-dark}"
    width: "{spacing.rail-width}"
---

# Design System: MARVIN (native macOS app)

> **Where the values come from.** The type, colour, hit-size and sheet values are the standard of [ADR-0149](docs/decisions/0149-ui-standard.md): they live in `macos/MARVINLogic/UIStandard.swift` and tests hold them. The rest describes the Swift sources under `macos/MARVIN/`.
>
> Hex values in the frontmatter are the *dark / light* pair from `MarvinTheme.swift` (one key per appearance, because the format holds one value per key). Component tokens use the dark values; the light counterpart is the matching `-light` color.

## Overview

**Creative North Star: "The Quiet Instrument"**

MARVIN's shell is a dense, flat tool that recedes so the work (code, a plan, a diff, a confirm) leads. The source states the principle itself: regions are "separated by hairline borders, not by fill contrast" (`MarvinTheme.swift`), and the palette is two close greys sampled from Antigravity/VS Code chrome (sidebar `#181818`, editor `#1F1F1F`, `MarvinTheme.swift`). A darker sidebar separates too much.

On top of that flat shell sit native macOS controls (system `Toggle`/`Button`/`Picker`), the system accent color, SF Pro for interface text, SF Mono for anything code-like, and SF Symbols for icons. The one hand-built control vocabulary is the left-pane set from ADR-0114 (`PaneHeader`, `PaneSectionHeader`, `paneRow`, `InlineChipStyle`, `paneIconButton`, `PaneNoticeStrip`, `PaneEmptyView`). Chrome type is small (11–12 pt); the chat transcript and editor carry the larger sizes.

Brand commitments that constrain the look (from PRODUCT.md): the user remains overwatch, so status, confirms and review state must stay legible at a glance; the app stays native and keyboard-first; the assistant is called "marvin" in the transcript gutter.

**Key Characteristics:**
- Two surface greys 1–2 steps apart; hairline borders do the separating.
- Light and dark both ship, as fixed hex pairs resolved per appearance, not as derived system colors.
- Dense, small chrome type with a fixed-point scale; semantic text styles in the transcript.
- Monospace is a first-class voice (tool rows, role labels, editor), not just code.
- Hover is a real affordance; press feedback is a 0.97 scale and a deeper fill.
- The system accent is the only chromatic brand color; the app defines none of its own.

## Colors

A near-monochrome shell, the user's system accent, and five state colours. The
values are data in `macos/MARVINLogic/UIStandard.swift` (`UIPalette`);
`MarvinTheme` is their SwiftUI face. `MARVINTests` holds the ratios (ADR-0149).

### Surfaces and text
- **Chrome** `background` (rail, sidebar, strips), **content** `panel` (editor, chat, viewers), **inset** `elevated` (code blocks, the composer, cards, floating panels).
- **Hairline** `border` separates regions and is deliberately faint. A control with no fill of its own is edged with `controlBorder` (3:1 on chrome and content).
- **Primary text** `textPrimary` (at least 7.9:1 on every surface).
- **Secondary text** `textMuted` (at least 5.1:1 on every surface). There is no third grey for words: a third one cannot reach 4.5:1. Do not use `.secondary` or `.tertiary`, whose light values are 3.8:1 and 1.9:1.
- **Disabled** `textDisabled` for disabled controls and decorative glyphs only, never for a sentence.

### State
`success`, `warning`, `danger`, `info`, `plan` are each at least 5.0:1 as text on every surface in both appearances, so the same token serves a word, a glyph and, at low opacity, a fill. The system `.red` / `.orange` / `.green` are not used for text (light values 1.8 to 3.6:1). Every state also has a glyph or a word; colour is never the only cue.

### Accent
The system accent (`Color.accentColor`) is the one chromatic brand colour: the primary chip, the active rail bar, selection and focus. It is the user's choice, so as words it goes through `MarvinTheme.onWash` in a chip and is `MarvinTheme.accentText` elsewhere: the same hue, lighter in the dark appearance and darker in the light one until it reads at 4.5:1 on its own wash, on every surface (`AccentFill`; the default blue becomes `#75B7FF` and `#0052AB`).

### Git, syntax and file types
Git colours live in `GitStatusPalette` (at least 4.5:1 on every surface). Syntax and file-type colours are their own palettes and are not tokens.

### Tints
A semantic fill is the state colour at low opacity: 0.08 for a strip or card, 0.14 to 0.18 for a badge, 0.15 / 0.24 / 0.32 for a chip at rest, hover and press.

### Named rules
**The Hairline Rule.** Regions are separated by a 0.5 to 1 pt `MarvinTheme.border`, not by fill contrast.
**The One Accent Rule.** At most one accent-filled (primary) chip or button per group.
**The Outcome Color Rule.** Green, orange and red mean outcome and are paired with a distinct glyph.

## Typography

SF Pro for prose, SF Mono for machine text (tool names, paths, counts, code).
One scale, `MarvinFont`:

| Token | pt | Use |
|---|---|---|
| `display` | 22 semibold | a screen's one headline (startup, onboarding, welcome) |
| `title` | 15 semibold | a sheet's or window's title |
| `headline` | 13 semibold | a card or section headline |
| `body` | 13 | reading text |
| `label` / `code` | 12 | rows, fields, controls, code |
| `detail` / `codeSmall` | 11 | metadata, hints, badges. The floor. |

**Nothing a person has to read is below 11 pt.** `.caption`, `.caption2` and
`.footnote` are 10 pt on macOS and are not used; `MARVINTests` scans the views.
A glyph (`Image(systemName:)`) is not text and may be smaller. Weight and
colour carry hierarchy inside a size. Uppercase tracked labels are for pane
titles only; a user-supplied name is never uppercased. Counts and money use
monospaced digits.

## Layout

An IDE shell: a 44 pt activity rail, a resizable sidebar (ideal 260, min 45),
content and chat (min 320) and a 22 pt status bar. All left panes stay mounted,
so a pane never declares an intrinsic width (`minWidth: 0`, clip; ADR-0114).
The pane header is 38 pt. Rows are padded 3 by 10. Transcript rows have a 56 pt
role gutter for non-user messages.

**Spacing** is `MarvinSpace`: 2, 4, 6, 8, 12, 16, 24, and 20 for a sheet's
padding. New code takes a step from the scale; a one-off value moves when its
view is touched.

**Sheets and popovers** use `SheetKit.swift`: `MarvinSheetHeader` (15 pt title,
12 pt explanation), `MarvinSheetFooter` (note on the left; Cancel, then the
primary action, on the right), `.marvinSheet(width:)`, `.marvinPopover(width:)`.
Esc closes every sheet; Return is the default action except where Return would
be a consent (ADR-0112).

**Density.** Small native controls by default. A pointer target is at least
22 by 22 pt (`MarvinIcon.hitMinimum`), also when its glyph is 9 pt.

## Elevation & Depth

Flat and tonal: three surfaces and hairlines. Nothing in the layout casts a
shadow. A panel that floats over content inside the window (a completion list)
uses `.marvinFloating()`: inset fill, hairline edge, one soft shadow, `panel`
radius. Sheets and popovers take the system's own elevation.

### Interaction states
| State | Cue |
|---|---|
| rest | no fill (rows, icon buttons) or inset fill with `controlBorder` (chips) |
| hover | `rowHover` |
| pressed | `rowSelected`, plus a 0.97 (chip) or 0.94 (icon) scale unless Reduce Motion is on |
| selected | `rowSelected`; on the rail also a 2 pt accent bar |
| focused | the native focus ring on controls; in a keyboard-owned list, a 1.5 pt accent hairline inside the selected row |
| disabled | `textDisabled` for icon buttons, `disabledOpacity` 0.45 for custom controls, the system's own for native ones |

### Motion
One `easeOut(0.18)` for pane and tab transitions, `snappy(0.14 to 0.16)` with no
bounce for press and hover. Movement and scale are dropped under Reduce Motion
(`MarvinMotion.with`); fades and colour changes stay. No new continuous
animations.

## Shapes

Continuous corners. `MarvinTheme.Radius`: **badge 3**, **chip 5** (buttons,
chips, rows, fields), **card 6** (notices, cards, code blocks), **panel 10**
(floating panels, the user bubble). Borders are 0.5 pt on chips and 1 pt
on cards. Icons are SF Symbols at `MarvinIcon` sizes (9 chevrons, 12 beside
text, 16 leading a block, 28 empty state); file and folder icons come from the
vendored Symbols theme.

## Components

### Buttons and chips
- **Chip** (`InlineChipStyle`, `InlineActionChip.swift`): the one way an inline action reads as an action. Radius 5, 0.5 pt stroke, label medium 11, padding 8×4 (compact 7×3), `lineLimit(1)` and `fixedSize` so it clips rather than wraps.
- **Roles**: `filled` (a library detail's one main button), `primary` (accent text through `onWash`, accent-tinted fill 0.15/0.24/0.32, at most one per group), `neutral` (inset fill, hairline stroke, primary text; hover → row-hover, pressed → row-selected), `tinted(Color)` (reserved for a decision pair whose colour is the cue, such as the confirm card's Deny / Allow; a row's Merge, Sync, Stop and Resume are `neutral`, and a row's one call to action is `primary`). The primary of a group is the safe, common action: Merge all is primary, Prepare MR… (spends CI minutes) is neutral.
- **Icon button** (`paneIconButton`, `PaneControls.swift`): size + 10 square, never under 22 pt, muted glyph at medium weight, radius 5, hover → row-hover, pressed → row-selected, 0.94 scale.
- **Enable toggle** (`PaneEnableToggle`): a real `Toggle` with `.switch` style and `.mini` size, used at the right edge of a Skills or Plugins row. Chosen over a tinted glyph because enabling a plugin loads MCP servers.

### Left-pane rows and headers
- **Pane header** (`PaneHeader.swift`): 38 pt, optional 11 pt medium symbol, uppercase 11 semibold title, optional 11 pt muted subtitle (middle truncation), trailing actions keep their size while the title yields.
- **Section header** (`PaneSectionHeader.swift`): 11 semibold, optional chevron (9 pt, collapsible), count in a tinted capsule that only shows when the count is worth showing.
- **Row** (`paneRow`, `PaneRow.swift`): modifier, not a container: padding 3×10, radius 5, selected/hover fills; the caller owns hover state.
- **Notice strip** (`PaneNoticeStrip.swift`): glyph + headline 11 (+ optional 11 detail), at most one verb chip ("Retry"/"Undo"), dismiss `xmark`; fill is the kind's tint at 0.08 (none for info); radius 6. Detail is deliberately not selectable (ADR-0062).
- **Empty / loading** (`PaneStateViews.swift`): centered column capped at 360, symbol 28 light in `textDisabled`, headline + hint, optional neutral chip; loading is a 0.6-scaled small `ProgressView` with 11 muted text.

### Library: installed things (`PaneLibrary.swift`)
Skills and Plugins are one layout with two sets of data and words. A third
screen for installed things uses it too; a difference that is not a word is
added to the layout, not to the pane.
- **Tabs answer one question each**: Installed (what do I have), Updates (what is newer; the number is in the tab and disappears at zero), Browse or Suggested (what could I add). State, work and catalogue never share a scroll.
- **A row is quiet**: a mark only when something needs a person, name in mono 12, one line, the switch at the right edge. No button, except in Browse on the row under the pointer and the selected one (Install). Every verb is in the detail, in the "…" under the pointer, in the context menu and in VoiceOver's actions, from one list. A row without a description has one line, not a placeholder.
- **One accent button per screen**: the detail's main verb, or Update All in Updates, where the detail beside it is then neutral. It is the `filled` chip: white on the accent, darkened until it reads at 4.5:1 whatever accent the person chose (`AccentFill`).
- **The detail answers in order**: name, what it is, whose it is, what is wrong, on or off, actions, what it loads, where it comes from. With nothing selected the space beside the list is an overview of the tab, whose lines lead to the rows they count.
- **Width** (`LibraryLayout`): from 640 pt the detail sits beside the list; the list is 40 % of the width between 280 and 400, the detail's content at most 600 (65 to 75 characters a line). Below 640 the detail takes the list's place, and Back or Esc returns to the same row.
- **Marks** differ by shape and words, then colour: not loaded, update failed, loaded with a warning, update available (`LibraryMark`).

### Navigation
- **Activity rail** (`LeftPane.swift`): 44 pt wide, 34 pt tall buttons, 15 pt medium SF Symbol; muted at rest, primary on hover/selected; selected shows `row-selected` fill and a 2 pt accent leading bar. A custom AppKit hit layer supplies the tooltip, because SwiftUI `.help` "never surfaced" there (comments on `ActivityBarButton` / `TooltipHitLayer` in `LeftPane.swift`; `HoverTooltip.swift`).
- **Dividers**: `MarvinDivider` (`MarvinTheme.swift`), a `Divider()` overlaid with the hairline color so it stays orientation-aware.

### Chat transcript
- **User message**: right-aligned bubble, inset fill, 1 pt hairline stroke, radius 10, padding 12×8, tracked uppercase mono "you" label in the accent's text colour. Neutral rather than accent-tinted because background-job reports arrive as user messages and would fill the chat with colour.
- **Assistant / system / result**: no bubble; a 56 pt mono role gutter colored by role (assistant → primary, system → muted, result → muted at 0.7).
- **Tool call block** (`ChatMessageRow.swift`): radius 6 container on the inset fill with a hairline (`danger` 0.4 stroke only when the call failed), a name badge led by a kind glyph (`terminal`, `doc.text.magnifyingglass`, `pencil`, `globe`), glyph and name in the kind's tint on `tint.opacity(0.15)` (the block itself stays neutral), input/output in mono 11, errors in `danger`. Tool-kind hues are teal (execute), blue (read), indigo (write) and purple (web); `other` stays neutral grey. Light and dark use per-scheme hexes (light 0B6B7D / 0A4FB8 / 4338B8 / 7B2FB0; dark 4FC9DD / 6AAEFF / A3A1F9 / CB94F4), each ≥ 4.5:1 for the label on its 0.15 fill. Never green, orange or red, which are left to the outcome (Outcome Color Rule).
- **Confirm card** (`ConfirmSheet.swift`): in the tray above the input (ADR-0112), shield glyph in `warning` (`plan` for plan approval), mono tool badge on a tint of it, `Deny` (small) and `Allow` (small, `.borderedProminent`).
- **Exact act** (`ExactAct.swift`): the one box for a text the user says yes to. Parts with a muted title, mono for code; hidden characters as bold marks on a `warning` tint at 0.28 with `textPrimary`, folds in muted italic; "… 40 more lines" where it is cut, one *Show All* link. While it is cut, *Read All of It First…* stands in the consent button's place. No `.textSelection`; Copy is in the menu. The git confirm sheet lists its files in it, one whole path a line.

### Chat pane chrome, composer and row actions
- **Two bars above the transcript, not three**: the tab strip, then one header holding project, tree chip, the posture pill and history. When the pane is too narrow for all four, the pill drops to a second line of the same bar (`ViewThatFits`); there is no separate posture bar or divider.
- **The composer's send row**: mode, effort, advisor effort, paperclip, then the turn's state, then Stop and Send or Queue. State text yields first (`layoutPriority(-1)`); Stop All is an icon (it is the rarer, wider act); the attachments strip takes no height until something is attached. A borderless `Menu` draws an icon plus its FIRST `Text` only, so a menu label carries one `Text`.
- **A row offers two actions and a "…"**: Backlog rows keep Promote to plan and Done, with Details, Export to issue and Dismiss in the menu, so Done and Dismiss are never adjacent. Severity is a glyph, a colour and a word.

### Empty states, the plan strip and the file header
- **An empty state names its way out**: "No project open" carries an "Open Project…" chip in every pane (`PaneEmptyState.offersOpenProject`, set by `noProject`; ⌘O is the same command). Other empty states stay chip-less unless the pane passes an action.
- **The plan strip says what it counts**: "0 of 3 steps", because the count is of top-level steps and the ticks beneath are sub-tasks. A finished step is dimmed, not struck through (the tick already says done); the step in progress is the one at full weight.
- **A file's header shows its path relative to the project**, with the absolute path in the tooltip.
- **Resize grips can be stepped**: the composer's and the plan strip's grips are VoiceOver-adjustable (24 pt a step).

### Diff rows
- **One vocabulary for both diff surfaces** (`DiffRows.swift`): the Source Control diff sheet and Review Changes draw a line with the same `DiffLineRow`: a wash of the adaptive git colour (`GitDecorationColor` at 0.14) behind **primary** text, a +/− sign in the git colour, an optional 40 pt number gutter, SF Mono 11.5 with 10 pt line numbers, long lines wrapping. The text is never tinted, so contrast does not depend on a hue; the sign carries the meaning without colour. Hunk bars are `DiffHunkBar` (`@@` header in 11 pt mono on chrome, actions optional). The sheet parses `git diff` text with `UnifiedDiff` (MARVINLogic), replaces git's `diff --git` / `index` / `---` / `+++` lines with one summary strip (new / deleted / renamed / mode, +N −M), and falls back to the raw text, with a line saying so, when the text is not one file's diff.
- **Accept and Reject do not weigh the same**: Reject restores the baseline on disk, Accept only stops a change counting as pending. Review-wide and file-level: Accept is bordered-prominent, Reject plain and one gap away. Per hunk: Accept bordered, Reject borderless secondary.

### Editor and markdown
- Editable `NSTextView` (`EditorTextView.swift`) with a gutter for line numbers and change marks (`EditorGutter.swift`) and tree-sitter highlighting (`FileViewerView.swift`), SF Mono 12, lines 15 pt high, a tab four characters wide; inline hex-color swatches drawn as an attribute, not inserted text (`ColorSwatchAttachment.swift`); diagnostics underline in a dotted line using the git deleted/modified RGB (`FileViewerView.swift`).
- `MarkdownView` renders prose through `NSTextView` (`RichText`), tables, code blocks and quotes; heading sizes are relative to the body size (`MarkdownView.swift`).

## Do's and Don'ts

### Do:
- **Do** use `MarvinTheme` colors (`background`, `panel`, `elevated`, `border`, `controlBorder`, `textPrimary`, `textMuted`, `rowHover`, `rowSelected`, and the state colours) for surfaces and text, so appearance switching stays consistent.
- **Do** separate regions with `MarvinDivider` / `MarvinTheme.border`, not with a darker fill.
- **Do** build left-pane UI from the ADR-0114 vocabulary (`PaneHeader`, `PaneSectionHeader`, `paneRow`, `chip`/`rowChip`, `paneIconButton`, `PaneNoticeStrip`, `PaneEmptyView`).
- **Do** take sizes from `MarvinFont`, `MarvinSpace`, `MarvinIcon` and `MarvinTheme.Radius`.
- **Do** give every status color a glyph, and keep at most one accent-filled chip per group.
- **Do** keep a pane's intrinsic width at zero (`minWidth: 0`, `Spacer(minLength: 0)`, clip) because all seven panes stay mounted.
- **Do** honor Reduce Motion by dropping scale effects (already done in chip and icon button).
- **Do** give a neutral chip its own stroke and not the hairline: the hairline is 1.25:1 and cannot show that the chip is a button. The stroke is `controlBorder`, and `textMuted` under Increase Contrast (`InlineActionChip.swift`).
- **Do** mark an editor-gutter change by shape as well as hue: added is a solid 3 pt strip, modified is the same strip hatched 2 pt on / 2 pt off, removed is a triangular pip (`EditorGutter.swift`). A status colour that reaches high pressure also gets a glyph: `ctx` swaps its gauge for a warning triangle at high and critical (`ContextBand.needsWarningGlyph`).
- **Do** keep Return off a confirm: a tool confirm's Allow is ⌘⏎ and Deny is one click, so a stray Return never consents (ADR-0112).
- **Do** draw every act a button allows with `ExactAct`, and hold the button while any of it is cut (`docs/design/supervisor-screens.md`, "The rule for a yes"). No `lineLimit` or truncation on it.
- **Do** set machine-flavored text (tool names, paths, counts) in SF Mono.

### Don't:
- **Don't** make a primary action look like text: a plain tinted button strips every control cue (`InlineActionChip.swift`).
- **Don't** add a height transition inside a pane slot, or `.textSelection` on a `ScrollView`-rooted left-pane view: both have crashed or oscillated layout (`PaneNoticeStrip.swift`, ADR-0062).
- **Don't** make a pane header `.focusable()`: macOS draws a focus ring around the whole pane (`PaneHeader.swift`).
- **Don't** tint the user bubble with the accent: injected background-job reports are user messages (`ChatMessageRow.swift`).
- **Don't** use a bare `Spacer()` in a header row; it contributes intrinsic width (`PaneHeader.swift`).
- **Don't** introduce shadows or materials without a reason; shadows belong to floating panels only.
- **Don't** set words in `.secondary`, `.tertiary`, `.caption` or a system state colour. Mark a real exception with `// ui-standard:allow <reason>` on the line (for example a native `List` row whose selection recolours `.secondary`).
- **Don't** ship an icon-only button without both `.help` and `.accessibilityLabel`.
- **Don't** show an error as a raw dump. Say what happened and how to recover, in one sentence (`ErrorText.plain`), with Retry where a retry can help.
- **Don't** set an explanation of danger or consent in monospace. It is prose.

## Words

Title Case for buttons and menu items, sentence case for everything else. One
act has one name everywhere:

| Use | For |
|---|---|
| Retry | Doing a failed thing again |
| Refresh | Reading the same thing again |
| Reload from Disk | Replacing the editor's text with the file's |
| Discard Branch… | Dropping a tab's branch and work |
| Open Diff | Showing a change |
| Show Log | Showing a log |
| Clear Filters | Removing every filter |
| Disable Supervisor… | Ending the supervisor for a project |
| Stop | Ending a turn |
| Kill | Ending a process |

## Unsaved text

Text a person typed is never dropped without asking.

- Buffers live at app scope (`FileViewerModel.shared`), not in a view, so closing a pane cannot lose them. What happens to them is decided in `MARVINLogic` (`UnsavedText.swift`, `EditorBuffer.swift`), where it is tested.
- Quitting, switching the project and Close All ask once: Save All, Cancel, Discard Changes.
- Renaming a file takes its unsaved text along. Moving a file to the Trash keeps its tab when it has unsaved text.
- A file that was deleted on disk is written back only from the button that says so, and never over a file that exists again.
- A crash, a forced quit or a kill is not covered.

## Known gaps

- Hover, focus rings and VoiceOver need a check in the running app; the snapshot harness cannot show them.

Every surface is listed in [`docs/design/screen-inventory.md`](docs/design/screen-inventory.md).
Per-pane structure is [`docs/design/pane-standard.md`](docs/design/pane-standard.md).
