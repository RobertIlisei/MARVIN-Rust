// FileHistoryPopover — M6. Shows `git log --follow` for the active
// file. Opened from the FileViewerView header's history button.
// Each row: short SHA, commit message, author, relative date.
// Click copies the full SHA to the clipboard.

import SwiftUI

@MainActor struct FileHistoryPopover: View {
    let commits: [GitCommit]
    let isLoading: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("File History")
                .font(MarvinFont.headline)
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 8)

            MarvinDivider()

            if isLoading {
                ProgressView("Loading…")
                    .padding(16)
                    .frame(maxWidth: .infinity)
            } else if commits.isEmpty {
                Text("No commits found for this file.")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .padding(16)
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(commits) { commit in
                            commitRow(commit)
                            MarvinDivider()
                        }
                    }
                }
                .frame(maxHeight: 340)
            }
        }
        .frame(width: 380)
    }

    private func commitRow(_ c: GitCommit) -> some View {
        Button {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(c.sha, forType: .string)
        } label: {
            HStack(alignment: .top, spacing: 10) {
                // SHA badge
                Text(c.id)
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .padding(.horizontal, 5)
                    .padding(.vertical, 2)
                    .background(MarvinTheme.elevated)
                    .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip))
                    // A short SHA is seven characters; a fixed column broke it
                    // over two lines.
                    .fixedSize()

                VStack(alignment: .leading, spacing: 3) {
                    Text(c.message)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textPrimary)
                        .lineLimit(2)
                    HStack(spacing: 4) {
                        Image(systemName: "person.circle")
                            .font(MarvinFont.detail)
                        Text(c.author)
                            .font(MarvinFont.detail)
                        Spacer()
                        Text(c.date)
                            .font(MarvinFont.detail)
                    }
                    .foregroundStyle(MarvinTheme.textMuted)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Committed \(c.dateISO). Click to copy the full SHA.")
        .accessibilityHint("Copies the full commit hash")
    }
}
