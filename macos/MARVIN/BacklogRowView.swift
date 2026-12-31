// BacklogRowView — one row of the Project Backlog list, on the pane standard:
// a title line, ONE secondary line, a trailing state, at most one visible
// action, everything else in a menu.
//
// What the row says is `MARVINLogic.BacklogRowText`; which action is the
// visible one is `BacklogRowActions`. This draws the result and holds no
// rules. Hover is the row's own @State, so a pointer moving over the list
// re-renders one row, never the list.

import MARVINLogic
import SwiftUI

extension BacklogItem {
    var severityGlyph: String {
        switch severity {
        case "high": return "exclamationmark.2"
        case "low": return "arrow.down"
        default: return "equal"
        }
    }

    var severityTint: Color {
        switch severity {
        case "high": return MarvinTheme.danger
        case "low": return MarvinTheme.textMuted
        default: return MarvinTheme.warning
        }
    }
}

@MainActor struct BacklogRowView: View {
    let item: BacklogItem
    let now: Date
    let findings: [BacklogFinding]
    let selected: Bool
    /// One column: a click on the item shows its detail. Side by side the list
    /// selects it.
    var onOpen: (() -> Void)?
    let onAction: (BacklogAction) -> Void

    @State private var hovering = false
    /// `.increased` on the list's accent-filled selection, where the fixed
    /// colours would be dark on blue (audit finding 19).
    @Environment(\.backgroundProminence) private var prominence

    private func ink(_ color: Color) -> AnyShapeStyle {
        prominence == .increased ? AnyShapeStyle(.primary) : AnyShapeStyle(color)
    }

    /// All of the row but its buttons, up to the row's edges.
    private var content: some View {
        HStack(alignment: .center, spacing: 8) {
            // Severity is a shape and a word on the second line — never colour alone.
            Image(systemName: item.severityGlyph)
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(ink(item.severityTint))
                .frame(width: 14)
                .help("Severity: \(BacklogBrowse.severityTitle(item.severity))")
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(item.title)
                    .font(MarvinFont.label.weight(.medium))
                    .strikethrough(resolved, color: .secondary)
                    .foregroundStyle(ink(resolved ? MarvinTheme.textMuted : MarvinTheme.textPrimary))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text(BacklogRowText.secondary(item, now: now))
                    .font(MarvinFont.detail)
                    .foregroundStyle(ink(MarvinTheme.textMuted))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .help(item.title)
            if item.isBlocked {
                Image(systemName: "hourglass")
                    .font(.system(size: 10))
                    .foregroundStyle(ink(MarvinTheme.plan))
                    .help(item.blockedOn.flatMap { $0.isEmpty ? nil : "Waiting on: \($0)" } ?? "Blocked")
                    .accessibilityLabel("Blocked")
            }
            if !findings.isEmpty {
                Image(systemName: "exclamationmark.triangle.fill")
                    .font(.system(size: 10))
                    .foregroundStyle(ink(MarvinTheme.warning))
                    .help(findings.map { "\($0.badge): \($0.detail)" }.joined(separator: "\n"))
                    .accessibilityLabel("Flagged by the review: \(findings.map(\.badge).joined(separator: ", "))")
            }
        }
        .padding(.vertical, 3)
        .contentShape(Rectangle())
    }

    private var resolved: Bool { item.status == "done" || item.status == "dismissed" }

    var body: some View {
        let actions = BacklogRowActions.forStatus(item.status)
        HStack(alignment: .center, spacing: 8) {
            if let onOpen {
                // Not a tap gesture: until the list has the focus it loses a quick click.
                Button(action: onOpen) { content }
                    .buttonStyle(.plain)
                    .accessibilityAction(named: "Show details", onOpen)
            } else {
                content.accessibilityElement(children: .combine)
            }
            if !actions.menu.isEmpty {
                Menu {
                    ForEach(actions.menu, id: \.self) { a in
                        Button(a.title, role: a.isDestructive ? .destructive : nil) { onAction(a) }
                    }
                } label: {
                    Image(systemName: "ellipsis")
                        .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                        .contentShape(Rectangle())
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
                .opacity(hovering || selected ? 1 : 0)
                .help("More actions")
                .accessibilityLabel("More actions for \(item.title)")
            }
            if let primary = actions.primary {
                Button(primary.chipTitle) { onAction(primary) }
                    .rowChip(primary == .keep ? .primary : .neutral)
                    .help(primary.title)
                    .accessibilityLabel("\(primary.title): \(item.title)")
            }
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .contextMenu {
            if let primary = actions.primary {
                Button(primary.title) { onAction(primary) }
            }
            ForEach(actions.menu, id: \.self) { a in
                Button(a.title, role: a.isDestructive ? .destructive : nil) { onAction(a) }
            }
        }
    }
}
