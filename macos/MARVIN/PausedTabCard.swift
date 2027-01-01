// PausedTabCard: over the message box of a tab that stopped by itself (ADR-0130).
// Why it stopped, what is open, and Continue, which starts one turn as the
// person's own message would. The words are `PausedTab`'s, the same as in Sessions.

import MARVINLogic
import SwiftUI

@MainActor struct PausedTabCard: View {
    static let help = "Start one turn that goes on with the open work, as a message of yours would. The count of automatic turns starts again. Nothing that waits for your approval is approved."

    let paused: PausedTab
    let busy: Bool
    let failure: String?
    let onContinue: () -> Void
    let onDismiss: () -> Void

    var body: some View {
        // Words over the buttons, as in the plan banner: beside them a narrow
        // chat has no room for either.
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                Image(systemName: "pause.circle.fill")
                    .font(.system(size: 11))
                    .foregroundStyle(MarvinTheme.warning)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                    Text(paused.headline)
                        .font(MarvinFont.detail.weight(.semibold))
                        .fixedSize(horizontal: false, vertical: true)
                    if let detail = paused.detail {
                        Text(detail)
                            .font(MarvinFont.detail)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .lineLimit(3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .accessibilityElement(children: .combine)
                Spacer(minLength: 0)
            }
            if let failure {
                Label(failure, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: MarvinSpace.m) {
                Spacer(minLength: 0)
                Button("Dismiss", action: onDismiss)
                    .controlSize(.small)
                    .disabled(busy)
                    .help("Clear this note and leave the tab as it is.")
                Button(action: onContinue) {
                    Label(busy ? "Continuing…" : "Continue", systemImage: "arrow.right.circle.fill")
                        .font(MarvinFont.detail)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.small)
                .disabled(busy)
                .help(Self.help)
                .accessibilityHint(paused.headline)
            }
        }
        .padding(.horizontal, MarvinSpace.l)
        .padding(.vertical, MarvinSpace.s)
        .background(MarvinTheme.warning.opacity(0.06))
    }
}
