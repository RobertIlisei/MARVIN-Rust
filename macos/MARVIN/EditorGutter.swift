// EditorGutter — the line numbers, and beside them a 3 pt strip that marks each
// changed line: green (added), hatched amber (modified), a small red pip
// (something was removed here).
//
// Everything is drawn from the text view's own layout, for the lines that are in
// view and only for those, so numbers, marks and text cannot drift apart, with
// wrap on or off.
//
// The width follows the number of lines in the file, never what is in view: a
// gutter that grows while it is drawn moves the text, which is laid out again,
// which draws the gutter.

import AppKit
import MARVINLogic

final class EditorGutter: NSRulerView {
    var diffLines: [Int: DiffLineStatus] = [:] {
        didSet { needsDisplay = true }
    }

    private weak var textView: MarvinEditorTextView?

    private static let stripWidth: CGFloat = 3
    private static let leadingInset: CGFloat = 8
    /// Room for the strip and a gap to the text that can be seen.
    private static let trailingInset: CGFloat = stripWidth + 7

    init(textView: MarvinEditorTextView, in scroll: NSScrollView) {
        self.textView = textView
        super.init(scrollView: scroll, orientation: .verticalRuler)
        clientView = textView
        reservedThicknessForMarkers = 0
        reservedThicknessForAccessoryView = 0
        // Since macOS 14 a view draws outside of its bounds unless it says so: the
        // gutter would go over the text and the header above it.
        clipsToBounds = true
        let center = NotificationCenter.default
        scroll.contentView.postsBoundsChangedNotifications = true
        center.addObserver(self, selector: #selector(redraw), name: NSView.boundsDidChangeNotification, object: scroll.contentView)
        textView.postsFrameChangedNotifications = true
        center.addObserver(self, selector: #selector(redraw), name: NSView.frameDidChangeNotification, object: textView)
    }

    @available(*, unavailable)
    required init(coder: NSCoder) { fatalError("not supported") }

    @objc private func redraw() { needsDisplay = true }

    /// As wide as the file's last line number.
    func fit() {
        needsDisplay = true
        guard let textView else { return }
        let digits = max(2, String(textView.lines.count).count)
        let number = String(repeating: "0", count: digits) as NSString
        let needed = ceil(number.size(withAttributes: [.font: MarvinEditorTextView.codeFont]).width) + Self.leadingInset + Self.trailingInset
        guard ruleThickness != needed else { return }
        ruleThickness = needed
        scrollView?.tile()
        textView.fillWidth()
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.textBackgroundColor.setFill()
        bounds.fill()
        NSColor.separatorColor.setFill()
        NSRect(x: bounds.maxX - 1, y: bounds.minY, width: 1, height: bounds.height).fill()

        guard let textView, let layoutManager = textView.layoutManager, let container = textView.textContainer else { return }
        let inView = textView.visibleRect
        let glyphs = layoutManager.glyphRange(
            forBoundingRect: inView.offsetBy(dx: -textView.textContainerOrigin.x, dy: -textView.textContainerOrigin.y), in: container)
        let attributes: [NSAttributedString.Key: Any] = [
            .font: MarvinEditorTextView.codeFont, .foregroundColor: NSColor.secondaryLabelColor,
        ]
        var line = textView.lines.line(at: layoutManager.characterIndexForGlyph(at: glyphs.location))
        while line <= textView.lines.count {
            let rect = convert(textView.rect(ofLine: line), from: textView)
            if rect.minY >= bounds.maxY { break }
            let number = String(line) as NSString
            number.draw(at: NSPoint(x: bounds.maxX - Self.trailingInset - number.size(withAttributes: attributes).width, y: rect.minY),
                        withAttributes: attributes)
            if let status = diffLines[line] { mark(status, minY: rect.minY, height: rect.height) }
            line += 1
        }
    }

    private func mark(_ status: DiffLineStatus, minY: CGFloat, height: CGFloat) {
        let x = bounds.maxX - Self.stripWidth
        switch status {
        case .added:
            MarvinTheme.successNSColor.setFill()
            NSRect(x: x, y: minY, width: Self.stripWidth, height: height).fill()
        case .modified:
            // Hatched, so a changed line differs from an added one by shape
            // and not only by hue: 2pt on, 2pt off down the line (audit K6).
            MarvinTheme.warningNSColor.setFill()
            for y in stride(from: minY, to: minY + height, by: 4) {
                NSRect(x: x, y: y, width: Self.stripWidth, height: min(2, minY + height - y)).fill()
            }
        case .removed:
            // Small triangular pip at the line's top edge for deletions.
            MarvinTheme.dangerNSColor.setFill()
            let pip = NSBezierPath()
            pip.move(to: NSPoint(x: x, y: minY - 1))
            pip.line(to: NSPoint(x: x + Self.stripWidth, y: minY - 1))
            pip.line(to: NSPoint(x: x + Self.stripWidth / 2, y: minY + 3))
            pip.close()
            pip.fill()
        }
    }
}
