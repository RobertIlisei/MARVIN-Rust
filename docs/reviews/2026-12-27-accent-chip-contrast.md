# Accent chip contrast, 2026-12-27

Found while the Skills and Plugins screens were redesigned. Open; not fixed there,
because it is a change to every pane.

`InlineActionChip` with the `.primary` role draws its label in the system accent
on a 15 % tint of the same accent. Measured in a rendered picture, dark theme,
blue accent: text `rgb(0, 111, 255)` on `rgb(25, 42, 63)`, **3.27:1**. WCAG 2.2
asks 4.5:1 for text of this size.

- Where: `macos/MARVIN/InlineActionChip.swift`, `ChipRole.primary`.
- Not affected: the `.filled` role of the same file (white on an accent darkened
  by `AccentFill`, 5.14:1), which the two redesigned screens use.
- Not measured: the light theme and the other accent colours.
- Possible fix: lighten the label on dark, as `AccentFill` darkens the fill, and
  hold it in a test for every system accent.
