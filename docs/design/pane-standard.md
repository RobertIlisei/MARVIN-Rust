# The pane standard

One standard for every side pane and panel. The kit (`macos/MARVIN/Pane*.swift`)
carries it, the rules in `macos/MARVINLogic/` decide it, and three source scans in
`MARVINTests` hold it. It builds on
[ADR-0114](../decisions/0114-one-vocabulary-for-the-left-pane.md).

## 1. Why there is one

A person who has learned one pane should have learned them all. The kit makes
the right thing the short thing to write. Skills, Plugins and Practice are built
from it entirely. Panes that still draw some of their own rows or headers are on
a named allowlist (§4), and the list only gets shorter.

## 2. The standard

Each rule names the Mac convention it follows (`apple-design`: familiarity,
consistency, wayfinding, agency, feedback, grouping, craft) and what to do and
not do, from this app.

### 2.1 The anatomy of a pane

```
 PANE TITLE  12              [ one verb ] [ … ]      header, 38 pt, always present
 ┌──────────────────────────────────────┐
 │ ⌕ Filter skills                      │             filter, only if the pane has search
 └──────────────────────────────────────┘
 ⌄ Findings  3                        [ Run now ]    group header: disclosure, count, ONE bulk action
   ⚑  ship.unreviewed          [ Approve ]  …       row
      3 sessions · 10 % of sessions                   ONE secondary line
 › Dismissed  25                                      closed: draws nothing below its header
 ───────────────────────────────────────────────
 ⚠ All up to date, but 2 could not be checked.        notice, at the bottom, kind visible
```

The header never scrolls; the body does. Wayfinding (*where am I, what can I do
here, how do I get out*) is answered by the same four places in every pane.

### 2.2 Pane header

| | |
|---|---|
| **Is** | Title (uppercase 11 pt semibold, or the project name at 12 pt), an optional count (`count:`), an optional one-phrase subtitle ("ran 2h ago"), and **at most two trailing actions**: the one verb the pane exists for, and a `PaneOverflowMenu` for everything else. Search sits directly under it. |
| **Convention** | A toolbar holds the primary verb and an overflow; the rest is in a menu (Finder, Mail, Xcode). Hierarchy: the most important thing is the most obvious. |
| **Do** | Skills: `SKILLS 46   [Add…] […]`. Check for updates and Reload are in the menu. |
| **Do not** | Five buttons, three with labels: at sidebar width *Run now* becomes *Run no…*. |
| **Kit** | `PaneHeader(title:symbol:uppercase:subtitle:count:trailing:)`, `PaneActionButton`, `PaneOverflowMenu`. |

### 2.3 Group header

| | |
|---|---|
| **Is** | Disclosure chevron, label (11 pt semibold, muted, not uppercase: the pane title is the uppercase line), a count capsule (tinted: orange for "needs attention", accent for an update; hidden at zero), and **at most one bulk action** on the right ("Update all (3)", "Discover"). Click, Space or Return opens and closes it. The choice is remembered per pane and per group. A filter that is active shows its matches even in a closed group. |
| **Convention** | Source lists and disclosure groups (Finder sidebar, Xcode navigator): disclosure is how a long list is made short; the state is remembered across launches. Agency: the person decides what is in the way. |
| **Do** | Skills opens with *Off in this project (25)* closed: 46 skills read as 20 rows. |
| **Do not** | A list of forty finished sessions with no way to fold it. A paragraph under every header explaining the group: it is the header's tooltip (`help:`). |
| **Kit** | `PaneGroup(store:id:title:count:tint:help:startsCollapsed:filterActive:trailing:content:)`, `PaneCollapseStore(pane:)`, `PaneSectionHeader` (the header alone, with `onToggle`). |

A group with nothing in it is **not drawn**; a group with a reason to exist
and nothing to show draws a `PaneNote`. Collapsing is instant, not animated:
a height transition inside a mounted pane slot re-lays out the whole sidebar
(ADR-0062). Only the chevron turns.

