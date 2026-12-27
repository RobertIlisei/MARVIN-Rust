// GitConfirmSheet — Phase 3g. Native equivalent of the web
// guarded-mutation confirm dialog (sidecar/src/components/source-
// control/git-confirm-prompt.tsx). Shown when /api/git/<op> returns
// a 409 needs-confirm response — the user OKs, we mint a token via
// /api/git/confirm, and re-issue the original mutation with the
// X-Marvin-Confirmed header.
//
// Visual style mirrors the Phase 2e tool ConfirmSheet: shield icon,
// reason banner, severity-tinted action button, default keyboard
// shortcuts (⏎ confirm, esc cancel). The shape is intentionally
// similar so a user who's seen the tool-confirm sheet recognizes
// the SCM one without re-learning.

import MARVINLogic
import SwiftUI

/// Severity drives the action-button colour and the icon. The web
/// route returns "warn" or "danger" today; "info" is reserved for
/// future ops where the gate fires for advisory reasons.
private enum GitConfirmSeverity: String {
    case info
    case warn
    case danger

    init(_ raw: String?) {
        switch raw {
        case "danger": self = .danger
        case "info": self = .info
        default: self = .warn
        }
    }

    var tint: Color {
        switch self {
        case .info: return MarvinTheme.info
        case .warn: return MarvinTheme.warning
        case .danger: return MarvinTheme.danger
        }
    }

    var icon: String {
        switch self {
        case .info: return "info.circle.fill"
        case .warn: return "exclamationmark.triangle.fill"
        case .danger: return "octagon.fill"
        }
    }

    /// Wording for the primary action button. Matches the web
    /// dialog's "Discard changes" / "Force push" cadence — calls out
    /// what's about to happen, not just "OK".
    func actionLabel(for actionVerb: String) -> String {
        switch self {
        case .info: return actionVerb
        case .warn: return actionVerb
        case .danger: return actionVerb
        }
    }
}

@MainActor struct GitConfirmSheet: View {
    /// Action verb the button will display ("Discard", "Amend",
    /// "Force-push" etc.) — caller-provided so each action site
    /// can describe itself precisely.
    let actionVerb: String
    /// Concise human-facing reason from the policy ("overwrites
    /// uncommitted edits in N files", etc.).
    let reason: String
    let severity: String
    /// Optional list of paths affected — when non-empty, rendered
    /// as a scrollable monospace block. Phase 3g only passes paths
    /// for stage / unstage / discard; commit-amend skips it.
    let paths: [String]
    /// The tree the act lands in, and the pane's own wording of it, when known.
    var context: GitConfirmContext? = nil

    let onConfirm: () -> Void
    let onCancel: () -> Void

    private var sev: GitConfirmSeverity { GitConfirmSeverity(severity) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: title, symbol: sev.icon, tint: sev.tint, message: explanation)
            reasonBlock
            if !paths.isEmpty { pathsBlock }
            footer
                .padding(.top, MarvinSpace.xs)
        }
        // Sized by what it says: a fixed minimum height left half the sheet
        // empty under a one-line reason.
        .marvinSheet(width: 520)
    }

    private var title: String {
        context?.text?.title ?? "Confirm \(actionVerb.lowercased())"
    }

    /// Why the sheet is up, and in which tree when the title does not say it.
    private var explanation: String {
        guard let context, context.text == nil else { return "Git needs your OK before this runs." }
        return "Git needs your OK before this runs \(context.target)."
    }

    private var reasonBlock: some View {
        Text(context?.text.map { "\(reason)\n\n\($0.message)" } ?? reason)
            .font(MarvinFont.body)
            .foregroundStyle(MarvinTheme.textPrimary)
            .fixedSize(horizontal: false, vertical: true)
            .padding(MarvinSpace.l)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(sev.tint.opacity(0.08))
                    .overlay(
                        RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                            .stroke(sev.tint.opacity(0.25), lineWidth: 1)
                    )
            )
    }

    private var pathsBlock: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Text("Paths (\(paths.count))")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                VStack(alignment: .leading, spacing: 1) {
                    ForEach(paths, id: \.self) { p in
                        Text(p)
                            .font(MarvinFont.code)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(MarvinSpace.m)
            }
            // As tall as the list, up to about six rows, then it scrolls.
            .frame(height: min(CGFloat(paths.count) * 17 + 16, 120))
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
                    .overlay(
                        RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                            .stroke(MarvinTheme.border, lineWidth: 1)
                    )
            )
        }
    }

    private var footer: some View {
        // Return on a `danger` sheet (discard, force-push) must not be the
        // destructive action: macOS makes Cancel the default there (W2). Esc
        // still cancels, through a button no one sees.
        let cancelIsDefault = GitConfirmPolicy.defaultButton(severity: severity) == .cancel
        return MarvinSheetFooter {
            if cancelIsDefault {
                Button("Cancel") { onCancel() }
                    .keyboardShortcut(.defaultAction)
                    // Esc, via a button that takes no layout space (a sibling
                    // would add stack spacing and shift the real buttons).
                    .background(
                        Button("") { onCancel() }
                            .keyboardShortcut(.cancelAction)
                            .opacity(0)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                    )
                Button(context?.text?.confirmLabel ?? sev.actionLabel(for: actionVerb)) { onConfirm() }
                    .tint(MarvinTheme.danger)
            } else {
                Button("Cancel") { onCancel() }
                    .keyboardShortcut(.cancelAction)
                Button(context?.text?.confirmLabel ?? sev.actionLabel(for: actionVerb)) { onConfirm() }
                    .keyboardShortcut(.defaultAction)
            }
        }
    }
}
