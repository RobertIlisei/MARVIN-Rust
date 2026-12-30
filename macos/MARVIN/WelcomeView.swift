// WelcomeView — startup / no-project landing screen.
//
// Shown in place of the 3-pane IDE layout whenever no project is
// active (bridge.projectWorkDir == nil). Mirrors the "Welcome to …"
// screens in Xcode, VS Code, and Cursor — a centred pane with the
// product identity, a primary action, and a recent-projects list.
//
// The two-column layout (logo | actions) kicks in on wide windows;
// narrow windows (< 560 pt) collapse to a single vertical column.

import MARVINLogic
import SwiftUI

@MainActor struct WelcomeView: View {
    @Environment(MarvinBridge.self) private var bridge

    private var projects: [BridgeProject] { bridge.projects }
    /// Given for a snapshot only.
    var shownProblem: String?
    private var problem: String? { shownProblem ?? ProjectsService.shared.problem }

    var body: some View {
        HStack(spacing: 0) {
            // Left: identity panel
            identityPanel
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(MarvinTheme.background)

            MarvinDivider()

            // Right: actions + recent projects
            actionsPanel
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(MarvinTheme.panel)
        }
        .frame(minWidth: 560, minHeight: 360)
        .onDrop(of: [.fileURL], isTargeted: nil) { providers in
            for provider in providers {
                _ = provider.loadObject(ofClass: URL.self) { url, _ in
                    guard let url, url.hasDirectoryPath else { return }
                    Task { @MainActor in
                        try? await ProjectsService.shared.addProject(workDir: url.path)
                    }
                }
            }
            return true
        }
    }

    // MARK: - Identity panel

    private var identityPanel: some View {
        VStack(spacing: 16) {
            Spacer()
            Image(systemName: "brain.head.profile")
                .font(.system(size: 64, weight: .ultraLight))
                .foregroundStyle(MarvinTheme.textMuted)
                .symbolRenderingMode(.hierarchical)

            VStack(spacing: 4) {
                Text("MARVIN")
                    .font(.system(size: 36, weight: .bold, design: .monospaced))
                    .tracking(4)
                Text("Moderately Advanced Robotic\nVirtual Intelligence Network")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .multilineTextAlignment(.center)
            }
            Spacer()
        }
        .padding(32)
    }

    // MARK: - Actions panel

    private var actionsPanel: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 12) {
                Text(projects.isEmpty && problem == nil ? "Get started" : "Recent projects")
                    .font(MarvinFont.title.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                    .padding(.bottom, 4)

                if let problem {
                    PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "Your projects cannot be shown", detail: problem), detailLines: nil,
                                    actionTitle: "Try Again", onAction: { Task { await ProjectsService.shared.reload() } })
                        .padding(.horizontal, -10)
                }
                if projects.isEmpty {
                    if problem == nil { emptyPrompt }
                } else {
                    recentProjectsList
                }
            }
            .padding(32)

            MarvinDivider()

            openButton
                .padding(20)
        }
    }

    // MARK: - Subcomponents

    private var emptyPrompt: some View {
        Text("Open the folder you want to work on. MARVIN reads and edits inside it, and keeps its notes there.")
            .font(MarvinFont.body)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var recentProjectsList: some View {
        ScrollView {
            LazyVStack(spacing: 4) {
                ForEach(projects) { project in
                    Button {
                        Task {
                            try? await ProjectsService.shared.setActive(id: project.id)
                        }
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "folder.fill")
                                .foregroundStyle(MarvinTheme.info)
                                .frame(width: 20)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(project.name)
                                    .fontWeight(.medium)
                                    .lineLimit(1)
                                Text((project.workDir as NSString).abbreviatingWithTildeInPath)
                                    .font(MarvinFont.detail)
                                    .foregroundStyle(MarvinTheme.textMuted)
                                    .lineLimit(1)
                                    .truncationMode(.middle)
                            }
                            Spacer()
                            Image(systemName: "chevron.right")
                                .font(MarvinFont.detail)
                                .foregroundStyle(MarvinTheme.textMuted)
                        }
                        .contentShape(Rectangle())
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .background(MarvinTheme.elevated)
                        .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
                    }
                    .buttonStyle(.plain)
                    .help(project.workDir)
                }
            }
        }
        .frame(maxHeight: 320)
    }

    private var openButton: some View {
        HStack {
            Button {
                openProjectWithPanel()
            } label: {
                Label("Open Project…", systemImage: "folder.badge.plus")
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)

            Spacer()

            Text("or drag a folder here")
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.textMuted)
        }
    }
}
