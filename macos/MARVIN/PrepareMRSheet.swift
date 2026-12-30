// PrepareMRSheet — pick the finished tab branches, squash them into one
// commit on an `mr/…` branch, push it, open the merge request.
//
// The alternative this replaces was watched on 2026-09-10: MARVIN, asked to
// integrate a day's tabs, merged them into a tab branch, pushed it and then
// sat at the metered-CI confirm for `glab mr create` until the user came
// back. Here the user is the one clicking, so the cost of opening a request
// is stated on the toggle instead of raised as a card mid-turn (ADR-0109).
//
// Open tabs are listed but cannot be ticked: their branch is decided at tab
// close (ADR-0107), never folded behind the tab.

import SwiftUI

@MainActor struct PrepareMRSheet: View {
    let worktrees: [WorktreeEntry]
    /// ADR-0111 — dry-run verdicts by slug; a conflict is shown on the row
    /// before anything is squashed, so the first conflict is not discovered
    /// at the third fold.
    var preview: [String: IntegrationPreviewRow] = [:]
    /// (slugs, name, message, push, openMergeRequest)
    let onPrepare: ([String], String, String, Bool, Bool) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var picked: Set<String> = []
    @State private var name: String = ""
    @State private var message: String = ""
    @State private var push = true
    @State private var openMergeRequest = true
    @State private var messageEdited = false

    /// Newest first, as the label promises.
    private var ready: [WorktreeEntry] { worktrees.filter(\.isReady).sorted { ($0.lastCommitAt ?? "") > ($1.lastCommitAt ?? "") } }
    private var open: [WorktreeEntry] { worktrees.filter(\.isSession) }
    private var chosen: [WorktreeEntry] { ready.filter { picked.contains($0.slug) } }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Prepare a merge request",
                symbol: "arrow.triangle.merge",
                message: "The ticked branches become one squash commit on a new mr/… branch. The tab branches are not changed."
            )
            branchList
            fields
            footer
                .padding(.top, MarvinSpace.xs)
        }
        .marvinSheet(width: 600)
        .onAppear {
            picked = Set(ready.map(\.slug))
            regenerateMessage()
        }
        .onChange(of: picked) { _, _ in if !messageEdited { regenerateMessage() } }
    }

    private var branchList: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Branches, newest first")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(ready) { w in
                        let p = preview[w.slug]
                        Toggle(isOn: Binding(
                            get: { picked.contains(w.slug) },
                            set: { on in if on { picked.insert(w.slug) } else { picked.remove(w.slug) } }
                        )) {
                            VStack(alignment: .leading, spacing: 2) {
                                HStack(spacing: 6) {
                                    row(w, note: w.diffBadge.map { "\(w.summary) · \($0)" } ?? w.summary)
                                    if let p {
                                        MarvinBadge(text: p.verdictLabel, tint: p.isConflict ? MarvinTheme.warning : GitDecorationColor.added)
                                            .help(p.isConflict ? "Would conflict with the current branch in: \(p.conflicts.joined(separator: ", ")). Sync the tab first (Sessions pane)." : "Applies cleanly on the current branch.")
                                    }
                                }
                                if let note = p?.mergeNote ?? w.mergeNote {
                                    Text(note)
                                        .font(MarvinFont.detail)
                                        .foregroundStyle(MarvinTheme.textMuted)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .padding(.horizontal, 6)
                                }
                            }
                        }
                        .toggleStyle(.checkbox)
                    }
                    ForEach(open) { w in
                        Toggle(isOn: .constant(false)) {
                            row(w, note: "open tab — close it (keeping the branch) to include it")
                        }
                        .toggleStyle(.checkbox)
                        .disabled(true)
                    }
                }
                .padding(.vertical, 2)
            }
            // As tall as the list, up to about five rows, then it scrolls.
            .frame(height: min(max(CGFloat(ready.count + open.count) * 36 + 8, 44), 180))
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
            )
        }
    }

    private func row(_ w: WorktreeEntry, note: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(w.task)
                .font(MarvinFont.label)
                .lineLimit(1)
                .truncationMode(.tail)
            Text("\(w.branch) · \(note)")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text("Branch")
                    .font(MarvinFont.detail.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .frame(width: 56, alignment: .trailing)
                TextField("mr/<today>-<name>", text: $name)
                    .textFieldStyle(.roundedBorder)
                    .font(MarvinFont.code)
            }
            HStack(alignment: .top, spacing: 8) {
                Text("Message")
                    .font(MarvinFont.detail.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .frame(width: 56, alignment: .trailing)
                TextEditor(text: Binding(
                    get: { message },
                    set: { message = $0; messageEdited = true }
                ))
                .font(MarvinFont.code)
                .hidesIdleScroller()
                .frame(height: 100)
                .overlay(
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                        .stroke(MarvinTheme.controlBorder, lineWidth: 1)
                )
            }
            Text("The squash commit runs the project's commit hooks in a temporary checkout prepared like a tab's — a compile-and-test band can take minutes.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            Toggle("Push the branch to the project's remote", isOn: $push)
                .font(MarvinFont.label)
            Toggle("Open a merge request from the push", isOn: $openMergeRequest)
                .font(MarvinFont.label)
                .disabled(!push)
            Text(openMergeRequest && push
                 ? "Opening a merge request starts the project's pipeline — one run for everything ticked, instead of one per branch."
                 : "Nothing leaves this machine. Push later from Source Control, or from a terminal.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var footer: some View {
        MarvinSheetFooter {
            Text(chosen.isEmpty
                 ? "Nothing ticked."
                 : "\(chosen.count) branch\(chosen.count == 1 ? "" : "es"), \(chosen.reduce(0) { $0 + $1.commits }) commits, \(chosen.reduce(0) { $0 + $1.filesChanged }) files → 1 commit")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
        } actions: {
            Button("Cancel") { dismiss() }
                .keyboardShortcut(.cancelAction)
            ConsentButton(push ? (openMergeRequest ? "Squash, Push & Open MR" : "Squash & Push") : "Squash", for: "squash") {
                onPrepare(chosen.map(\.slug), name, message, push, push && openMergeRequest)
                dismiss()
            }
            .keyboardShortcut(.defaultAction)
            .disabled(chosen.isEmpty)
        }
    }

    /// The same shape the sidecar generates when the message is empty, so the
    /// user sees what will be committed and can edit it before it is.
    private func regenerateMessage() {
        let rows = chosen.sorted { ($0.lastCommitAt ?? "") < ($1.lastCommitAt ?? "") }
        guard !rows.isEmpty else { message = ""; return }
        let subject = rows.count == 1
            ? "chore: integrate \(rows[0].task.prefix(50))"
            : "chore: integrate \(rows.count) branches"
        let body = rows.map { w in
            "- \(w.branch): \(w.task) (\(w.commits) commit\(w.commits == 1 ? "" : "s"), \(w.filesChanged) file\(w.filesChanged == 1 ? "" : "s"))"
        }.joined(separator: "\n")
        message = "\(subject.prefix(72))\n\n\(body)\n"
    }
}
