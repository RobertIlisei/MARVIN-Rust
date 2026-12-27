// StartupViews — what the window shows before a project is in use: connecting,
// offline, and the editor column with no file open. Moved out of
// ContentView.swift (no behaviour change) so each can be rendered offscreen
// (SurfaceSnapshotOverhaul.swift) and owned on its own.

import AppKit
import MARVINLogic
import SwiftUI

/// Waiting for the engine. F-03 — a screen that counts, so 2 seconds and
/// 2 minutes do not look alike.
@MainActor struct StartupConnectingView: View {
    let since: Date
    let tabCount: Int?
    let onShowLog: () -> Void
    let onRetry: () -> Void

    var body: some View {
        TimelineView(.periodic(from: since, by: 1)) { context in
            let text = StartupScreenText.connecting(
                elapsed: context.date.timeIntervalSince(since),
                tabCount: tabCount
            )
            VStack(spacing: MarvinSpace.l) {
                ProgressView()
                    .controlSize(.large)
                Text(text.headline)
                    .font(MarvinFont.headline)
                if let detail = text.detail {
                    Text(detail)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: 420)
                }
                if text.offersLog {
                    HStack(spacing: MarvinSpace.m) {
                        Button("Show Log", action: onShowLog)
                        Button("Retry", action: onRetry)
                            .buttonStyle(.borderedProminent)
                    }
                }
            }
            .padding(MarvinSpace.xxl)
        }
    }
}

/// The engine is not answering. One prominent button, then the reason, then
/// the details for when it keeps failing.
@MainActor struct StartupOfflineView: View {
    let text: StartupScreenText.Offline
    let reason: String
    /// A repo clone with `bin/marvin` exists (developer path only).
    let canStartSidecar: Bool
    let onRestartEngine: () -> Void
    let onShowLog: () -> Void
    let onStartSidecar: () -> Void
    let onRetry: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            Image(systemName: "bolt.horizontal.circle")
                .font(.system(size: MarvinIcon.hero, weight: .light))
                .foregroundStyle(MarvinTheme.warning)
                .accessibilityHidden(true)
            Text(text.headline)
                .font(MarvinFont.display.weight(.semibold))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(text.explanation)
                .font(MarvinFont.body)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if let status = text.engineStatus {
                Text(status)
                    .font(MarvinFont.body.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if text.showsDeveloperCommand {
                CodeBlock(text: text.developerCommand)
                Text("Run it from the MARVIN repository folder. The app talks to port \(String(ServerConfig.port)).")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            actions
                .controlSize(.large)
                .padding(.vertical, MarvinSpace.s)
            MarvinDivider()
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                Text(reason)
                ForEach(text.steps, id: \.self) { Text($0) }
            }
            .font(MarvinFont.label)
            .foregroundStyle(MarvinTheme.textMuted)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(28)
        .frame(maxWidth: 520, alignment: .leading)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// The first button is the next step: restart a stopped engine, start a
    /// missing one, else check again.
    private var actions: some View {
        HStack(spacing: MarvinSpace.m) {
            if text.offersRestart {
                Button("Restart Engine", action: onRestartEngine)
                    .buttonStyle(.borderedProminent)
                retry
            } else if text.showsDeveloperCommand && canStartSidecar {
                Button("Start Engine", action: onStartSidecar)
                    .buttonStyle(.borderedProminent)
                    .help("Runs bin/marvin start in the background")
                retry
            } else {
                retry.buttonStyle(.borderedProminent)
            }
            Button("Show Log", action: onShowLog)
            if text.showsDeveloperCommand {
                Button("Open Terminal", action: openTerminal)
            }
        }
    }

    private var retry: some View {
        Button("Retry", action: onRetry)
            .keyboardShortcut("r", modifiers: [.command])
    }

    /// Open Terminal.app — pure NSWorkspace, no shell spawn.
    /// Always available, no permission concerns.
    private func openTerminal() {
        let url = URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app")
        NSWorkspace.shared.open(url)
    }
}

/// The developer path: a repo clone's `bin/marvin start`.
enum SidecarDevLauncher {
    /// First MARVIN binary found in the conventional clone
    /// locations. `nil` if none — in that case the offline view
    /// hides the "Start Sidecar" button and the user falls back to
    /// "Open Terminal" + manual run. Phase 1d.16.
    static var binaryPath: String? {
#if MARVIN_RUST
        // `bin/marvin start` starts the normal MARVIN, on its port and data.
        return nil
#else
        let home = NSHomeDirectory()
        let candidates = [
            "\(home)/marvin/bin/marvin",
            "\(home)/code/marvin/bin/marvin",
            "\(home)/dev/marvin/bin/marvin",
            "\(home)/Documents/marvin/bin/marvin",
        ]
        return candidates.first { FileManager.default.isExecutableFile(atPath: $0) }
#endif
    }

    /// Spawn `bin/marvin start` from the MARVIN repo root via
    /// `/bin/zsh -l -c …`. The login shell (`-l`) picks up the
    /// user's `.zshrc` PATH so pnpm / node / claude etc. resolve —
    /// without that, GUI-spawned processes have a minimal PATH
    /// (`/usr/bin:/bin:/usr/sbin:/sbin`) and `bin/marvin` immediately
    /// fails its preflight checks. The script is designed to fork
    /// the dev server and exit, so we don't have to keep the
    /// Process alive past launch.
    static func start() {
        guard let binPath = binaryPath else { return }
        // binPath is "<repoRoot>/bin/marvin"; strip both segments
        // via two NSString.deletingLastPathComponent. Avoids the
        // hazard of `replacingOccurrences("/bin", "")` over-matching
        // when the user's home itself contains "/bin" (rare but
        // possible — `/Users/sbin/marvin/...` etc.).
        let binDir = (binPath as NSString).deletingLastPathComponent
        let repoRoot = (binDir as NSString).deletingLastPathComponent
        let task = Process()
        task.currentDirectoryURL = URL(fileURLWithPath: repoRoot)
        task.executableURL = URL(fileURLWithPath: "/bin/zsh")
        task.arguments = ["-l", "-c", "./bin/marvin start"]
        do {
            try task.run()
        } catch {
            NSLog("[MARVIN-Swift] Failed to spawn sidecar: \(error)")
        }
    }
}

/// The editor column with no file open.
@MainActor struct WorkPaneEmptyHint: View {
    var body: some View {
        PaneEmptyView(state: PaneEmptyState(
            headline: "No file open",
            hint: "Pick one in the file tree, or press ⌘P to open by name.",
            symbol: "doc.text"
        ))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // Fully opaque, so nothing behind the column shows through.
        .background(Color(nsColor: .textBackgroundColor))
    }
}

@MainActor private struct CodeBlock: View {
    let text: String
    var body: some View {
        Text(text)
            .font(MarvinFont.code)
            .textSelection(.enabled)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .background(Color(nsColor: .textBackgroundColor))
            .overlay(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .stroke(Color(nsColor: .separatorColor), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous))
    }
}
