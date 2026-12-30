// LaneSheet — edit the repo-relative paths a shared tab owns (ADR-0107
// lanes). A sheet, not a popover: a text area with a Save button is a form,
// and forms live in sheets (ADR-0112).

import SwiftUI

@MainActor struct LaneSheet: View {
    let initial: [String]
    let onSave: ([String]) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var text: String = ""

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Lane — paths this tab owns",
                message: "One repo-relative path per line. Edits outside the lane and HEAD-moving git commands ask first, in every permission mode.")
            TextEditor(text: $text)
                .font(MarvinFont.code)
                .hidesIdleScroller()
                .frame(minHeight: 120)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).stroke(MarvinTheme.border, lineWidth: 1))
            MarvinSheetFooter {
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") {
                    onSave(text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty })
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent)
            }
        }
        .marvinSheet(width: 460)
        .onAppear { text = initial.joined(separator: "\n") }
    }
}
