// AboutView — replaces SwiftUI's default About panel with one that
// shows live sidecar info pulled from HealthMonitor (auth mode,
// model, data dir).
//
// Mounted as a separate Window scene in MARVINApp.swift, opened via
// the App menu's About item (CommandGroup(replacing: .appInfo)).
// Settings, status, and other panels follow the same Window-scene +
// openWindow(id:) pattern.

import MARVINLogic
import SwiftUI

@MainActor struct AboutView: View {
    @Environment(HealthMonitor.self) private var health
    @Environment(MarvinBridge.self) private var bridge

    /// Pulled from the bundle's Info.plist so the About panel stays
    /// in sync with the actual installed build — no hardcoded
    /// version strings to drift.
    private var versionLine: String {
        let info = Bundle.main.infoDictionary ?? [:]
        let short = info["CFBundleShortVersionString"] as? String ?? "?"
        let build = info["CFBundleVersion"] as? String ?? "?"
        return "\(short) (\(build))"
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                header

                block("Engine") { engineBlock }

                // Hidden with no project open, so the panel stays short.
                if bridge.projectName != nil {
                    block("Project") { projectBlock }
                }

                // What this app picked; with nothing picked, the engine's
                // default above is the answer.
                if bridge.executorModel != nil || bridge.advisorModel != nil || bridge.personality != nil {
                    block("This app") { choicesBlock }
                }

                MarvinDivider()
                HStack(spacing: MarvinSpace.xl) {
                    Link("MARVIN on GitHub", destination: URL(string: MarvinRepository.page)!)
                    // Written by scripts/third-party-notices.py; a development build has none.
                    if let licences = Bundle.main.url(forResource: "third-party", withExtension: "txt", subdirectory: "licenses") {
                        Link("Third-party licenses", destination: licences)
                    }
                }
                .font(MarvinFont.label)
            }
            .padding(MarvinSpace.xxl)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(width: 460, height: 540)
        // Same theme as the main window.
        .preferredColorScheme(bridge.preferredColorScheme)
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 14) {
            if let appIcon = NSImage(named: "NSApplicationIcon") {
                Image(nsImage: appIcon)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: 64, height: 64)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
#if MARVIN_RUST
                Text("MARVIN Rust")
                    .font(MarvinFont.display.weight(.semibold))
#else
                Text("MARVIN")
                    .font(MarvinFont.display.weight(.semibold))
#endif
                Text("A pair-programming assistant for your Mac")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
                Text("Version \(versionLine)")
                    .font(MarvinFont.code)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .textSelection(.enabled)
            }
            Spacer()
        }
    }

    private func block<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinDivider()
            MarvinSectionLabel(title)
            content()
        }
    }

    private var choicesBlock: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            if let executor = bridge.executorModel {
                aboutRow("Executor", executor)
            }
            if let advisor = bridge.advisorModel {
                aboutRow("Advisor", advisor)
            }
            if let personality = bridge.personality {
                aboutRow("Personality", personality)
            }
        }
    }

    private var projectBlock: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            if let name = bridge.projectName {
                aboutRow("Name", name)
            }
            if let dir = bridge.projectWorkDir {
                aboutRow("Folder", (dir as NSString).abbreviatingWithTildeInPath)
            }
            if let branch = bridge.branch {
                let suffix = bridge.branchDirtyCount > 0
                    ? " (\(bridge.branchDirtyCount) uncommitted)"
                    : ""
                aboutRow("Branch", "\(branch)\(suffix)")
            }
        }
    }

    @ViewBuilder
    private var engineBlock: some View {
        switch health.state {
        case .connecting:
            HStack(spacing: MarvinSpace.m) {
                ProgressView().controlSize(.small)
                Text("Connecting to \(ServerConfig.baseURLString)…")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        case .online(let s):
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                aboutRow("Address", ServerConfig.baseURLString)
                aboutRow("Key", keyLabel(s.auth?.mode))
                // The DEFAULT model — what a turn would use if nothing were
                // picked. "This app" below is what this session runs. A bare
                // "model" next to a different executor read as a
                // contradiction (2026-08-30).
                aboutRow(
                    "Default model",
                    (s.model ?? "unknown") + (s.modelIsLive == false ? "  (built-in list)" : "")
                )
                aboutRow("Data", ((s.dataDir ?? "unknown") as NSString).abbreviatingWithTildeInPath)
                if let claude = ClaudeCode.inUse(version: s.claudeVersion, path: s.claudeBinary) {
                    aboutRow("Claude Code", claude)
                }
            }
        case .offline(let reason):
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                Label("Offline", systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.warning)
                Text(reason)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func keyLabel(_ mode: String?) -> String {
        switch mode {
        case "api-key": return "API key"
        case "host-credentials": return "Claude Code login"
        case "oauth": return "OAuth token"
        case "none": return "none"
        default: return mode ?? "unknown"
        }
    }

    private func aboutRow(_ k: String, _ v: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.l) {
            Text(k)
                .font(MarvinFont.label)
                .frame(width: 96, alignment: .leading)
                .foregroundStyle(MarvinTheme.textMuted)
            Text(v)
                .font(MarvinFont.code)
                .foregroundStyle(MarvinTheme.textPrimary)
                .textSelection(.enabled)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(v)
        }
        .accessibilityElement(children: .combine)
    }
}
