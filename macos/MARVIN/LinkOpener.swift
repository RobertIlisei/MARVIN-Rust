// LinkOpener — the one way a click on a link in a text opens something: chat,
// file preview, plans, backlog and terminal. `LinkTarget` decides what.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor enum LinkOpener {
    /// `asks`: the words of the link may say something else and could not show
    /// where it leads, as in the terminal.
    static func open(_ url: URL, asks: Bool = false) {
        if url.scheme == MarkdownLinks.fileScheme { return openMention(url) }
        switch LinkTarget(url, workDir: MarvinBridge.shared.projectWorkDir) {
        case .web(let url):
            guard !asks || said("Open this page?", LinkTarget.hint(url), "Open", "Cancel") else { return }
            NSWorkspace.shared.open(url)
        case .file(let path, let line):
            openFile(path, line)
        case .here:
            break
        case .refused(let why):
            _ = said("This link was not opened", why, "OK")
        }
    }

    private static func said(_ title: String, _ text: String, _ buttons: String...) -> Bool {
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = text
        for button in buttons { alert.addButton(withTitle: button) }
        return alert.runModal() == .alertFirstButtonReturn
    }

    /// A file that MARVIN itself found in the project and made a link of.
    private static func openMention(_ url: URL) {
        let path = url.path
        guard !path.isEmpty else { return }
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        let line = items.first(where: { $0.name == "line" })
            .flatMap { $0.value }
            .flatMap(Int.init)
        // Several files share this basename. Ask rather than open one of
        // them: a link that opens the WRONG file is worse than a link that
        // asks, because the reader has no reason to doubt what they got.
        let alternatives = items.filter { $0.name == "alt" }.compactMap(\.value)
        if !alternatives.isEmpty {
            NotificationCenter.default.post(
                name: .marvinRequestPickFile,
                object: nil,
                userInfo: ["paths": [path] + alternatives]
            )
            return
        }
        openFile(path, line)
    }

    /// Files open in the main window; a link in a window of its own brings it forward.
    private static func openFile(_ path: String, _ line: Int?) {
        MarvinBridge.shared.openFileFromChat(path: path, line: line)
        if let key = NSApp.keyWindow, PanelWindow.isPanel(key) { MainWindowFocus.bringForward() }
    }
}

/// A line of Markdown in a plan or a backlog item, with its links.
@MainActor struct LinkedText: View {
    private let text: AttributedString

    init(_ source: String) {
        let read = try? AttributedString(markdown: source, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))
        text = LinkTarget.named(read ?? AttributedString(source))
    }

    var body: some View {
        Text(text)
            .opensLinksInMarvin()
            .help(LinkTarget.hints(text))
    }
}

extension View {
    /// Links in the texts below go through `LinkOpener`, never straight to the system.
    func opensLinksInMarvin() -> some View {
        environment(\.openURL, OpenURLAction { url in
            LinkOpener.open(url)
            return .handled
        })
    }
}
