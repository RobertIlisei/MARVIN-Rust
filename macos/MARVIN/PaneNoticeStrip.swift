// PaneNoticeStrip — the outcome of an action, with its kind visible
// (ADR-0114). Promoted from `SourceControlView.worktreeNoticeRow`, which was
// the only place in the app that got this right.
//
// What it replaces, in three panes: one tinted strip with one icon carrying
// both "Installed X" and "Install failed: HTTP 500", auto-dismissed after
// three seconds. The failure was the message that mattered and the one
// guaranteed to vanish unread. `PaneNotice.dismissal` now decides by kind, so
// a warning or an error waits to be dismissed.
//
// The detail is deliberately NOT selectable: ADR-0062 — `.textSelection` in a
// ScrollView-rooted left-pane view oscillates AppKit's layout-pass counter and
// crashes the app. Copy belongs on a context menu, never on the strip.
//
// Transitions on opacity only. A height transition inside a mounted,
// zero-framed pane slot re-lays out the whole pane.

import MARVINLogic
import SwiftUI

@MainActor struct PaneNoticeStrip: View {
    let notice: PaneNotice
    /// nil: all of it, when the button beside it needs a yes to what it says.
    var detailLines: Int? = 3
    /// The one thing this outcome offers to do about itself — "Retry" after a
    /// failure, "Undo" after something reversible. One verb, never a row.
    var actionTitle: String = "Retry"
    var onAction: (() -> Void)? = nil
    /// A page that says more, under the text.
    var link: (title: String, page: URL)? = nil
    /// nil → no ✕: a notice that goes by itself (the Supervisor tab's paused
    /// notice leaves on resume) must not offer a dismiss that does nothing.
    var onDismiss: (() -> Void)? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Image(systemName: notice.kind.symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(notice.kind.tint)
                .frame(width: 14)
            if let onAction {
                // Beside the text while the text keeps a readable column, else
                // under it: at 260 pt the button used to squeeze it.
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        message.frame(minWidth: 0, idealWidth: Self.readableWidth, maxWidth: .infinity, alignment: .leading)
                        PaneActionButton(title: actionTitle, action: onAction)
                    }
                    VStack(alignment: .leading, spacing: MarvinSpace.s) {
                        message
                        PaneActionButton(title: actionTitle, action: onAction)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } else {
                message.frame(maxWidth: .infinity, alignment: .leading)
            }
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: 9, weight: .semibold))
                        .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(MarvinTheme.textMuted)
                .help("Dismiss")
                .accessibilityLabel("Dismiss")
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, onDismiss == nil ? 6 : 3)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                .fill(notice.kind.tint.opacity(notice.kind == .info ? 0 : 0.08))
        )
        .padding(.horizontal, 10)
        .padding(.top, 4)
        .transition(.opacity)
    }

    /// The narrowest the text column may get beside a button.
    private static let readableWidth: CGFloat = 180

    private var message: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(notice.headline)
                .font(PaneFont.secondary)
                .foregroundStyle(notice.kind == .error ? MarvinTheme.textPrimary : MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if let detail = notice.detail {
                // Prose: a server's sentence or an explanation, not code.
                Text(detail)
                    .font(PaneFont.secondary)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(detailLines)
                    .fixedSize(horizontal: false, vertical: true)
                    .help(detail)
            }
            if let link {
                Link(link.title, destination: link.page)
                    .font(PaneFont.secondary)
            }
        }
    }
}
