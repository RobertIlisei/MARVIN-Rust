// EditorTextView — the editor's text view: AppKit's own NSTextView, set up for
// code, in a scroll view with its gutter.
//
// ## Why TextKit 1
//
// Measured on plain text views, drawn off-screen (ADR-0160). Typing in the
// middle of 50,000 unwrapped lines: 7 ms a key with TextKit 1, 105 ms with
// TextKit 2; opening them 25 ms against 860; one line of 1 MB holds 180 MB
// against 1,084. TextKit 1 lays out only what is looked at
// (`allowsNonContiguousLayout`), says where any line is, and keeps colours in
// the layout manager (temporary attributes): they are not in the text, not in
// the undo history and never an edit.
//
// The view is made with TextKit 1 from the start. An NSTextView that began with
// TextKit 2 changes over by itself the moment someone reads `layoutManager`.

import AppKit
import MARVINLogic

final class MarvinEditorTextView: NSTextView, @preconcurrency NSTextStorageDelegate {
    /// Set by the representable's coordinator. Nil disables the actions rather
    /// than showing menu items that would silently no-op.
    weak var aiTarget: AnyObject?

    /// The editor's own history. The window's would also hold what was typed in
    /// other fields, and outlive the file.
    let history = UndoManager()

    private(set) var lines = EditorLines()
    weak var gutter: EditorGutter?
    /// What the edit in progress put in, for `didChangeText`.
    private var inserted: NSRange?
    /// What waits until the view has a size: a place in the text cannot be shown
    /// before that.
    private var waiting: [() -> Void] = []
    private var wraps = false