### 2.4 Row anatomy

```
[leading]  Title ......................... trailing state    [action]  […]
           one secondary line, truncated
```

| Part | Rule |
|---|---|
| **Leading** | A glyph that says what the row *is* (a shape, never colour alone). One width, so titles align down a group. |
| **Title** | One line, 12 pt, truncated in the middle. An identifier (skill, plugin, rule id) is monospaced. |
| **Secondary** | **One** line, 11 pt, muted, truncated at the tail. What would be a second and third line is a *detail*: shown under the row when it is selected. A missing description is a dim, italic "No description", never a blank and never a stray ">" (a YAML marker that slipped through). |
| **Trailing state** | State as **text**, with a glyph when it is a warning or an error ("⚠ Not loaded", "✓ Updated"). If it does not fit, the text goes and the glyph stays. Colour only agrees with the words. |
| **Action** | **At most one visible**: the first `.primary` item, which is the point of the row ("Update", "Approve", "Install"). A destructive verb is **never** visible. Everything else is in the "…" menu, which is also the context menu: right-click and the ellipsis offer one list. |
| **Busy** | A spinner takes the action's place while its work runs. |

**Convention**: a list row in Mail or Finder: icon, name, one line of detail,
detail on the right, controls on hover. Consistency: things that look the same
behave the same and live in the same place.
**Do**: Practice findings: `ship.unreviewed … ⚑ High priority · 3 sessions ·
10 % of sessions   [Approve]  […]`, with Fixed in MARVIN, Draft, Dismiss and
the tier choices in the menu. **Do not**: a card with four small grey
buttons and a bare `0.67 / 1.00`.

Kit: `PaneListRow(rowID:title:titleIsIdentifier:titleIsSentence:leading:secondary:secondaryStyle:trailingText:trailingSymbol:trailingTint:trailingHelp:selected:busy:items:menuLabel:onSelect:showsDetail:detail:)`,
`PaneRowItem`, `PaneRowLeading`. The *decision* of which item is visible is
`PaneRowActionPlan.plan` in `MARVINLogic`, tested.

A row that genuinely does not fit the anatomy (a git file with a status letter,
a chat tab) wears the shared rectangle, `.paneRow(selected:hovering:)`, and
keeps the rest of the rules (type scale, states, accessibility).

### 2.5 Selection, hover, focus

| State | Look |
|---|---|
| **Rest** | Clear. The "…" rests dimmed (50 %) so fifty rows are not fifty bright ellipses. |
| **Hover** | `MarvinTheme.rowHover` fill; the "…" at full strength. Hover is a *real* affordance on a precise-pointer platform. |
| **Selected** | `MarvinTheme.rowSelected` fill and the detail block opens beneath the row. |
| **Keyboard focus** | The selected row of a list that owns the keyboard gets a 1.5 pt accent hairline inside it. The system focus ring is off (`focusEffectDisabled`): it drew a box round the whole pane, twice (see `PaneHeader.swift`). |
| **Press** | Feedback on pointer *down* (the chip deepens and settles at 0.97, no overshoot), critically damped. Reduced motion drops the scale and keeps the colour. |

Convention: a source list shows a quiet grey selection when its list is not
key and the accent when it is.

### 2.6 Empty, loading, error

One sentence, one action, centred in the body, header still on top.

| State | Words | Action |
|---|---|---|
| No project | "No project open. Open a project to see its skills." | Open Project… |
| Nothing yet | "No plugins yet. Install one from a marketplace…" | The pane's verb ("Install…"), and then the header does not repeat it |
| Filter matched nothing | "No skills match “zzzz”." | Clear filter |
| Loading | "Reading the skills index…" | none |
| Error | "Could not load skills. Check that MARVIN's server is running, then try again." | Retry |

