// UpdatePromptView — the "a newer MARVIN is out" sheet (ADR-0086).
//
// Deliberately not an auto-updater. MARVIN holds live agent turns and
// background jobs; replacing the bundle underneath one kills work that
// reports nothing back (ADR-0038). So this hands over the command, and the
// release page for a copy that Homebrew did not install, and gets out of the
// way. "Skip" is per-version, never permanent.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor struct UpdatePromptView: View {
    let decision: UpdateDecision
    let onSkip: () -> Void
    let onLater: () -> Void
    let onRelease: () -> Void

    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            MarvinSheetHeader(
                title: "MARVIN \(decision.latest) is available",
                symbol: "arrow.down.circle.fill",
                tint: MarvinTheme.info,
                message: "You're on \(decision.current). If you installed MARVIN with Homebrew, quit it and run this in Terminal:"
            )

            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                HStack(spacing: MarvinSpace.m) {
                    Text(MarvinRepository.upgradeCommand)
                        .font(MarvinFont.code)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 5)
                        .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip))
                    Button(copied ? "Copied" : "Copy") {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(MarvinRepository.upgradeCommand, forType: .string)
                        copied = true
                    }
                }
                Text("Otherwise download it from the release page, quit MARVIN and replace the app in the Applications folder of your home folder.")
                    .fixedSize(horizontal: false, vertical: true)
                Text("MARVIN doesn't update itself: swapping it mid-turn would stop work in progress.")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }

            MarvinSheetFooter(leading: {
                Button("Open Release Page") { onRelease() }
                    .buttonStyle(.borderless)
            }, actions: {
                Button("Skip \(decision.latest)") { onSkip() }
                Button("Later") { onLater() }
                    .keyboardShortcut(.defaultAction)
            })
        }
        .marvinSheet(width: 440)
    }
}
