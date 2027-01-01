// EditorCheck — types, undoes, finds, scrolls and switches files in the real
// editor view, outside of every screen, and reads back what is there.
//
//   scripts/editor-check.sh [folder for the pictures]
//   MARVIN_EDITOR_PART=speed scripts/editor-check.sh     how long things take
//
// Nothing here is reached without MARVIN_EDITOR_CHECK. It refuses the ports and
// the home of an installed MARVIN, and has clipboards of its own, so the copy
// and the search word of the person at this Mac stay what they are.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor enum EditorCheck {
    private static var failures: [String] = []
    private static var count = 0
    private static var out = URL(fileURLWithPath: "/tmp")

    static func runIfRequested() {
        let env = ProcessInfo.processInfo.environment
        guard let folder = env["MARVIN_EDITOR_CHECK"], !folder.isEmpty else { return }
        guard ![3030, 3130].contains(ServerConfig.port),
              FileManager.default.homeDirectoryForCurrentUser.path.hasPrefix(folder + "/") else {
            print("editor check: start it with scripts/editor-check.sh")
            exit(2)
        }
        if let complaint = BuiltForSDK.complaint { print("editor check: \(complaint)"); exit(2) }
        out = URL(fileURLWithPath: env["MARVIN_EDITOR_OUT"] ?? folder, isDirectory: true)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        NSApplication.shared.setActivationPolicy(.prohibited)
        CheckWindows.keepOffDisplays()
        ownClipboards()
        SupervisorModel.shared.offline = true
        // NSUserDefaults go to the preferences of this program's name, which are
        // not in the check's own home. It puts them back.
        let settings = UserDefaults.standard, name = ProcessInfo.processInfo.processName
        let before = settings.persistentDomain(forName: name) ?? [:]
        settings.setPersistentDomain([:], forName: name)
        if env["MARVIN_EDITOR_PART"] == "speed" {
            speed()
        } else {
            run()
            pictures()
        }
        settings.setPersistentDomain(before, forName: name)
        settings.synchronize()
        print(failures.isEmpty ? "editor check: \(count) checks passed" : "editor check: \(failures.count) of \(count) failed")
        exit(failures.isEmpty ? 0 : 1)
    }

    private static func expect(_ what: String, _ ok: Bool, _ got: @autoclosure () -> String = "") {
        count += 1
        print(ok ? "ok    \(what)" : "FAIL  \(what)\n      \(got())")
        if !ok { failures.append(what) }
        fflush(stdout)
    }

    private static func say(_ text: String) { print("      \(text)"); fflush(stdout) }
    private static func spin(_ seconds: TimeInterval) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    /// `NSPasteboard.general` and the one for the search word belong to the whole
    /// Mac; from here on they are this program's.
    private static func ownClipboards() {
        func replace(_ name: String, with block: Any) {
            guard let method = class_getClassMethod(NSPasteboard.self, Selector((name))) else { return }
            method_setImplementation(method, imp_implementationWithBlock(block))
        }
        let general = NSPasteboard.withUniqueName()
        nonisolated(unsafe) var named: [String: NSPasteboard] = [:]
        let forGeneral: @convention(block) (AnyObject) -> NSPasteboard = { _ in general }
        let forName: @convention(block) (AnyObject, NSString) -> NSPasteboard = { _, name in
            if let board = named[name as String] { return board }
            let board = NSPasteboard.withUniqueName()
            named[name as String] = board
            return board
        }
        replace("generalPasteboard", with: forGeneral)
        replace("pasteboardWithName:", with: forName)
    }

    // MARK: - The editor under test

    /// What `FileViewerView` hands to the editor, and what comes back.
    @MainActor @Observable final class Stage {
        var path = "/tmp/demo/one.swift"
        var text = ""
        var dark = false
        var wrap = false
        var editable = true
        var diff: [Int: DiffLineStatus] = [:]
        var target: Int?
        var diagnostics: [DiagnosticItem] = []
        @ObservationIgnored var former: String?
        @ObservationIgnored var places: [String: MarvinEditorTextView.Place] = [:]
        @ObservationIgnored var edits = 0
        @ObservationIgnored var cursor = (row: 0, col: 0, length: 0)
    }

    private struct StageView: View {
        let stage: Stage
        var body: some View {
            FileViewerNSView(
                path: stage.path, content: stage.text,
                fileExtension: (stage.path as NSString).pathExtension,
                isDark: stage.dark, isEditable: stage.editable, wordWrap: stage.wrap,
                diffLines: stage.diff, targetLine: stage.target,
                onTargetConsumed: { stage.target = nil }, diagnostics: stage.diagnostics,
                place: stage.places[stage.path], formerPath: stage.former, onLeave: { stage.places[$0] = $1 },
                onContentChange: { _, text in stage.edits += 1; stage.text = text },
                onSelectionChange: { stage.cursor = ($0, $1, $2) })
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .clipped()
                .background(Color(nsColor: .textBackgroundColor))
        }
    }

    private final class KeyWindow: CheckWindow {
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { true }
    }

    /// One editor in a window that nobody sees.
    @MainActor private final class Bench {
        let stage = Stage()
        let window: NSWindow
        let host: NSView
        var editor: MarvinEditorTextView!

        init(width: CGFloat = 900, height: CGFloat = 600, text: String = "", path: String = "/tmp/demo/one.swift", dark: Bool = false, wrap: Bool = false, target: Int? = nil) {
            stage.wrap = wrap
            stage.target = target
            stage.text = text
            stage.path = path
            stage.dark = dark
            let host = NSHostingView(rootView: StageView(stage: stage))
            host.sizingOptions = []
            self.host = host
            window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                               styleMask: [.titled, .resizable], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = host
            window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: height), display: true)
            window.orderFront(nil)
            EditorCheck.key = window
            settle(0.3)
            editor = find(MarvinEditorTextView.self, in: host)
            window.makeFirstResponder(editor)
            settle(0.1)
        }

        var scroll: NSScrollView { editor.enclosingScrollView! }

        func settle(_ seconds: TimeInterval = 0.12) {
            EditorCheck.spin(seconds)
            host.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
        }

        func open(_ path: String, _ text: String) {
            stage.path = path
            stage.text = text
            stage.diff = [:]
            settle()
        }

        func close() { EditorCheck.key = nil; SurfaceSnapshot.discard(window) }

        /// Keys as the keyboard sends them, to whoever has the focus.
        func key(_ characters: String, code: UInt16 = 0, _ flags: NSEvent.ModifierFlags = []) {
            for type in [NSEvent.EventType.keyDown, .keyUp] {
                guard let event = NSEvent.keyEvent(
                    with: type, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, characters: characters,
                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code) else { return }
                window.sendEvent(event)
            }
        }

        func type(_ text: String) {
            for c in text { key(String(c)) }
            settle(0.05)
        }

        func act(_ name: String) {
            _ = window.firstResponder?.tryToPerform(Selector((name)), with: nil)
            settle(0.05)
        }

        /// Where a character is, in the host's top-left coordinates.
        func place(_ offset: Int, length: Int = 0) -> NSRect {
            // `firstRect` knows only what is in view.
            let layout = editor.layoutManager!, end = (editor.string as NSString).length
            var r = layout.extraLineFragmentRect
            if offset < end {
                let glyphs = layout.glyphRange(forCharacterRange: NSRange(location: offset, length: max(length, 1)), actualCharacterRange: nil)
                r = layout.boundingRect(forGlyphRange: glyphs, in: editor.textContainer!)
                if length == 0 { r.size.width = 0 }
            }
            return host.convert(editor.convert(r, to: nil), from: nil)
        }

        func offset(ofLine line: Int) -> Int { EditorLines(editor.string as NSString).start(of: line) }

        func picture() -> NSBitmapImageRep {
            host.layoutSubtreeIfNeeded()
            let rep = host.bitmapImageRepForCachingDisplay(in: host.bounds)!
            host.cacheDisplay(in: host.bounds, to: rep)
            return rep
        }

        /// The left edge of the text, where the gutter ends.
        var textLeft: CGFloat {
            let ruler = scroll.verticalRulerView!
            return host.convert(ruler.convert(ruler.bounds, to: nil), from: nil).maxX
        }

        /// Rows (in points) whose gutter has a saturated pixel: the change marks.
        func markedRows() -> [Int] {
            let rep = picture(), scale = CGFloat(rep.pixelsWide) / host.bounds.width
            return (0..<Int(host.bounds.height)).filter { y in
                stride(from: 0, to: Int(textLeft * scale), by: 1).contains { x in
                    guard let c = rep.colorAt(x: x, y: Int(CGFloat(y) * scale))?.usingColorSpace(.sRGB) else { return false }
                    return c.alphaComponent > 0.3 && c.saturationComponent > 0.35
                }
            }
        }

        /// Pixels in a part of the picture that are not its background.
        func ink(in rect: NSRect, of rep: NSBitmapImageRep) -> Int {
            let scale = CGFloat(rep.pixelsWide) / host.bounds.width
            func grey(_ x: Int, _ y: Int) -> CGFloat {
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { return 0 }
                return (c.redComponent + c.greenComponent + c.blueComponent) / 3
            }
            let xs = Int(rect.minX * scale)..<max(Int(rect.minX * scale) + 1, Int(rect.maxX * scale))
            let ys = Int(rect.minY * scale)..<max(Int(rect.minY * scale) + 1, Int(rect.maxY * scale))
            let ground = grey(xs.lowerBound, ys.lowerBound)
            var n = 0
            for y in ys where y < rep.pixelsHigh { for x in xs where x < rep.pixelsWide && abs(grey(x, y) - ground) > 0.12 { n += 1 } }
            return n
        }
    }

    /// The window that has the focus, as far as the app's own commands can tell.
    private static weak var key: NSWindow?

    private static func actAsKeyWindow() {
        guard let method = class_getInstanceMethod(NSApplication.self, #selector(getter: NSApplication.keyWindow)) else { return }
        let block: @convention(block) (NSApplication) -> NSWindow? = { _ in MainActor.assumeIsolated { key } }
        method_setImplementation(method, imp_implementationWithBlock(block))
    }

    private static func find<V: NSView>(_ type: V.Type, in view: NSView, where fits: (V) -> Bool = { _ in true }) -> V? {
        if let v = view as? V, fits(v) { return v }
        for sub in view.subviews { if let hit = find(type, in: sub, where: fits) { return hit } }
        return nil
    }

    // MARK: - Invented files

    private static func code(_ lines: Int, newline: String = "\n") -> String {
        let block = [
            "/// Adds up what one invented day cost.",
            "func total(of entries: [Entry], on day: String) -> Double {",
            "    let wanted = entries.filter { $0.day == day }",
            "    guard !wanted.isEmpty else { return 0 }",
            "    // A correction may be negative.",
            "    return wanted.reduce(0) { $0 + $1.cost }",
            "}",
            "",
            "let limit = 42, name = \"Atlas\"",
            "",
        ]
        return (0..<lines).map { block[$0 % block.count] }.joined(separator: newline)
    }

    // MARK: - The checks

    private static func run() {
        actAsKeyWindow()
        ExceptionLog.installHooks()
        typing()
        undo()
        colours()
        lineEndings()
        switching()
        pasting()
        finding()
        menu()
        inputMethod()
        gutter()
        wrapping()
        jumping()
        marks()
        looks()
        layout()
        commands()
        wholeView()
    }

    private static func typing() {
        let b = Bench(text: "let a = 1\nlet b = 2\n")
        expect("opening a file reports no edit", b.stage.edits == 0 && b.editor.string == b.stage.text, "\(b.stage.edits) edits")
        expect("a file just opened has nothing to undo", b.editor.undoManager?.canUndo != true)
        b.editor.setSelectedRange(NSRange(location: 9, length: 0))
        b.type("0")
        expect("the first key after opening reaches the model", b.stage.text == "let a = 10\nlet b = 2\n" && b.stage.edits == 1,
               "\(b.stage.edits) edits, \(b.stage.text.debugDescription)")
        expect("the status bar gets line and column", b.stage.cursor == (1, 11, 0), "\(b.stage.cursor)")
        b.key("\r", code: 36); b.settle()
        b.key("\t", code: 48); b.settle()
        b.type("\"x\" -- ... (c) teh 'y'")
        expect("Return, Tab and plain characters stay what was typed",
               b.stage.text == "let a = 10\n\t\"x\" -- ... (c) teh 'y'\nlet b = 2\n", b.stage.text.debugDescription)
        b.settle(0.4)
        expect("nothing is corrected afterwards", b.stage.text.contains("\t\"x\" -- ... (c) teh 'y'\n"), b.stage.text.debugDescription)
        let before = b.stage.text
        b.key("\u{19}", code: 48, .shift); b.settle()
        say("Shift-Tab: \(b.stage.text == before ? "changes nothing" : b.stage.text.debugDescription), focus \(b.window.firstResponder === b.editor ? "stays" : "leaves")")
        b.window.makeFirstResponder(b.editor)
        b.key("\u{7F}", code: 51); b.settle()
        expect("Backspace", b.stage.text.contains("teh 'y\n"), b.stage.text.debugDescription)
        b.act("deleteWordBackward:")
        say("word deleted: \(b.stage.text.debugDescription)")
        b.editor.setSelectedRange(NSRange(location: 4, length: 3)); b.settle()
        expect("the length of a selection is reported", b.stage.cursor == (1, 5, 3), "\(b.stage.cursor)")

        b.open("/tmp/demo/read.swift", "let fixed = true\n")
        b.stage.editable = false
        b.settle()
        let edits = b.stage.edits
        b.editor.setSelectedRange(NSRange(location: 4, length: 5))
        b.type("x")
        expect("a file that cannot be edited stays as it is", b.editor.string == "let fixed = true\n" && b.stage.edits == edits)
        b.act("copy:")
        expect("its text can be selected and copied", NSPasteboard.general.string(forType: .string) == "fixed",
               "\(NSPasteboard.general.string(forType: .string) ?? "nothing")")
        b.close()
    }

    private static func undo() {
        let text = code(40)
        let b = Bench(text: text)
        b.editor.setSelectedRange(NSRange(location: 3, length: 0))
        b.type("abc")
        b.stage.dark.toggle(); b.settle()
        b.stage.diagnostics = [item(3, .error)]; b.settle()
        expect("new colours and marks are no edit", b.stage.edits == 3, "\(b.stage.edits)")
        b.act("undo:")
        expect("Undo takes typing back in one step, after new colours", b.stage.text == text && b.editor.string == text,
               String(b.stage.text.prefix(20)).debugDescription)
        b.act("redo:")
        expect("Redo brings it back", b.stage.text.hasPrefix("///abc"), String(b.stage.text.prefix(20)).debugDescription)
        b.act("undo:")
        expect("nothing more to undo", b.editor.undoManager?.canUndo == false)
        b.type("zz")
        b.open("/tmp/demo/two.swift", "let other = 1\n")
        b.act("undo:")
        expect("Undo after another file was opened does not touch that file", b.editor.string == "let other = 1\n" && b.stage.text == "let other = 1\n",
               b.editor.string.debugDescription)
        b.close()
    }

    private static func colours() {
        let b = Bench(text: "// a remark that is long enough\nlet a = 1\n")
        func hue(_ offset: Int) -> String {
            let at = b.place(offset, length: 3), rep = b.picture(), scale = CGFloat(rep.pixelsWide) / b.host.bounds.width
            var darkest: NSColor?
            for x in Int(at.minX * scale)..<Int(at.maxX * scale) { for y in Int(at.minY * scale)..<Int(at.maxY * scale) {
                guard let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB) else { continue }
                if c.brightnessComponent < darkest?.brightnessComponent ?? 2 { darkest = c }
            } }
            return darkest.map { String(format: "%.1f %.1f %.1f", $0.redComponent, $0.greenComponent, $0.blueComponent) } ?? "none"
        }
        let remark = hue(5), plain = hue(36)
        b.editor.setSelectedRange(NSRange(location: 5, length: 0))
        for c in "MMM" { b.key(String(c)) }
        b.host.layoutSubtreeIfNeeded()
        expect("a word typed into a comment has the comment's colour", hue(5) == remark && remark != plain, "\(hue(5)), comment \(remark), code \(plain)")
        b.editor.setSelectedRange(NSRange(location: 0, length: 3))
        b.editor.insertText("", replacementRange: NSRange(location: 0, length: 3))
        b.settle(0.8)
        say("a comment that is none any more: \(hue(3)), was \(remark)")
        b.act("undo:"); b.settle(0.8)
        expect("and after Undo it is one again", hue(5) == remark, "\(hue(5))")
        b.close()
    }

    private static func lineEndings() {
        let text = "one\r\ntwo\r\nthree\r\n"
        let b = Bench(text: text, path: "/tmp/demo/dos.txt")
        expect("CRLF is shown as it is in the file", b.editor.string == text, b.editor.string.debugDescription)
        b.editor.setSelectedRange(NSRange(location: 3, length: 0))
        b.type("X")
        expect("an edit keeps CRLF", b.stage.text == "oneX\r\ntwo\r\nthree\r\n", b.stage.text.debugDescription)
        b.key("\r", code: 36); b.settle()
        say("Return in a CRLF file: \(b.stage.text.debugDescription)")
        b.editor.setSelectedRange(NSRange(location: 9, length: 0)); b.settle()
        say("row and column in a CRLF file: \(b.stage.cursor)")
        b.open("/tmp/demo/mac.txt", "a\rb\rc")
        expect("a lone CR survives", b.editor.string == "a\rb\rc", b.editor.string.debugDescription)
        b.close()
    }

    private static func switching() {
        let first = code(900), second = code(700) + "\n// second"
        let b = Bench(text: first)
        b.editor.setSelectedRange(NSRange(location: b.offset(ofLine: 400), length: 5))
        b.editor.scrollRangeToVisible(b.editor.selectedRange())
        b.settle()
        let at = b.scroll.contentView.bounds.minY
        b.open("/tmp/demo/two.swift", second)
        expect("another file starts at its top", b.scroll.contentView.bounds.minY <= 0, "\(b.scroll.contentView.bounds)")
        say("the caret in it: \(b.editor.selectedRange()), reported \(b.stage.cursor)")
        b.open("/tmp/demo/one.swift", first)
        expect("back in the first file, its place is kept", abs(b.scroll.contentView.bounds.minY - at) < 1,
               "was \(at), is \(b.scroll.contentView.bounds.minY)")
        expect("and its selection", b.editor.selectedRange() == NSRange(location: b.offset(ofLine: 400), length: 5), "\(b.editor.selectedRange())")

        b.type("x")
        let renamed = b.stage.text, place = b.editor.place
        b.stage.former = "/tmp/demo/one.swift"
        b.stage.path = "/tmp/demo/renamed.swift"
        b.settle()
        expect("a renamed file stays where it is", b.editor.string == renamed && b.editor.place == place, "\(String(describing: place)) \(String(describing: b.editor.place))")
        b.act("undo:")
        expect("and can be undone", b.stage.text == first)
        b.editor.setSelectedRange(NSRange(location: b.offset(ofLine: 400), length: 5))
        b.stage.text = first.replacingOccurrences(of: "Atlas", with: "Borealis")
        b.settle()
        expect("a reload from disk shows the new text", b.editor.string == b.stage.text)
        expect("and leaves the scroll position", abs(b.scroll.contentView.bounds.minY - at) < 1, "was \(at), is \(b.scroll.contentView.bounds.minY)")
        say("the selection after a reload: \(b.editor.selectedRange())")
        b.stage.text = "short\n"
        b.settle()
        expect("a reload to a shorter text shows it", b.editor.string == "short\n" && b.place(0).minY < 60, "\(b.place(0))")
        b.stage.text = ""
        b.settle()
        b.type("x")
        expect("an empty file can be typed into", b.stage.text == "x", b.stage.text.debugDescription)
        b.close()
    }

    private static func pasting() {
        let b = Bench(text: "ab\n")
        let board = NSPasteboard.general
        board.clearContents()
        let rich = NSAttributedString(string: "RICH", attributes: [
            .font: NSFont.boldSystemFont(ofSize: 40), .foregroundColor: NSColor.red, .backgroundColor: NSColor.yellow,
            .link: URL(string: "https://example.invalid")!])
        board.writeObjects([rich])
        b.editor.setSelectedRange(NSRange(location: 1, length: 0))
        let height = b.place(0).height
        b.act("paste:")
        expect("pasted rich text is plain text", b.stage.text == "aRICHb\n", b.stage.text.debugDescription)
        expect("in the editor's own font", abs(b.place(2, length: 1).height - height) < 1, "\(b.place(2, length: 1)) against \(height)")
        let rep = b.picture(), at = b.place(1, length: 4)
        let scale = CGFloat(rep.pixelsWide) / b.host.bounds.width
        var coloured = 0
        for x in Int(at.minX * scale)..<Int(at.maxX * scale) { for y in Int(at.minY * scale)..<Int(at.maxY * scale) {
            if let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB), c.saturationComponent > 0.5, c.redComponent > 0.6 { coloured += 1 }
        } }
        expect("and colour", coloured == 0, "\(coloured) coloured pixels")
        board.clearContents()
        board.setString("x\r\ny", forType: .string)
        b.act("paste:")
        say("pasted CRLF: \(b.stage.text.debugDescription)")
        b.act("selectAll:")
        b.act("cut:")
        expect("Select All and Cut", b.stage.text.isEmpty && board.string(forType: .string)?.hasPrefix("aRICH") == true, b.stage.text.debugDescription)
        say("dragged things it takes: \(b.editor.registeredDraggedTypes.map(\.rawValue).sorted().joined(separator: ", "))")
        b.close()
    }

    private static func finding() {
        let b = Bench(text: code(300))
        func perform(_ action: NSTextFinder.Action) {
            let item = NSMenuItem()
            item.tag = action.rawValue
            _ = b.window.firstResponder?.tryToPerform(#selector(NSResponder.performTextFinderAction(_:)), with: item)
            b.settle(0.4)
        }
        let textLeft = b.textLeft
        perform(.showFindInterface)
        expect("the find bar opens", b.scroll.isFindBarVisible)
        guard let bar = b.scroll.findBarView, let field = find(NSSearchField.self, in: bar) else { b.close(); return }
        expect("its field has the focus", (b.window.firstResponder as? NSView)?.isDescendant(of: field) == true, "\(String(describing: b.window.firstResponder))")
        for c in "correction" { b.key(String(c)) }
        b.settle(1)
        let word = (b.editor.string as NSString).range(of: "correction")
        say("while typing the word: selection \(b.editor.selectedRange()), first match \(word)")
        shoot(b, "find-open")
        expect("the line numbers stay beside the text with the bar open", abs(b.textLeft - textLeft) < 1)
        expect("the bar does not cover the first line", b.place(0).minY >= b.host.convert(bar.convert(bar.bounds, to: nil), from: nil).maxY - 1
               || b.scroll.contentView.bounds.minY > 0, "\(b.place(0)), bar \(bar.frame)")
        // With the focus in the field, AppKit asks the real key window, and there is none.
        b.window.makeFirstResponder(b.editor)
        perform(.nextMatch)
        let one = b.editor.selectedRange()
        perform(.nextMatch)
        let two = b.editor.selectedRange()
        perform(.previousMatch)
        expect("next and previous walk the matches", one.length == 10 && two.location > one.location && b.editor.selectedRange() == one, "\(one) \(two) \(b.editor.selectedRange())")
        perform(.nextMatch); perform(.nextMatch); perform(.nextMatch); perform(.nextMatch); perform(.nextMatch); perform(.nextMatch)
        let far = b.editor.selectedRange(), seen = b.place(far.location, length: far.length)
        expect("a match further down is scrolled to", seen.minY > 0 && seen.maxY < b.host.bounds.height, "\(far) at \(seen)")
        let edits = b.stage.edits
        expect("finding is no edit", edits == 0)
        perform(.hideFindInterface)
        expect("the bar closes", !b.scroll.isFindBarVisible)
        b.editor.setSelectedRange((b.editor.string as NSString).range(of: "wanted"))
        b.window.makeFirstResponder(b.editor)
        perform(.setSearchString)
        perform(.nextMatch)
        expect("the selection can become the word to find", b.editor.selectedRange().length == 6
               && b.editor.selectedRange() != (b.editor.string as NSString).range(of: "wanted"), "\(b.editor.selectedRange())")
        perform(.showReplaceInterface)
        shoot(b, "find-replace")
        let text = b.editor.string
        perform(.replaceAll)
        say("Replace All: \(b.editor.string == text ? "nothing replaced" : "replaced"), \(b.stage.edits - edits) edits reported, model and editor \(b.stage.text == b.editor.string ? "agree" : "differ")")
        b.open("/tmp/demo/two.swift", "let other = correction\n")
        perform(.hideFindInterface)
        b.close()
    }

    private static func menu() {
        let b = Bench(text: "let a = 1\nlet b = 2\nlet c = 3\n")
        guard let click = NSEvent.mouseEvent(
            with: .rightMouseDown, location: b.editor.convert(NSPoint(x: 20, y: 20), to: nil), modifierFlags: [], timestamp: 0,
            windowNumber: b.window.windowNumber, context: nil, eventNumber: 1, clickCount: 1, pressure: 1) else { return }
        b.editor.setSelectedRange(NSRange(location: 0, length: 19))
        let menu = b.editor.menu(for: click)
        let titles = menu?.items.map { $0.isSeparatorItem ? "-" : $0.title } ?? []
        say("context menu: \(titles.joined(separator: " | "))")
        let wanted = EditorAIAction.allCases.map(\.title)
        expect("the context menu ends with MARVIN's actions", Array(titles.suffix(wanted.count)) == wanted, "\(titles)")
        expect("and keeps Cut, Copy and Paste", ["Cut", "Copy", "Paste"].allSatisfy(titles.contains), "\(titles)")
        var sent: [String] = []
        let token = NotificationCenter.default.addObserver(forName: .marvinEditorAIAction, object: nil, queue: nil) { note in
            sent.append(note.userInfo?["display"] as? String ?? "")
        }
        b.editor.setSelectedRange(NSRange(location: 0, length: 19))
        for item in menu?.items.suffix(wanted.count) ?? [] { _ = item.target?.perform(item.action, with: item) }
        expect("each sends its lines to the chat", sent.count == 4 && sent.allSatisfy { $0.contains("one.swift:1-2") }, "\(sent)")
        NotificationCenter.default.removeObserver(token)
        b.close()
    }

    private static func inputMethod() {
        let b = Bench(text: "ab\n", path: "/tmp/demo/notes.txt")
        b.editor.setSelectedRange(NSRange(location: 1, length: 0))
        let nowhere = NSRange(location: NSNotFound, length: 0)
        b.editor.setMarkedText("k", selectedRange: NSRange(location: 1, length: 0), replacementRange: nowhere)
        b.settle()
        b.editor.setMarkedText("か", selectedRange: NSRange(location: 1, length: 0), replacementRange: nowhere)
        // The screen is drawn again for another reason while the word is open.
        b.stage.diff = [1: .modified]; b.settle()
        b.stage.dark.toggle(); b.settle()
        expect("text an input method is still composing survives a redraw", b.editor.hasMarkedText() && b.editor.string == "aかb\n",
               "marked \(b.editor.hasMarkedText()), \(b.editor.string.debugDescription)")
        b.editor.insertText("蚊", replacementRange: nowhere)
        b.settle()
        expect("and ends as what was chosen", b.stage.text == "a蚊b\n" && b.editor.string == "a蚊b\n" && !b.editor.hasMarkedText(),
               "\(b.stage.text.debugDescription) \(b.editor.string.debugDescription)")
        b.act("undo:")
        say("undo after composing: \(b.editor.string.debugDescription)")
        b.close()
    }

    private static func gutter() {
        var widths: [String] = []
        for lines in [1, 99, 100, 9_999, 10_000, 50_000] {
            let b = Bench(text: code(lines), path: "/tmp/demo/some.txt")
            widths.append("\(lines): \(b.textLeft)")
            if lines == 50_000 {
                let wide = b.textLeft
                b.editor.scrollRangeToVisible(NSRange(location: (b.editor.string as NSString).length, length: 0))
                b.settle(0.4)
                expect("the gutter is as wide at the top as at line 50,000", b.textLeft == wide, "\(wide), then \(b.textLeft)")
                let last = b.place(b.offset(ofLine: 49_990)), rep = b.picture()
                expect("five digits fit in it, clear of the change strip and the text",
                       b.ink(in: NSRect(x: 0, y: last.minY, width: 5, height: last.height), of: rep) == 0
                       && b.ink(in: NSRect(x: 8, y: last.minY, width: b.textLeft - 18, height: last.height), of: rep) > 0
                       && b.ink(in: NSRect(x: b.textLeft - 9, y: last.minY, width: 5, height: last.height), of: rep) == 0)
            }
            b.close()
        }
        say("gutter widths: \(widths.joined(separator: ", "))")

        let b = Bench(text: code(99), path: "/tmp/demo/some.txt")
        let narrow = b.textLeft
        b.editor.setSelectedRange(NSRange(location: 0, length: 0))
        b.editor.insertText(String(repeating: "\n", count: 9_990), replacementRange: NSRange(location: 0, length: 0))
        b.settle(0.3)
        expect("the gutter follows when lines are added", b.textLeft > narrow, "\(narrow), then \(b.textLeft)")
        let wide = b.textLeft
        b.open("/tmp/demo/short.txt", "a\n")
        say("a short file after a long one: gutter \(b.textLeft) (long \(wide), short at first \(narrow))")
        b.close()

        // A text that ends in a newline has a last, empty line.
        let c = Bench(text: "one\ntwo\n", path: "/tmp/demo/some.txt")
        let two = c.place(4), rep = c.picture()
        func number(_ line: Int) -> Int { c.ink(in: NSRect(x: 8, y: two.minY + CGFloat(line - 2) * two.height, width: c.textLeft - 18, height: two.height), of: rep) }
        expect("the empty last line has its number", number(3) > 0 && number(4) == 0, "ink \(number(1)) \(number(2)) \(number(3)) \(number(4))")
        c.open("/tmp/demo/empty.txt", "")
        let none = c.picture()
        expect("an empty file has line 1", c.ink(in: NSRect(x: 8, y: two.minY - two.height, width: c.textLeft - 18, height: two.height), of: none) > 0)
        c.close()
    }

    private static func wrapping() {
        let long = "let words = \"" + String(repeating: "some words ", count: 60) + "\""
        let text = long + "\n" + code(200)
        let b = Bench(text: text)
        let end = (long as NSString).length - 1
        expect("without wrap a long line is one line", b.place(end, length: 1).minY == b.place(0, length: 1).minY, "\(b.place(end, length: 1))")
        expect("and the text scrolls sideways", b.scroll.hasHorizontalScroller && b.editor.frame.width > b.scroll.contentSize.width, "\(b.editor.frame.width)")
        b.editor.setSelectedRange(NSRange(location: end, length: 0))
        b.editor.scrollRangeToVisible(NSRange(location: end, length: 0))
        b.settle()
        expect("sideways, the text goes under the gutter and not over it", b.scroll.contentView.bounds.minX > 100
               && b.ink(in: NSRect(x: b.textLeft - 9, y: 0, width: 5, height: 300), of: b.picture()) == 0, "\(b.scroll.contentView.bounds)")
        b.stage.wrap = true
        b.settle(0.3)
        let first = b.place(0, length: 1), last = b.place(end, length: 1)
        expect("with wrap it goes on below", last.minY > first.minY + 30 && last.maxX <= b.host.bounds.width, "\(first) \(last)")
        expect("and nothing scrolls sideways", !b.scroll.hasHorizontalScroller && b.editor.frame.width <= b.scroll.contentSize.width + 1
               && b.scroll.contentView.bounds.minX <= 0, "\(b.editor.frame.width) in \(b.scroll.contentSize.width)")
        b.window.setFrame(NSRect(x: -12_000, y: -12_000, width: 500, height: 600), display: true)
        b.settle(0.3)
        let narrow = b.place(end, length: 1)
        expect("a narrower window wraps again", narrow.minY > last.minY && narrow.maxX <= 500, "\(last), then \(narrow)")
        b.stage.target = 150
        b.settle(0.3)
        let before = b.editor.place
        b.window.setFrame(NSRect(x: -12_000, y: -12_000, width: 350, height: 600), display: true)
        b.settle(0.3)
        expect("and keeps the line at the top", before != nil && b.editor.place?.line == before?.line && (before?.line ?? 0) > 100, "\(String(describing: before)) \(String(describing: b.editor.place))")
        b.stage.wrap = false
        b.settle(0.3)
        expect("and so does wrap off", b.editor.place?.line == before?.line, "\(String(describing: b.editor.place))")
        expect("wrap off brings the one line back", b.place(end, length: 1).minY == b.place(0, length: 1).minY)
        expect("wrap is no edit", b.stage.edits == 0 && b.editor.string == text)
        b.close()

        // Everything given before the view has a size.
        for wrap in [false, true] {
            let b = Bench(width: 420, text: text, wrap: wrap, target: 120)
            expect("opened at a line, wrap \(wrap ? "on" : "off"): it is in view", (0...550).contains(b.place(b.offset(ofLine: 120)).minY)
                   && b.stage.cursor.row == 120, "\(b.place(b.offset(ofLine: 120)))")
            expect("and the text begins beside the gutter", abs(b.place(b.offset(ofLine: 120)).minX - b.textLeft - 5) < 1
                   && (!wrap || b.editor.frame.width == b.host.bounds.width - b.textLeft), "\(b.scroll.contentView.bounds), \(b.editor.frame)")
            b.close()
        }
    }

    private static func jumping() {
        for wrap in [false, true] {
            let b = Bench(text: code(5_000))
            b.stage.wrap = wrap
            b.settle(0.2)
            for line in [2_500, 4_999, 1, 37] {
                b.stage.target = line
                b.settle(0.3)
                let at = b.place(b.offset(ofLine: line))
                expect("jump to line \(line), wrap \(wrap ? "on" : "off")", at.minY >= 0 && at.maxY <= b.host.bounds.height && b.stage.target == nil,
                       "line at \(at)")
                say("caret after it: line \(b.stage.cursor.row)")
            }
            b.close()
        }
    }

    private static func item(_ line: Int, _ severity: DiagnosticItem.Severity) -> DiagnosticItem {
        DiagnosticItem(severity: severity, message: "invented", filePath: "/tmp/demo/one.swift", line: line, col: 1, source: "check")
    }

    private static func marks() {
        for wrap in [false, true] {
            let text = (1...400).map { $0 % 7 == 0 ? "\($0) " + String(repeating: "word ", count: 50) : "line \($0)" }.joined(separator: "\n")
            let b = Bench(text: text, path: "/tmp/demo/notes.txt")
            b.stage.wrap = wrap
            b.stage.diff = [3: .added, 8: .modified, 205: .added, 390: .modified]
            b.settle(0.3)
            for line in [3, 8, 205, 390] {
                b.editor.scrollRangeToVisible(NSRange(location: b.offset(ofLine: line), length: 0))
                b.settle(0.2)
                let at = b.place(b.offset(ofLine: line), length: 1), rows = b.markedRows()
                expect("the change mark of line \(line) is beside it, wrap \(wrap ? "on" : "off")",
                       rows.contains { CGFloat($0) >= at.minY - 1 && CGFloat($0) <= at.maxY + 1 },
                       "line at \(at.minY)-\(at.maxY), marked rows \(rows)")
            }
            let rep = b.picture(), scale = CGFloat(rep.pixelsWide) / b.host.bounds.width
            let half = Int(b.host.bounds.height * 204.5 / 400 * scale)
            expect("the map on the scroll bar shows line 205 halfway down, wrap \(wrap ? "on" : "off")", (half - 4...half + 4).contains { y in
                (rep.colorAt(x: Int((b.host.bounds.width - 5) * scale), y: y)?.usingColorSpace(.sRGB)?.saturationComponent ?? 0) > 0.35
            })
            b.close()
        }
        let b = Bench(text: code(200))
        b.stage.diagnostics = [item(2, .error), item(9, .warning)]
        b.settle()
        func reds(_ line: Int) -> Int {
            let at = b.place(b.offset(ofLine: line) + 1, length: 1), rep = b.picture(), scale = CGFloat(rep.pixelsWide) / b.host.bounds.width
            var n = 0
            for x in Int(at.minX * scale)..<Int((at.minX + 200) * scale) { for y in Int((at.maxY - 5) * scale)..<Int((at.maxY + 2) * scale) {
                if let c = rep.colorAt(x: x, y: y)?.usingColorSpace(.sRGB), c.redComponent > 0.7, c.saturationComponent > 0.4, c.greenComponent < 0.8 { n += 1 }
            } }
            return n
        }
        let with = reds(2)
        expect("a problem underlines its line", with > 20, "\(with)")
        b.stage.diagnostics = []
        b.settle()
        expect("and the line is clean when it is solved", reds(2) < with / 4, "\(with), then \(reds(2))")
        b.close()
    }

    private static func looks() {
        for dark in [false, true] {
            let b = Bench(text: code(30), dark: dark)
            b.editor.setSelectedRange(NSRange(location: 0, length: 0))
            b.settle()
            let rep = b.picture(), scale = CGFloat(rep.pixelsWide) / b.host.bounds.width
            let at = rep.colorAt(x: Int(600 * scale), y: Int(300 * scale))?.usingColorSpace(.sRGB)
            expect("\(dark ? "dark" : "light") ground", ((at?.redComponent ?? 0.5) < 0.3) == dark, "\(String(describing: at))")
            expect("the text is readable on it", b.ink(in: NSRect(x: b.textLeft, y: 0, width: 400, height: 150), of: rep) > 500)
            let role = b.editor.accessibilityRole(), value = (b.editor.accessibilityValue() as? String) ?? (b.editor.accessibilityValue() as? NSAttributedString)?.string
            expect("VoiceOver gets a text area with the text", role == .textArea && value == b.editor.string, "\(String(describing: role)) \(value?.count ?? -1)")
            say("VoiceOver: label \(b.editor.accessibilityLabel() ?? "none"), lines \(b.editor.accessibilityLine(for: 60)), range \(b.editor.accessibilityRange(forLine: 1)), frame \(b.editor.accessibilityFrame(for: NSRange(location: 0, length: 3)))")
            b.close()
        }
        let b = Bench(text: "\tx\n    x\n\t\tx\n😀 x\n漢字 x\nAÅÉ x\n", path: "/tmp/demo/notes.txt")
        let column = b.place(0).minX, character = b.place(7, length: 1).width
        say("one tab is \((b.place(1).minX - column) / character) characters wide, two \((b.place(11).minX - column) / character); a line is \(b.place(3).minY - b.place(0).minY) pt high, a character \(character) pt wide, the first at \(column - b.textLeft) pt, \(b.place(0).minY) pt from the top")
        let ns = b.editor.string as NSString
        let heights = (1...6).map { b.place(b.offset(ofLine: $0)).minY }
        say("line tops with other scripts: \(heights), text length \(ns.length)")
        b.close()
    }

    /// Requests for another layout pass while files open, grow and scroll.
    private static func layout() {
        let b = Bench(text: code(90))
        func asked(_ what: () -> Void) -> Int {
            var n = 0
            ConstraintStorm.watch = { n += 1 }
            what()
            b.settle(0.6)
            ConstraintStorm.watch = nil
            return n
        }
        let wider = asked { b.editor.insertText(code(1_200), replacementRange: NSRange(location: 0, length: 0)) }
        let open = asked { b.stage.path = "/tmp/demo/two.swift"; b.stage.text = code(50_000) }
        let size = asked { for w in stride(from: 900, through: 500, by: -40) { b.window.setContentSize(NSSize(width: w, height: 600)); b.settle(0.02) } }
        b.stage.wrap = true; b.settle(0.3)
        let wrapped = asked { for w in stride(from: 500, through: 900, by: 40) { b.window.setContentSize(NSSize(width: w, height: 600)); b.settle(0.02) } }
        let scroll = asked { for y in stride(from: 0, to: 30_000, by: 500) { b.editor.scroll(NSPoint(x: 0, y: y)); b.settle(0.01) } }
        let still = asked { spin(1) }
        say("layout requests: gutter widens \(wider), 50,000 lines open \(open), 11 widths \(size), 11 widths wrapped \(wrapped), 60 scrolls \(scroll), nothing happens \(still)")
        expect("a layout settles", still == 0 && max(wider, open) < 150, "\(wider) \(open) \(still)")
        b.close()
    }

    private static func commands() {
        let b = Bench(text: "a\nb\nc\n")
        MarvinBridge.shared.setSelectedFile("/tmp/demo/one.swift")
        b.editor.setSelectedRange(NSRange(location: 0, length: 0))
        b.type("x")
        EditorCommands.perform(.moveLineDown); b.settle()
        EditorCommands.perform(.moveLineDown); b.settle()
        expect("Move Line moves the line and selects it", b.stage.text == "b\nc\nxa\n" && b.editor.selectedRange() == NSRange(location: 4, length: 2), "\(b.stage.text.debugDescription) \(b.editor.selectedRange())")
        b.act("undo:")
        expect("one Undo for one move", b.stage.text == "b\nxa\nc\n", b.stage.text.debugDescription)
        b.act("undo:")
        expect("and one for the other", b.stage.text == "xa\nb\nc\n", b.stage.text.debugDescription)
        b.act("undo:")
        expect("then the typing before them", b.stage.text == "a\nb\nc\n", b.stage.text.debugDescription)
        EditorCommands.perform(.duplicate); b.settle()
        EditorCommands.perform(.toggleLineComment); b.settle()
        expect("Duplicate and Toggle Comment", b.stage.text.contains("// a"), b.stage.text.debugDescription)
        b.act("undo:"); b.act("undo:")
        b.open("/tmp/demo/two.swift", "f(a, [b])\n")
        b.editor.setSelectedRange(NSRange(location: 1, length: 0))
        EditorCommands.perform(.goToBracket); b.settle()
        expect("Go to Bracket", b.editor.selectedRange().location == 8, "\(b.editor.selectedRange())")
        b.editor.setSelectedRange(NSRange(location: 6, length: 0))
        EditorCommands.perform(.expandSelection); b.settle()
        let wide = b.editor.selectedRange()
        EditorCommands.perform(.shrinkSelection); b.settle()
        expect("Expand and Shrink Selection", wide.length > 0 && b.editor.selectedRange().length == 0, "\(wide) \(b.editor.selectedRange())")
        b.close()
    }

    /// The whole viewer with its header, against a stand-in for the engine.
    private static func wholeView() {
        let old = "first\r\nsecond\r\n"
        let sidecar = FixtureSidecar(port: ServerConfig.port) { method, path, query in
            switch (method, path) {
            case ("GET", "/api/files/content"):
                let wire: [String: Any] = ["path": query["path"] ?? "", "size": old.utf8.count, "mtime": 1_000, "maxSize": 4_194_304,
                                           "binary": false, "truncated": false, "content": old]
                return .json(String(decoding: (try? JSONSerialization.data(withJSONObject: wire)) ?? Data(), as: UTF8.self))
            case ("POST", "/api/files/write/save"):
                return .json(#"{"ok":true,"path":"one.txt","mtime":2000,"size":20}"#)
            default:
                return SurfaceRoutes.handle(method: method, path: path, query: query)
            }
        }
        guard sidecar?.start() == true else { expect("a free port for the stand-in", false); return }
        defer { sidecar?.stop() }
        let bridge = MarvinBridge.shared
        SurfaceFixtures.populateBridge(bridge)
        for f in bridge.openFiles { bridge.closeFile(f) }
        let file = "\(SurfaceFixtures.project)/one.txt"
        bridge.setSelectedFile(file)
        let host = NSHostingView(rootView: FileViewerView().environment(bridge))
        host.sizingOptions = []
        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.setFrame(NSRect(x: -12_000, y: -12_000, width: 800, height: 500), display: true)
        window.orderFront(nil)
        key = window
        spin(1.5)
        guard let editor = find(MarvinEditorTextView.self, in: host) else { expect("the viewer shows the editor", false); return }
        window.makeFirstResponder(editor)
        let model = FileViewerModel.shared
        expect("a file just opened is not modified", model.buffer(for: file)?.isDirty == false && editor.string == old)
        editor.setSelectedRange(NSRange(location: 5, length: 0))
        func send(_ characters: String, _ flags: NSEvent.ModifierFlags = [], code: UInt16 = 0) -> Bool {
            guard let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code) else { return false }
            if flags.contains(.command) { return host.performKeyEquivalent(with: event) }
            window.sendEvent(event)
            return true
        }
        _ = send("!")
        spin(0.3)
        expect("typing marks the file as modified", model.buffer(for: file)?.isDirty == true)
        expect("the status bar knows the caret", bridge.cursorRow == 1 && bridge.cursorCol == 7, "\(bridge.cursorRow):\(bridge.cursorCol)")
        _ = window.firstResponder?.tryToPerform(Selector(("undo:")), with: nil)
        spin(0.3)
        expect("Undo back to the saved text is not modified", model.buffer(for: file)?.isDirty == false, editor.string.debugDescription)
        _ = send("?")
        spin(0.3)
        let taken = send("s", .command, code: 1)
        spin(0.8)
        expect("Command-S saves", taken && model.buffer(for: file)?.isDirty == false && model.buffer(for: file)?.mtime == 2_000,
               "taken \(taken), \(String(describing: model.buffer(for: file)?.notice?.message))")
        expect("with the line endings of the file", model.buffer(for: file)?.originalContent == "first?\r\nsecond\r\n",
               model.buffer(for: file)?.originalContent.debugDescription ?? "")
        expect("and leaves the caret and the focus", editor.selectedRange().location == 6 && window.firstResponder === editor, "\(editor.selectedRange())")
        _ = window.firstResponder?.tryToPerform(Selector(("undo:")), with: nil)
        spin(0.3)
        expect("Undo still works after a save", model.buffer(for: file)?.content == old && model.buffer(for: file)?.isDirty == true)
        key = nil
        SurfaceSnapshot.discard(window)
    }

    // MARK: - Pictures

    private static func shoot(_ b: Bench, _ name: String) {
        b.window.displayIfNeeded()
        try? b.picture().representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent(name + ".png"))
    }

    private static func pictures() {
        for dark in [false, true] {
            let look = dark ? "dark" : "light"
            for (size, width) in [("wide", 1_000), ("narrow", 420)] as [(String, CGFloat)] {
                for wrap in [false, true] {
                    let long = "let sentence = \"" + String(repeating: "a long line that does not fit ", count: 8) + "\""
                    let b = Bench(width: width, height: 420, text: long + "\n" + code(9) + "\n\n.tint { color: #285232 }\n", dark: dark)
                    b.stage.wrap = wrap
                    b.stage.diff = [1: .modified, 2: .added, 3: .added, 7: .removed]
                    b.stage.diagnostics = [item(5, .error), item(10, .warning)]
                    b.editor.setSelectedRange(NSRange(location: b.offset(ofLine: 4), length: 20))
                    b.settle(0.4)
                    shoot(b, "small-\(look)-\(size)-wrap-\(wrap ? "on" : "off")")
                    b.close()
                }
            }
            let b = Bench(width: 1_000, height: 420, text: code(50_000) + "\n", dark: dark)
            b.stage.diff = [49_990: .added, 49_995: .modified, 20_000: .added, 30: .removed]
            b.editor.scrollRangeToVisible(NSRange(location: (b.editor.string as NSString).length, length: 0))
            b.settle(0.5)
            shoot(b, "long-\(look)-end")
            b.close()
        }
        say("pictures in \(out.path)")
    }

    // MARK: - How long things take

    private static func speed() {
        func memory() -> Double {
            var info = task_vm_info_data_t()
            var size = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
            let ok = withUnsafeMutablePointer(to: &info) {
                $0.withMemoryRebound(to: integer_t.self, capacity: Int(size)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &size) }
            }
            return ok == KERN_SUCCESS ? Double(info.phys_footprint) / 1_048_576 : 0
        }
        func ms(_ body: () -> Void) -> Double {
            let t = CACurrentMediaTime()
            // As the app does after each event.
            autoreleasepool { body() }
            return (CACurrentMediaTime() - t) * 1_000
        }
        func f(_ v: Double) -> String { String(format: "%.1f", v) }
        let oneLine = "let data = \"" + String(repeating: "0123456789abcdef", count: 65_536) + "\"\n"
        let files: [(String, String)] = [
            ("200 lines", code(200)), ("5,000 lines", code(5_000)), ("50,000 lines", code(50_000)), ("one line of 1 MB", oneLine),
        ]
        let only = ProcessInfo.processInfo.environment["MARVIN_EDITOR_FILE"]
        for (name, text) in files where only == nil || name.hasPrefix(only!) {
            for (wrap, path) in [(false, "/tmp/demo/big.swift"), (true, "/tmp/demo/big.swift"), (false, "/tmp/demo/big.none")] {
                autoreleasepool {
                    let b = Bench(width: 1_000, height: 800, text: "", path: "/tmp/demo/start.swift")
                    b.stage.wrap = wrap
                    b.settle(0.3)
                    let rep = b.host.bitmapImageRepForCachingDisplay(in: b.host.bounds)!
                    /// One turn of the app: the view is told, laid out, and drawn.
                    func frame() {
                        RunLoop.main.run(mode: .default, before: Date())
                        b.host.layoutSubtreeIfNeeded()
                        b.host.cacheDisplay(in: b.host.bounds, to: rep)
                    }
                    frame()
                    let empty = memory()
                    let open = ms { b.stage.path = path; b.stage.text = text; frame(); frame() }
                    let middle = (text as NSString).length / 2
                    b.editor.setSelectedRange(NSRange(location: middle, length: 0))
                    let jump = ms { b.editor.scrollRangeToVisible(NSRange(location: middle, length: 0)); frame() }
                    b.settle(0.4)
                    var keys: [Double] = []
                    for _ in 0..<15 {
                        keys.append(ms { b.editor.insertText("x", replacementRange: NSRange(location: NSNotFound, length: 0)); frame() })
                    }
                    keys.sort()
                    b.editor.scroll(.zero)
                    frame()
                    var steps: [Double] = []
                    let all = ms {
                        var y: CGFloat = 0
                        while y < b.editor.frame.height, steps.count < 1_500 {
                            steps.append(ms { b.editor.scroll(NSPoint(x: 0, y: y)); frame() })
                            y += 700
                        }
                        if !wrap, steps.count < 3 {
                            for x in stride(from: 0, to: min(b.editor.frame.width, 1_000_000), by: 20_000) {
                                steps.append(ms { b.editor.scroll(NSPoint(x: x, y: 0)); frame() })
                            }
                        }
                    }
                    let shown = steps.count
                    steps.sort()
                    let used = memory() - empty
                    say("\(name), \(path.hasSuffix("none") ? "plain" : "coloured"), wrap \(wrap ? "on" : "off"): open \(f(open)) ms, to the middle \(f(jump)) ms, a key \(f(keys[7])) ms (slowest \(f(keys.last!))), \(shown) scroll steps \(f(all)) ms (each \(f(steps[shown / 2])), slowest \(f(steps.last!))), memory \(f(used)) MB")
                    count += 1
                    b.close()
                }
            }
        }
    }
}
