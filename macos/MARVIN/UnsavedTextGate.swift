// UnsavedTextGate — asks before the editor's unsaved text would be left behind.
// What is asked and offered is `LeavePrompt`, in MARVINLogic.

import AppKit
import MARVINLogic

@MainActor
enum UnsavedTextGate {
    private(set) static var isAsking = false

    static func ask(_ prompt: LeavePrompt) -> LeaveChoice {
        isAsking = true
        defer { isAsking = false }
        let alert = NSAlert()
        alert.messageText = prompt.title
        alert.informativeText = prompt.message
        alert.alertStyle = .warning
        for button in prompt.buttons {
            alert.addButton(withTitle: button.title).hasDestructiveAction = button.destructive
        }
        if let seconds = prompt.quitsAfter {
            let timer = Timer(timeInterval: TimeInterval(seconds), repeats: false) { _ in
                MainActor.assumeIsolated { NSApp.abortModal() }
            }
            RunLoop.main.add(timer, forMode: .modalPanel)
            defer { timer.invalidate() }
            let answer = alert.runModal()
            if answer == .abort { return .quitAnyway }
            return choice(answer, prompt)
        }
        return choice(alert.runModal(), prompt)
    }

    private static func choice(_ answer: NSApplication.ModalResponse, _ prompt: LeavePrompt) -> LeaveChoice {
        let index = answer.rawValue - NSApplication.ModalResponse.alertFirstButtonReturn.rawValue
        return prompt.buttons.indices.contains(index) ? prompt.buttons[index].choice : .cancel
    }

    /// True when leaving may go ahead. Nothing is dropped here: the caller
    /// forgets the buffers once it has actually left.
    static func allowLeaving(_ reason: LeaveReason) async -> Bool {
        if isAsking { return false }
        guard let prompt = LeavePrompt.make(unsaved: FileViewerModel.shared.unsavedPaths, reason: reason)
        else { return true }
        switch ask(prompt) {
        case .saveAll: return await saveAll()
        case .discard, .quitAnyway: return true
        case .cancel: return false
        }
    }

    /// Saves every unsaved file. False if any stayed unsaved, with that file
    /// and its notice on screen. It never recreates or overwrites.
    static func saveAll() async -> Bool {
        let model = FileViewerModel.shared
        for path in model.unsavedPaths {
            // An auto save may be on its way out.
            var waits = 0
            while model.buffer(for: path)?.isSaving == true, waits < 400 {
                try? await Task.sleep(for: .milliseconds(100))
                waits += 1
            }
            guard model.buffer(for: path)?.isDirty == true, let root = model.root(for: path) else { continue }
            _ = await model.save(cwd: root, path: path)
        }
        guard let failed = model.unsavedPaths.first else { return true }
        show(failed)
        return false
    }

    /// The editor on top, with this file in it.
    private static func show(_ path: String) {
        SupervisorModel.shared.closeWorkspace()
        if MarvinBridge.shared.panes.previewOpen { NativePrefs.shared.setPreviewOpen(false) }
        MarvinBridge.shared.setSelectedFile(path)
        MainWindowFocus.bringForward()
    }
}
