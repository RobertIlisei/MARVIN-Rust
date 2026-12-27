// ADR-0150 — the Settings rows for the shell command sandbox. The logic is in
// `CommandSandboxSetting` (MARVINLogic).

import MARVINLogic
import SwiftUI

struct CommandSandboxSettingsRows: View {
    private let url = CommandSandboxSetting.fileURL()
    @State private var enabled = false
    @State private var folders = ""
    @State private var saveError: String?

    var body: some View {
        Toggle("Sandbox shell commands", isOn: Binding(get: { enabled }, set: { enabled = $0; save() }))
            .onAppear {
                let stored = CommandSandboxSetting.load(from: url)
                enabled = stored.enabled
                folders = stored.allowWrite.joined(separator: "\n")
            }
        if let saveError {
            Label("Couldn't save the sandbox setting. \(saveError)", systemImage: "exclamationmark.triangle.fill")
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.danger)
                .fixedSize(horizontal: false, vertical: true)
        }
        note("\(CommandSandboxSetting.coverage) \(CommandSandboxSetting.breaks)")
        if enabled {
            TextField(
                "Extra writable folders",
                text: Binding(get: { folders }, set: { folders = $0; save() }),
                prompt: Text("~/path, one per line"),
                axis: .vertical
            )
            .lineLimit(1...5)
            .help("Option-Return starts a new line.")
            if !ignored.isEmpty {
                Label("Not used, because a folder must start with / or ~/: \(ignored.joined(separator: ", "))",
                      systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    /// The lines the sidecar would drop.
    private var ignored: [String] {
        let used = Set(CommandSandboxSetting.paths(from: folders))
        return folders.split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && !used.contains($0) }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func save() {
        do {
            try CommandSandboxSetting(enabled: enabled, allowWrite: CommandSandboxSetting.paths(from: folders)).save(to: url)
            saveError = nil
        } catch {
            saveError = ErrorText.plain(error)
            // The switch shows what will actually happen on the next turn.
            enabled = CommandSandboxSetting.load(from: url).enabled
        }
    }
}