**Do not**: `(empty tree)`, `(initialising)`, `(not a git repository)`: a person
cannot tell from debug text whether the app is broken, busy, or waiting for them.
Copy is data: `PaneEmptyState` (`.noProject`, `.nothingYet`, `.filtered`,
`.couldNotLoad`, `.notARepo`, `.noResults`). Kit: `PaneEmptyView`, `PaneLoadingView`.

### 2.7 Notices (the outcome of an action)

Four kinds, each with its own glyph: info, success, warning, error. A success
leaves after three seconds; a warning or an error **waits to be dismissed**,
because the failure is the message that has to be read. One verb at most
("Retry", "Undo"). Not selectable (ADR-0062). Kit: `PaneNoticeStrip`,
`PaneNotice` (`MARVINLogic`).

### 2.8 Type scale: nothing a person must read is below 11 pt

| Token | pt | Used for |
|---|---|---|
| `PaneFont.paneTitle` | 12 semibold | a pane title that is not the uppercase kind |
| `PaneFont.rowTitle` / `rowTitleMono` | 12 | a row's first line |
| `PaneFont.secondary` / `secondaryMono` | 11 | the secondary line, trailing state, notices |
| `PaneFont.group` / `count` | 11 semibold | group labels, header titles, counts |
| `PaneFont.field` | 12 | text in the filter |
| `PaneFont.emptyHeadline` / `hint` | 12 medium / 11 | empty states |
| `PaneFont.action` | 11 medium | button labels (`PaneActionButton`) |

