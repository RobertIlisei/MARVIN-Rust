// MARVIN Rust only (build setting MARVIN_RUST): what the separate app shows
// that the normal one does not.
#if MARVIN_RUST
import AppKit
import MARVINLogic
import SwiftUI

/// Stands above the Skills and Plugins panes, which only read `~/.claude`.
struct SharedSettingsNote: View {
    var body: some View {
        Text(RustApp.sharedSettings)
            .font(MarvinFont.label)
            .foregroundStyle(MarvinTheme.textMuted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, PaneSpace.gutter)
            .padding(.bottom, PaneSpace.standard)
    }
}

extension PaneLibraryModel {
    /// Without the verbs that would change `~/.claude`, which the engine
    /// refuses, and without anything that offers or promises one of them.
    func sharedReadOnly() -> PaneLibraryModel {
        var model = self
        model.checkable = 0
        model.onCompare = nil
        model.extras["proposed"] = nil
        model.items = items.map { item in
            var item = item
            let before = item.actions.count
            item.actions.removeAll { RustApp.refusedRowActions.contains($0.id) }
            if item.actions.count != before, !item.actions.contains(where: { $0.role == .primary }) {
                item.actionNote = nil
                item.rowVerb = nil
            }
            return item
        }
        return model
    }
}

/// A folder the normal MARVIN works in is not opened; a copy is offered.
@MainActor
enum ForeignProject {
    static func offerCopy(of workDir: String) async {
        let copies = RustApp.copiesFolder()
        let alert = NSAlert()
        alert.messageText = "MARVIN Rust does not share a project with MARVIN"
        alert.informativeText = ProjectOwnership.offer(for: workDir, into: copies)
        alert.addButton(withTitle: "Work on a Copy")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        do {
            let copy = try await Task.detached { try ProjectOwnership.copy(workDir, into: copies) }.value
            try await ProjectsService.shared.addProject(workDir: copy.path, name: copy.lastPathComponent)
        } catch {
            let failed = NSAlert()
            failed.messageText = error.localizedDescription
            failed.runModal()
        }
    }

    /// Did the engine refuse the folder because the normal MARVIN has it?
    static func refused(_ response: URLResponse, _ body: Data) -> Bool {
        guard (response as? HTTPURLResponse)?.statusCode == 403,
              let parsed = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any],
              let code = parsed["code"] as? String else { return false }
        return code == "marvin-rust-foreign-project" || code == "marvin-rust-protected-project"
    }
}
#endif
