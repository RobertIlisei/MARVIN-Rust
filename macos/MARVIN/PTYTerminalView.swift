// PTYTerminalView — hosts a session's SwiftTerm view in SwiftUI (ADR-0078).
//
// SwiftTerm renders; the session owns the pty. This representable wires the
// two: keystrokes → pty, pty bytes → renderer (done in the session), size
// changes → `TIOCSWINSZ`. It also owns focus: the old pane had a text field
// under a scrollback, so clicking the pane did not put you in the input and
// every Enter dropped focus (user, 2026-08-29). Here the whole surface is the
// terminal — it becomes first responder when the pane appears and on click.

import AppKit
import MARVINLogic
import SwiftTerm
import SwiftUI

@MainActor struct PTYTerminalView: NSViewRepresentable {
    let session: TerminalSession
    /// Bumped when something types a command into this shell from elsewhere —
    /// the Tasks panel, the build-task sheet. Focus follows, so ⌃C reaches the
    /// job that was just started.
    ///
    /// Without this, a task launched from the sidebar leaves first responder
    /// in the sidebar: the terminal focuses itself only in `makeNSView`, and a
    /// pane that is already mounted never runs that again. The user then
    /// presses ⌃C into whatever had focus, and reaches for the chat footer's
    /// Stop — which cancels a TURN and has nothing to do with a shell command
    /// (user, 2026-09-01: "i started a task but i can't seem to cancel it").
    var focusToken: Int = 0

    func makeCoordinator() -> Coordinator { Coordinator(session: session) }

    func makeNSView(context: Context) -> NSView {
        let container = FocusingContainer()
        mount(session.view, in: container, context: context)
        return container
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        context.coordinator.session = session
        guard let container = nsView as? FocusingContainer else { return }
        if focusToken != context.coordinator.lastFocusToken {
            context.coordinator.lastFocusToken = focusToken
            if let tv = container.terminal {
                DispatchQueue.main.async { tv.window?.makeFirstResponder(tv) }
            }
        }
        // SESSION SWAP. Sessions are keyed by workDir, so switching projects
        // hands us a DIFFERENT TerminalSession with a different TerminalView —
        // and SwiftUI keeps this representable's identity, so only this method
        // runs, never `makeNSView`.
        //
        // This used to reassign the coordinator's session and stop there: the
        // keystrokes went to the NEW shell while the OLD shell's view stayed
        // on screen. Typing showed nothing and Enter appeared to do nothing,
        // because the new shell's output was feeding a view that was not in
        // the hierarchy. `markAttached()` was `makeNSView`-only too, so the
        // new session never left its `pending` buffer either — it would have
        // stayed blank even once shown. Reported 2026-08-30 and narrowed to
        // "happens when switching projects", which is exactly this path.
        if container.terminal !== session.view {
            container.terminal?.removeFromSuperview()
            mount(session.view, in: container, context: context)
        } else {
            Self.applyTheme(session.view)
        }
    }

    /// Put `tv` in `container` edge-to-edge, wire the delegate, and let the
    /// session flush anything it buffered while detached. One path, so a swap
    /// can never do less than the initial mount did.
    @MainActor private func mount(_ tv: TerminalView, in container: FocusingContainer, context: Context) {
        tv.terminalDelegate = context.coordinator
        Self.applyTheme(tv)
        tv.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(tv)
        NSLayoutConstraint.activate([
            tv.leadingAnchor.constraint(equalTo: container.leadingAnchor),
            tv.trailingAnchor.constraint(equalTo: container.trailingAnchor),
            tv.topAnchor.constraint(equalTo: container.topAnchor),
            tv.bottomAnchor.constraint(equalTo: container.bottomAnchor),
        ])
        container.terminal = tv
        session.markAttached()
        DispatchQueue.main.async { tv.window?.makeFirstResponder(tv) }
    }

    /// SwiftTerm keeps the colours it is handed: it converts them to its own
    /// values and to a layer colour once. A dynamic `NSColor` is therefore
    /// frozen under whatever appearance happened to be current, which need not
    /// be the view's. Resolve against the view's own appearance, hand over fixed
    /// colours, and do it again when the appearance changes.
    private static func applyTheme(_ tv: TerminalView) {
        let appearance = tv.effectiveAppearance
        var background = NSColor.textBackgroundColor
        var foreground = NSColor.textColor
        appearance.performAsCurrentDrawingAppearance {
            background = NSColor.textBackgroundColor.usingColorSpace(.sRGB) ?? .textBackgroundColor
            foreground = NSColor.textColor.usingColorSpace(.sRGB) ?? .textColor
        }
        tv.font = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
        tv.nativeBackgroundColor = background
        tv.nativeForegroundColor = foreground
        tv.caretColor = foreground
        // Last: installing the palette also clears SwiftTerm's colour caches
        // and redraws. SwiftTerm's own palette is made for a dark screen.
        let dark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
        tv.installColors(dark ? SwiftTerm.Color.terminalAppColors : TerminalPalette.light.map {
            SwiftTerm.Color(red8: UInt16($0.red), green8: UInt16($0.green), blue8: UInt16($0.blue))
        })
    }

    /// Clicking anywhere in the pane focuses the terminal.
    final class FocusingContainer: NSView {
        weak var terminal: TerminalView?
        override func mouseDown(with event: NSEvent) {
            window?.makeFirstResponder(terminal)
            super.mouseDown(with: event)
        }
        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            if let terminal { PTYTerminalView.applyTheme(terminal) }
        }
        // The appearance read at mount is the app's; the window's may differ.
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window != nil, let terminal { PTYTerminalView.applyTheme(terminal) }
        }
        override var acceptsFirstResponder: Bool { true }
        override func becomeFirstResponder() -> Bool {
            if let t = terminal { return window?.makeFirstResponder(t) ?? false }
            return super.becomeFirstResponder()
        }
    }

    @MainActor
    final class Coordinator: NSObject, @preconcurrency TerminalViewDelegate {
        /// Last `focusToken` acted on, so focus is stolen only when something
        /// actually injected a command — not on every SwiftUI update.
        var lastFocusToken = 0

        var session: TerminalSession
        init(session: TerminalSession) { self.session = session }

        func send(source: TerminalView, data: ArraySlice<UInt8>) {
            session.send(data)
        }
        func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
            session.resize(columns: newCols, rows: newRows)
        }
        func setTerminalTitle(source: TerminalView, title: String) {}
        func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
        func scrolled(source: TerminalView, position: Double) {}
        func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {
            guard let url = URL(string: link) else { return }
            LinkOpener.open(url, asks: hidesAddress(link, in: source.getTerminal()))
        }
        func bell(source: TerminalView) { NSSound.beep() }
        /// A program can print words that carry an address of their own.
        private func hidesAddress(_ link: String, in terminal: Terminal) -> Bool {
            (0..<terminal.rows).contains { row in
                (0..<terminal.cols).contains {
                    terminal.link(at: .screen(Position(col: $0, row: row)), mode: .explicitOnly) == link
                }
            }
        }
        /// Asked for by a printed sequence. Only right after the user's own key
        /// or click in this terminal: a file that is merely shown must not
        /// decide what is pasted next.
        func clipboardCopy(source: TerminalView, content: Data) {
            let focused = NSApp.isActive && source.window?.isKeyWindow == true && source.window?.firstResponder === source
            let since = [CGEventType.keyDown, .leftMouseDown]
                .map { CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: $0) }.min() ?? .infinity
            guard TerminalEnvironment.mayFillClipboard(isFocused: focused, sinceInput: since) else { return }
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setData(content, forType: .string)
        }
        func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    }
}