    static let codeFont = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)
    static let lineHeight = NSLayoutManager().defaultLineHeight(for: codeFont)

    /// Every line is as high as a line of code, also one with an emoji or with
    /// Chinese in it. A tab is four characters wide, so it lines up with four
    /// spaces; AppKit's own tab stops end after twelve, and the next tab would
    /// begin a new line.
    private static let codeStyle: NSParagraphStyle = {
        let style = NSMutableParagraphStyle()
        style.minimumLineHeight = lineHeight
        style.maximumLineHeight = lineHeight
        style.tabStops = []
        style.defaultTabInterval = 4 * codeFont.maximumAdvancement.width
        return style
    }()

    static func inScrollView() -> (NSScrollView, MarvinEditorTextView) {
        let textView = MarvinEditorTextView(usingTextLayoutManager: false)
        textView.setUp()
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 400, height: 400))
        scroll.hasVerticalScroller = true
        scroll.borderType = .noBorder
        scroll.documentView = textView
        let gutter = EditorGutter(textView: textView, in: scroll)
        scroll.verticalRulerView = gutter
        scroll.hasVerticalRuler = true
        scroll.rulersVisible = true
        textView.gutter = gutter
        gutter.fit()
        scroll.contentView.postsFrameChangedNotifications = true
        NotificationCenter.default.addObserver(
            textView, selector: #selector(fillWidth), name: NSView.frameDidChangeNotification, object: scroll.contentView)
        return (scroll, textView)
    }

    private func setUp() {
        // Before anything that belongs to rich text: this turns that off.
        isRichText = false
        importsGraphics = false
        usesFontPanel = false
        usesRuler = false
        allowsUndo = true
        // The file holds what was typed: nothing is corrected, replaced, completed
        // or linked.
        smartInsertDeleteEnabled = false
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        isAutomaticLinkDetectionEnabled = false
        isAutomaticDataDetectionEnabled = false
        isAutomaticTextCompletionEnabled = false
        isContinuousSpellCheckingEnabled = false
        isGrammarCheckingEnabled = false
        inlinePredictionType = .no
        if #available(macOS 15.0, *) {
            mathExpressionCompletionType = .no
            writingToolsBehavior = .none
        }
        // Find-in-file (⌘F): the text view brings its find bar along, and
        // `FindCommands` (MARVINApp.swift) calls it. Incremental searching marks
        // matches as you type, not only on Enter.
        usesFindBar = true
        isIncrementalSearchingEnabled = true

        font = Self.codeFont
        textColor = .labelColor
        backgroundColor = .textBackgroundColor
        defaultParagraphStyle = Self.codeStyle
        typingAttributes = Self.codeAttributes
        setAccessibilityLabel("Text Editor")

        layoutManager?.allowsNonContiguousLayout = true
        textContainer?.widthTracksTextView = false
        textStorage?.delegate = self
        isVerticallyResizable = true
        maxSize = NSSize(width: Self.endless, height: Self.endless)
    }

    private static let codeAttributes: [NSAttributedString.Key: Any] = [
        .font: codeFont, .foregroundColor: NSColor.labelColor, .paragraphStyle: codeStyle,
    ]
    private static let endless: CGFloat = 10_000_000

    // MARK: - The text

    /// Another file, or another version of this one. What was typed before is
    /// not part of it: its history ends here.
    func replaceAll(with text: String, at place: Place) {
        breakUndoCoalescing()
        typingAttributes = Self.codeAttributes
        string = text
        history.removeAllActions()
        inserted = nil
        gutter?.fit()
        waiting = []
        whenShown { [unowned self] in
            // Laid out once as a whole, the text has its real height. Without that
            // it is estimated, by half too low at times: the scroll bar jumps, and
            // so does the text, each time more of it is looked at.
            if let textContainer { layoutManager?.ensureLayout(for: textContainer) }
            go(to: place)
        }
    }

    private func whenShown(_ body: @escaping () -> Void) {
        let room = enclosingScrollView?.contentSize ?? .zero
        if waiting.isEmpty, window != nil, room.width > 0, room.height > 0 { body() } else { waiting.append(body) }
    }

    override func viewWillDraw() {
        let bodies = waiting
        waiting = []
        bodies.forEach { $0() }
        super.viewWillDraw()
    }

    /// A copy in Swift's own form. What `string` hands out is read through
    /// AppKit's buffer, character by character, each time somebody compares it.
    var text: String {
        var text = string
        text.makeContiguousUTF8()
        return text
    }

    func textStorage(_ storage: NSTextStorage, didProcessEditing mask: NSTextStorageEditActions,
                     range: NSRange, changeInLength delta: Int) {
        guard mask.contains(.editedCharacters) else { return }
        // `mutableString` is the text itself; `string` would copy it for each key.
        lines.follow(storage.mutableString, edited: range, delta: delta)
        inserted = range
    }

    override func didChangeText() {
        // New characters have the colour of the ones they were typed after, until
        // the file is coloured again.
        if let inserted, inserted.length > 0, inserted.location > 0,
           let colour = layoutManager?.temporaryAttribute(.foregroundColor, atCharacterIndex: inserted.location - 1, effectiveRange: nil) {
            layoutManager?.addTemporaryAttributes([.foregroundColor: colour], forCharacterRange: inserted)
        }
        inserted = nil
        gutter?.fit()
        super.didChangeText()
    }

    /// Text only. AppKit's list has files too, and would type their paths.
    override var acceptableDragTypes: [NSPasteboard.PasteboardType] { [.string] }

    // MARK: - Lines

    /// Where a line is, from its first row to its last when it wraps.
    func rect(ofLine line: Int) -> NSRect {
        guard let layoutManager, let textContainer else { return .zero }
        let start = lines.start(of: line), length = textStorage?.length ?? 0
        var rect: NSRect
        if start < length {
            let end = line < lines.count ? lines.start(of: line + 1) : length
            func row(_ offset: Int) -> NSRect {
                layoutManager.lineFragmentRect(forGlyphAt: layoutManager.glyphIndexForCharacter(at: offset), effectiveRange: nil)
            }
            rect = row(start).union(row(end - 1))
        } else {
            // The empty line after the last line break has no characters.
            layoutManager.ensureLayout(forCharacterRange: NSRange(location: max(length - 1, 0), length: min(length, 1)))
            rect = layoutManager.extraLineFragmentRect
            if rect.height == 0 { rect = NSRect(x: 0, y: layoutManager.usedRect(for: textContainer).maxY, width: 1, height: Self.lineHeight) }
        }
        return rect.offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
    }

    /// Puts the caret at the start of a line and shows it with a few lines around
    /// it, so that it is not jammed against an edge.
    func go(toLine line: Int) {
        whenShown { [unowned self] in
            setSelectedRange(NSRange(location: lines.start(of: line), length: 0))
            let top = exactTop(ofLine: line), around = 4 * Self.lineHeight
            scrollToVisible(NSRect(x: 0, y: max(0, top - around), width: 1, height: Self.lineHeight + 2 * around))
        }
    }

    /// With everything above the line laid out, where it is and not where it may be.
    private func exactTop(ofLine line: Int) -> CGFloat {
        let end = line < lines.count ? lines.start(of: line + 1) : textStorage?.length ?? 0
        layoutManager?.ensureLayout(forCharacterRange: NSRange(location: 0, length: end))
        return rect(ofLine: line).minY
    }

    /// What is selected, and what is at the top left: a line and how far it is
    /// scrolled. A height alone means another line once the text wraps differently.
    struct Place: Equatable {
        var selection = NSRange(location: 0, length: 0)
        var line = 1
        var offset = NSPoint.zero
    }

    /// Nil as long as the view waits to go to one.
    var place: Place? {
        guard waiting.isEmpty, let clip = enclosingScrollView?.contentView, let layoutManager, let textContainer else { return nil }
        let top = NSPoint(x: clip.bounds.minX + clip.contentInsets.left, y: clip.bounds.minY + clip.contentInsets.top)
        let first = layoutManager.glyphIndex(for: NSPoint(x: 0, y: top.y - textContainerOrigin.y), in: textContainer)
        let line = lines.line(at: layoutManager.characterIndexForGlyph(at: first))
        return Place(selection: selectedRange(), line: line, offset: NSPoint(x: top.x, y: top.y - rect(ofLine: line).minY))
    }

    /// The text may have become shorter since.
    private func go(to place: Place) {
        let length = textStorage?.length ?? 0
        let start = min(place.selection.location, length)
        let selection = NSRange(location: start, length: min(place.selection.length, length - start))
        if selection != selectedRange() { setSelectedRange(selection) }
        // Gutter and find bar can lie over the clip view: what is at its own top
        // left is under them.
        let covered = enclosingScrollView?.contentView.contentInsets ?? NSEdgeInsets()
        scroll(NSPoint(x: place.offset.x - covered.left, y: exactTop(ofLine: place.line) + place.offset.y - covered.top))
    }

    /// Soft wrap: the lines are as wide as the view, or as wide as they are.
    func wrap(_ on: Bool) {
        var here = place
        wraps = on
        enclosingScrollView?.hasHorizontalScroller = !on
        isHorizontallyResizable = !on
        fitLines()
        fillWidth()
        here?.offset = .zero
        if let here { go(to: here) }
    }

    /// As wide as the place beside the gutter, or wider when a line is. Set to that
    /// width and not resized along with it: a width that once was 0 would stay
    /// wrong by the gutter's.
    @objc func fillWidth() {
        guard let clip = enclosingScrollView?.contentView else { return }
        let width = clip.bounds.width - clip.contentInsets.left - clip.contentInsets.right
        guard width > 0 else { return }
        minSize = NSSize(width: width, height: 0)
        if wraps { setFrameSize(NSSize(width: width, height: frame.height)) }
        sizeToFit()
        // AppKit moves a view that becomes narrower than its gutter aside.
        setFrameOrigin(.zero)
    }

    override func setFrameSize(_ size: NSSize) {
        // Wrapped anew, the lines are at other heights: the one at the top stays there.
        let here = wraps && size.width != frame.width ? place : nil
        super.setFrameSize(size)
        fitLines()
        if let here { go(to: here) }
    }

    /// Done here and not by `widthTracksTextView`, which does it at a later time:
    /// the line at the top would be looked up in the old layout.
    private func fitLines() {
        let size = NSSize(width: wraps ? frame.width : Self.endless, height: .greatestFiniteMagnitude)
        if let textContainer, textContainer.size != size { textContainer.size = size }
    }

    // MARK: - Find

    /// The find bar lies over the text, too. Opened at the top of the file, it
    /// would hide the first lines until somebody scrolls further up than the top.
    override func performTextFinderAction(_ sender: Any?) {
        guard let scroll = enclosingScrollView else { return }
        let clip = scroll.contentView, covered = clip.contentInsets.top
        let wasAtTop = clip.bounds.minY <= -covered
        super.performTextFinderAction(sender)
        scroll.tile()
        if wasAtTop, clip.contentInsets.top != covered { self.scroll(NSPoint(x: clip.bounds.minX, y: -clip.contentInsets.top)) }
    }

    // MARK: - Context menu

    /// Cut, Copy, Paste and Select All, then MARVIN's AI actions.
    ///
    /// AppKit's own menu is made for prose. It can turn on automatic quotes and
    /// spelling corrections and turn the text on its side, so only what fits code
    /// is taken from it.
    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = super.menu(for: event) ?? NSMenu()
        let wanted = [#selector(cut(_:)), #selector(copy(_:)), #selector(paste(_:))]
        menu.items = menu.items.filter { $0.action.map(wanted.contains) ?? false }
        menu.addItem(.separator())
        menu.addItem(withTitle: "Select All", action: #selector(selectAll(_:)), keyEquivalent: "")
        guard let aiTarget else { return menu }
        menu.addItem(.separator())
        let selectors: [EditorAIAction: Selector] = [
            .explain:   #selector(FileViewerNSView.Coordinator.marvinExplain(_:)),
            .review:    #selector(FileViewerNSView.Coordinator.marvinReview(_:)),
            .docstring: #selector(FileViewerNSView.Coordinator.marvinDocstring(_:)),
            .addToChat: #selector(FileViewerNSView.Coordinator.marvinAddToChat(_:)),
        ]
        for action in EditorAIAction.allCases {
            guard let sel = selectors[action] else { continue }
            let item = NSMenuItem(title: action.title, action: sel, keyEquivalent: "")
            item.target = aiTarget
            menu.addItem(item)
        }
        return menu
    }
}