Glyphs (a chevron, a status symbol) are not text and are not on the scale. The
values are `PaneTypeScale` in `MARVINLogic`; a test holds every token to the
floor. The floor is app-wide
([ADR-0149](../decisions/0149-ui-standard.md)) (the rail's count badge included) and these tokens sit on
the one scale in `MarvinFont`; colours are the `MarvinTheme` tokens, not
`.secondary` or `.tertiary`.

### 2.9 Spacing scale

`PaneSpace`: `hairline 2`, `tight 4`, `compact 6`, `standard 8`, **`gutter 10`**,
`section 12`, `roomy 16`; rows are at least 26 pt tall (a pointer target with one
line of text); the overflow button is 24 × 24. The gutter is the left and right
edge of the header, the group header and the row, so they line up.

### 2.10 Keyboard

| Key | Does |
|---|---|
| ↑ ↓ | Move the selection through the visible rows; stops at the ends |
| Home / End | First / last row |
| Return | Activate: the row's one obvious thing (run its primary action, open it) |
| Space | Toggle: the switch, a group's disclosure when the header has focus |
| Esc | Clear the filter; if it is empty, clear the selection |
| Letters | Type-ahead: the next title that starts with them; a one-second pause starts a new word; one letter again cycles |
| ⌘ and ⌃ chords | Never swallowed: they belong to the window |

Convention: a source list. The rules are `PaneKeyNav` and `PaneTypeAhead`
(`MARVINLogic`, tested); `PaneScrollList` is the wiring.

### 2.11 Accessibility

Every control has a name: the "…" is "More actions for graphify", the switch is
the skill's name, the clear button is "Clear filter", a group header reads
"Findings, 3 items" with the value "collapsed" or "expanded". State is in
the words and the glyph, never in colour alone. A row's text is one element
(title, secondary and trailing read together); its buttons stay separate.
Reduced motion drops the scale on press and keeps the colour change.

### 2.12 Height: the last open flexible section fills the pane

**The rule: the last open flexible section fills the pane; no fixed-height band
leaves empty space under it.** A band that scrolls is never given a literal
height. In full:

- A folded group takes its header and nothing else.
- An open section takes what its rows need, and never less than a usable
  minimum (five to eight rows) while the pane can afford it.
- When the open sections want more than the pane has, the surplus is shared by
  weight (the change list 2, Branches and Merges 1), each capped at what it wants. The
  list scrolls; the graph keeps its minimum of eight rows; either can still be folded.
- When they want less, the last open section that *can grow* takes the rest. A
  preview of a three-line diff cannot grow; the list and the graph can.
- A new sibling is a new row in the plan, not a new constant.
- **A pane asks for no height.** AppKit asks for a column's least size at about
  0 pt wide, where text that wraps is a letter per line, and holds the split view
  to the answer: one strip once made that 1498 pt in a window of 1319, and the
  rail and the pane's header stood behind the title bar. `LeftPane` therefore
  frames the column with `minHeight: 0` and `alignment: .top`, and each pane's
  outer frame has `minHeight: 0` too. `scripts/source-control-check.sh` measures
  it in every pane.

The decision is `PaneBandPlan.contentHeights(available:sections:)` in
`MARVINLogic` (pure, tested: fixed cases and a 400-case property run that checks
nothing overflows and nothing is left empty while a section could grow). The
view measures the band with `onGeometryChange` on a clear rectangle and draws the
sections in an overlay, so what they ask for never feeds back into the
measurement (no `GeometryReader` in a background, ADR-0062); a collapse does not
animate height. Reference: `SourceControlChangesView.band(sections:content:)`.

The empty state of a pane that still has something under it is one line, not a
poster: `PaneEmptyView` is for a pane that has nothing else to show.

Fixed heights that are right: a text editor in a sheet, a control, a glyph box
(under 100 pt). The guard (§4) flags the rest.

### 2.13 A filter that narrows a list is visible on the list

A filter inside a menu is invisible: the filter button wears a count, and
`PaneFilterChips` (kit) says *which*: one removable chip per active filter, and
one "Clear Filters". It draws nothing, and costs no height, when nothing narrows.
Several facets of one kind (status) are joined by OR; kinds of filter (status,
severity, kind, search) are ANDed.

The Project Backlog window is the reference. Its three-way switch (Open / To
review / Resolved) stays the top-level view; a **status facet is a filter within
one scope** (`BacklogStatusFacet`): *In progress*, *Blocked* and *Open, not
started* are Open's, *Done* and *Dismissed* are Resolved's, and *To review* is
its whole scope, so it offers nothing to narrow. The menu shows the current
scope's facets with how many each would show; a facet picked in another scope
waits there and narrows nothing here, so switching scope never leaves a hidden
filter on the list. A row leads its second line with where the item stands, when
it is not plain open: "In progress · tab: fix-it", "Blocked · waits on the lawyer".

### 2.14 A library: installed things, their updates, and more of them

Skills and Plugins draw through `PaneLibrary` and hold no list of their own (a
test checks it). The layout keeps state, work and catalogue apart, and keeps a
row's controls near its name in a wide window.

| Rule | |
|---|---|
| **Three tabs** | Installed, Updates, Browse (Skills: Suggested). A filter looks at one tab and names the others it has matches in ("Show 3 in Browse"). |
| **Installed** | Needs attention, On in this project, Off in this project. A waiting update does not move a row; it adds a mark. Off starts closed above 12 rows. |
| **Row** | Mark, name, one line, switch at the right edge. The exception to 2.4: no visible action, and no "No description" line. In Browse the row under the pointer and the selected one show the main verb ("Install"). |
| **Detail** | Name, description, whose it is, what is wrong and what to do, on or off, actions, what it loads, where it comes from. Always in this order. |
| **Two columns from 640 pt** | List 280 to 400, detail content at most 600. With nothing selected, an overview of the tab (what is on, off and wrong; what an update does; what is offered and from where), its lines leading to the rows they count. |
| **One column below** | The detail covers the list, which stays mounted, so Back finds it scrolled and selected as it was. |
| **Keys** | As in 2.10. Return opens a row; on one that is open it presses the detail's main button. Space moves the switch in Installed. Esc goes back, then clears the filter, then the selection. |
| **Updates when empty** | "Not checked yet" is not "up to date", and neither is "nothing has a source": three texts. |
| **What waits** | "Ready to update" leads; a row there says from, to, and what deserves a look. What's New is its main button: an update is read before it is installed. "Update All" counts only the rows that need no look. "Sources to confirm" holds proposals. A source that does not answer is a muted line in a closed group, without a mark. |
| **On the rail** | The number of waiting updates, in the colour of news. No other state of the library is counted there. |

The width comes from one `GeometryReader` at the root of the pane, which writes no
state (ADR-0062) and asks for no width (ADR-0114).

## 3. The kit on one screen

```swift
// Tokens
PaneFont.paneTitle | rowTitle | rowTitleMono | secondary | secondaryMono | group | count | action | field | emptyHeadline | hint
PaneSpace.hairline | tight | compact | standard | gutter | section | roomy | rowMinHeight

// Header, group, row
PaneHeader(title:, symbol: = nil, uppercase: = true, subtitle: = nil, count: = nil) { trailing }
PaneSectionHeader(title:, count: = nil, tint: = muted, collapsed: = nil, onToggle: = nil, help: = nil) { trailing }
PaneGroup(store:, id:, title:, count: = nil, tint: = muted, help: = nil, startsCollapsed: = false,
          filterActive: = false) { trailing } content: { rows }
PaneCollapseStore(pane: "skills")            // @Observable; persists marvin.pane.<pane>.collapsedGroups
PaneListRow(rowID:, title:, titleIsIdentifier: = false, titleIsSentence: = false, leading: = .none, secondary: = nil,
            secondaryStyle: = .normal, trailingText: = nil, trailingSymbol: = nil, trailingTint: = muted,
            trailingHelp: = nil, selected: = false, busy: = false, items: = [], menuLabel: = nil,
            onSelect: = nil, showsDetail: = false) { detail }
PaneRowItem(id:, title:, systemImage: = nil, role: = .normal | .primary | .destructive,
            enabled: = true, help: = nil, menuOnly: = false, perform:)
PaneActionMenu(items:)                       // the same verbs, for a "…" and a context menu
PaneRowLeading: .none | .glyph(symbol, tint)
PaneRowSecondaryStyle: .normal | .placeholder | .warning | .error
.paneRow(selected:, hovering:)               // the shared rectangle, for rows that do not fit the anatomy

// Controls and inputs
PaneActionButton(title:, role: = .neutral, help: = nil, disabled: = false, action:)   // 11 pt label
PaneOverflowMenu(label:, emphasised: = true) { menu items }                            // the "…"
PaneFilterField(text:, prompt:)                                                        // under the header
PaneEnableToggle(isOn:, name:, help:, onToggle:)
.paneIconButton(size)

// The scrolling body, with the keyboard
PaneScrollList(rows: [(id, title)], selection: $id, focusRequest: = 0,
               onActivate:, onSpace:, onEscape:) { content }

// Skills and Plugins (2.14)
PaneLibrary(words:, model:, place: $place, groups:)

// Active filters (2.13)
PaneFilterChips(chips: [BacklogFilterChip], onRemove:, onClearAll:)

// States and notices
PaneEmptyView(state:, actionTitle:, action:)    PaneLoadingView(label:)    PaneNote(text:)
PaneNoticeStrip(notice:, actionTitle:, onAction:, onDismiss:)

// MARVINLogic: the decisions, tested
PaneTypeScale  PaneSpacing  PaneFilter.matches(_:in:)  PaneCollapseState  PaneRowActionPlan.plan
PaneBulkAction.title(_:count:)  PaneKeyNav.move  PaneTypeAhead  PracticeScoreBand
LibraryPlan  LibraryLayout  LibraryPlace  LibraryMark (2.14)
PaneEmptyState (.noProject .nothingYet .filtered .couldNotLoad .notARepo .noResults .awaitingInput)
PaneBandPlan.contentHeights(available:sections:) + PaneBandSection (2.12)
PaneSourceScan (the allowlist `migrating`; `fixedHeightViolations`)
```

### A pane in twenty lines

```swift
VStack(spacing: 0) {
    PaneHeader(title: "Things", symbol: "square.stack", count: things.count) {
        PaneActionButton(title: "Add…", role: .primary) { add() }
        PaneOverflowMenu(label: "More actions for things") { Button("Reload") { reload() } }
    }
    PaneFilterField(text: $filter, prompt: "Filter things")
    PaneScrollList(rows: visible, selection: $selection) {
        PaneGroup(store: groups, id: "open", title: "Open", count: open.count) {
            ForEach(open) { t in
                PaneListRow(rowID: t.id, title: t.name, leading: .glyph("circle"), secondary: t.summary,
                            items: [PaneRowItem(id: "done", title: "Done", role: .primary, perform: { done(t) })],
                            onSelect: { selection = t.id })
            }
        }
    }
}
```

## 4. The guard

`PaneSourceScan` (`MARVINLogic`), run by `MARVINTests` over `macos/MARVIN/`:

1. **No private chrome.** A pane file may not define a header, a row or a
   section-header view (`func`/`var`/`struct` named `…Row`, `…Header`, `row…`,
   `header…` that returns a view) unless its body builds from the kit
   (`PaneListRow`, `.paneRow`, `PaneHeader`, `PaneSectionHeader`, `PaneGroup`,
   `PaneFilterField`). A `skillRow(_:)` that returns a `PaneListRow` is fine; one
   that draws its own `HStack` fails the build.
2. **No text below 11 pt.** `.font(.system(size: N))` with N under 11, or `.caption`,
   `.caption2`, `.footnote`, fails, except for a glyph (an `Image` on the same or
   the two preceding lines, or a `// glyph` note).

3. **No fixed-height band** (`PaneSourceScan.fixedHeightViolations`, over every
   pane file, allowlisted or not, plus the Source Control, graph and left-pane
   container files). A literal `.frame(height: N)` of 100 pt or more fails unless
   a `// fixed: <why>` note is within three lines above, or it is a text editor.
   Use `PaneBandPlan` instead (§2.12).

A "pane file" is `Pane*.swift` (the kit: scanned for size only), `*Pane.swift`,
`*Panel.swift`, `*PaneView.swift`, `*PanelView.swift`, and a short named list. A
new `FooPane.swift` is scanned the day it appears.

`PaneSourceScan.migrating` is the allowlist: the files that are not on the kit
yet. **Entries leave; nothing joins it.** Files that left are asserted off the
list by name.

## 5. How a pane moves onto the standard

1. Replace the header with `PaneHeader` (one verb, one `PaneOverflowMenu`).
2. Replace each section with a `PaneGroup`; move the explaining paragraph into
   its `help:`.
3. Replace each row with `PaneListRow` and a list of `PaneRowItem`s (one
   `.primary`); a second or third line becomes its
   `detail`.
4. Replace empty, loading and error text with `PaneEmptyState`.
5. Put `PaneScrollList` around the rows and feed it the visible ids.
6. Take the file off `PaneSourceScan.migrating`; the two scans must pass.
7. Render it (`MARVIN_SNAPSHOT_VIEW`, see `SurfaceSnapshotPaneKit.swift`) with
   dozens of rows, empty, and error, at 260 and 420 pt, and read the PNGs.

## 6. Known gaps, on purpose

- Keyboard behaviour is tested as logic (`PaneKeyNav`, `PaneTypeAhead`), not in
  the running app. After a change, try arrows, Return, Space, Esc and type-ahead
  in a live Skills pane.
- Group disclosure persists in `UserDefaults` under `marvin.pane.<pane>.collapsedGroups`.
  Two windows share it; that is the intended behaviour, not a bug.
