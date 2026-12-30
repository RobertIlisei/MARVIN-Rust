// InlineActionChip — the one way an action reads as an action in MARVIN's
// left-pane sections (Source Control ▸ Worktrees, Sessions).
//
// The bug this fixes, in the user's words (2026-09-11): *"nobody knows the
// Prepare MR, Merge All, Reclaim are buttons, they look like normal text."*
// They were `Button(...).buttonStyle(.plain)` with a tinted label — which
// strips every cue macOS uses for a control: no fill, no border, no press
// state, no hover. Worse, both panes are full of tinted *status* text
// (`+880 −13`, `clean`, `6 ready`), so a tinted word carried no information
// about whether it could be clicked.
//
// Apple's design principles, applied:
//
//   - **Familiarity.** A control looks like the platform's controls. A filled
//     capsule with a label is what a small inline action looks like on macOS,
//     and it is already this app's own vocabulary — the commit box's
//     *Generate* button and the branch pill were built this way. Nothing new
//     is invented here; the vocabulary is made consistent.
//   - **Response.** Feedback is on pointer DOWN, not on release: the chip
//     deepens and settles to 0.97 the instant it is pressed. A control that
//     waits for the click to complete before acknowledging it feels dead.
//   - **Behaviour over animation.** The press uses a critically damped spring
//     (`snappy`, no overshoot): a button is not a thrown object, so it must
//     not bounce. Hover crossfades on the same timing.
//   - **Flexibility.** This is a precise-pointer platform, so hover is a real
//     affordance and is used: the chip lifts before it is clicked.
//   - **Simplicity / hierarchy.** Three roles, no more. One accent-filled
//     chip per group is the primary action; everything else is neutral or
//     carries the colour of its own outcome.
//   - **Reduced motion.** The scale is dropped under
//     `accessibilityReduceMotion`; the colour change stays, because it is
//     comprehension, not decoration.

import AppKit
import MARVINLogic
import SwiftUI

enum ChipRole {
    /// The one action a section is FOR. Accent-filled; at most one per group.
    case primary
    /// The one main button of a screen that shows a single thing (a library's
    /// detail): white on the accent, darkened until it reads at 4.5:1.
    case filled
    /// A real action that is not the headline one.
    case neutral
    /// An action that carries the colour of its own outcome — green to merge,
    /// orange to sync, red to discard.
    case tinted(Color)
}

struct InlineChipStyle: ButtonStyle {
    let role: ChipRole
    /// Row actions are smaller than section actions; both are chips.
    var compact: Bool = false

    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        let pressed = configuration.isPressed
        return configuration.label
            .font(MarvinFont.detail.weight(.medium))
            // Squeezed below its own width, a Text wraps at every character
            // and a chip becomes a vertical strip of letters — which is what
            // the panes did at narrow widths (2026-09-11). A chip keeps its
            // intrinsic width and lets its ROW clip it instead.
            .lineLimit(1)
            .fixedSize(horizontal: true, vertical: false)
            .foregroundStyle(foreground)
            .padding(.horizontal, compact ? 7 : 8)
            .padding(.vertical, compact ? 3 : 4)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous)
                    .fill(fill(pressed: pressed))
            )
            .overlay(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous)
                    .strokeBorder(stroke, lineWidth: 0.5)
            )
            // Scale is the press cue that reads at any size; it settles with
            // no overshoot, because a button is not thrown.
            .scaleEffect(pressed && !reduceMotion ? 0.97 : 1)
            .opacity(isEnabled ? 1 : MarvinTheme.disabledOpacity)
            .contentShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous))
            .onHover { hovering = $0 && isEnabled }
            .animation(.snappy(duration: 0.16, extraBounce: 0), value: pressed)
            .animation(.snappy(duration: 0.16, extraBounce: 0), value: hovering)
    }

    private var tint: Color {
        switch role {
        case .primary, .filled: return .accentColor
        case .neutral: return MarvinTheme.textPrimary
        case .tinted(let c): return c
        }
    }

    private var foreground: Color {
        switch role {
        case .primary, .tinted: return MarvinTheme.onWash(tint)
        case .filled: return .white
        case .neutral: return isEnabled ? MarvinTheme.textPrimary : MarvinTheme.textMuted
        }
    }

    /// Pressed is deeper than hovered is deeper than at rest — the same order
    /// the pointer travels, so the chip always reads as ahead of the click.
    private func fill(pressed: Bool) -> Color {
        switch role {
        case .neutral:
            if pressed { return MarvinTheme.rowSelected }
            return hovering ? MarvinTheme.rowHover : MarvinTheme.elevated
        case .filled:
            // Darker only: anything lighter would take the text below its ratio.
            return Self.accentFill(darker: pressed ? 0.24 : hovering ? 0.12 : 0)
        case .primary, .tinted:
            if pressed { return tint.opacity(AccentFill.washPressed) }
            return tint.opacity(hovering ? AccentFill.washHovered : AccentFill.washAtRest)
        }
    }

    private var stroke: Color {
        switch role {
        // The hairline (1.25:1) was the only cue that a neutral chip is a
        // button, so it gets its own stroke at 3:1 against the chrome, and the
        // secondary text colour under Increase Contrast (audit L15).
        case .neutral:
            return contrast == .increased ? MarvinTheme.textMuted : MarvinTheme.controlBorder
        case .filled: return .clear
        case .primary, .tinted: return tint.opacity(hovering ? 0.45 : 0.28)
        }
    }

    /// Made on each draw, not stored: the accent can change while the app runs.
    private static func accentFill(darker: Double) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            var accent = NSColor.controlAccentColor
            appearance.performAsCurrentDrawingAppearance {
                accent = NSColor.controlAccentColor.usingColorSpace(.sRGB) ?? accent
            }
            guard accent.colorSpace.colorSpaceModel == .rgb else { return accent }
            let c = AccentFill.forWhiteText(red: accent.redComponent, green: accent.greenComponent, blue: accent.blueComponent)
            return NSColor(srgbRed: c.red * (1 - darker), green: c.green * (1 - darker), blue: c.blue * (1 - darker), alpha: 1)
        })
    }
}

@MainActor extension View {
    /// A section action: `Merge all`, `Prepare MR…`.
    func chip(_ role: ChipRole) -> some View {
        buttonStyle(InlineChipStyle(role: role))
    }

    /// A row action: `Merge`, `Sync`, `Answer`.
    func rowChip(_ role: ChipRole) -> some View {
        buttonStyle(InlineChipStyle(role: role, compact: true))
    }
}
