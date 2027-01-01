// SheetKit — the layout every sheet and popover shares, the status badge, and
// the one elevated surface (ADR-0149).
//
// Each sheet wrote its own header font, padding and button row; sixteen of them
// disagreed. These are thin containers over native controls: buttons stay
// native, default and cancel actions stay with the caller.

import AppKit
import SwiftUI

/// A sheet's title block: an optional symbol, the title, one explanation.
@MainActor struct MarvinSheetHeader: View {
    let title: String
    var symbol: String? = nil
    var tint: Color = MarvinTheme.textMuted
    var message: String? = nil

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
            if let symbol {
                Image(systemName: symbol)
                    .font(.system(size: MarvinIcon.large))
                    .foregroundStyle(tint)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Text(title)
                    .font(MarvinFont.title)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if let message {
                    Text(message)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }
}

/// A sheet's button row: an optional note or secondary control on the left,
/// Cancel then the primary action on the right.
@MainActor struct MarvinSheetFooter<Leading: View, Actions: View>: View {
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var actions: () -> Actions

    var body: some View {
        HStack(spacing: MarvinSpace.m) {
            leading()
            Spacer(minLength: MarvinSpace.m)
            actions()
        }
    }
}

extension MarvinSheetFooter where Leading == EmptyView {
    init(@ViewBuilder actions: @escaping () -> Actions) {
        self.init(leading: { EmptyView() }, actions: actions)
    }
}

/// The heading of a section inside a popover, a sheet or a settings block.
@MainActor struct MarvinSectionLabel: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text)
            .font(MarvinFont.detail.weight(.semibold))
            .foregroundStyle(MarvinTheme.textMuted)
            .accessibilityAddTraits(.isHeader)
    }
}

/// A short status word or a count in a tinted capsule.
@MainActor struct MarvinBadge: View {
    let text: String
    var tint: Color = MarvinTheme.textMuted

    var body: some View {
        Text(text)
            .font(MarvinFont.detail.weight(.medium).monospacedDigit())
            .foregroundStyle(MarvinTheme.onWash(tint))
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, MarvinSpace.s)
            .padding(.vertical, 1)
            .background(tint.opacity(0.14), in: Capsule())
    }
}

extension View {
    /// The padding and width of a sheet.
    func marvinSheet(width: CGFloat) -> some View {
        padding(MarvinSpace.sheet).frame(width: width, alignment: .leading)
    }

    /// For a `TextEditor`: no empty grey track while the text fits. With "Show
    /// scroll bars: Always", or a mouse, it draws one from the start.
    func hidesIdleScroller() -> some View { background(IdleScrollerHider()) }

    /// The padding and width of a popover.
    func marvinPopover(width: CGFloat) -> some View {
        padding(MarvinSpace.l).frame(width: width, alignment: .leading)
    }

    /// A panel that floats over content inside the window (a completion list).
    func marvinFloating() -> some View {
        background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.panel, style: .continuous)
                .fill(MarvinTheme.elevated)
                .shadow(color: .black.opacity(0.22), radius: 10, y: 4)
        )
        .overlay(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.panel, style: .continuous)
                .strokeBorder(MarvinTheme.controlBorder.opacity(0.5), lineWidth: 0.5)
        )
    }
}

/// SwiftUI has no word for this: `.scrollIndicators(.never)` also takes the bar
/// of a long text away. This view lies behind the editor and sets AppKit's own switch.
private struct IdleScrollerHider: NSViewRepresentable {
    final class Behind: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            reach()
        }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        /// A turn later: the editor beside it is not in the window yet.
        func reach() {
            DispatchQueue.main.async { [weak self] in
                guard let self, let root = self.window?.contentView else { return }
                let here = self.convert(NSPoint(x: self.bounds.midX, y: self.bounds.midY), to: nil)
                Self.editors(in: root).first { $0.convert($0.bounds, to: nil).contains(here) }?.autohidesScrollers = true
            }
        }

        private static func editors(in view: NSView) -> [NSScrollView] {
            if let scroll = view as? NSScrollView, scroll.documentView is NSTextView { return [scroll] }
            return view.subviews.flatMap(editors)
        }
    }

    func makeNSView(context: Context) -> Behind { Behind() }
    func updateNSView(_ view: Behind, context: Context) { view.reach() }
}

/// Gives the scroll view it lies in a bar that floats over the text, whatever
/// the system setting says. A bar that takes room makes the lines break again.
/// It has no size and never takes part in a layout: put it in the background of
/// the content with a frame of zero.
struct FloatingScrollBar: NSViewRepresentable {
    final class Anchor: NSView {
        private var heard: NSObjectProtocol?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let heard { NotificationCenter.default.removeObserver(heard) }
            heard = nil
            guard window != nil else { return }
            reach()
            // AppKit gives every scroll view the system's bar again after a change of the setting.
            heard = NotificationCenter.default.addObserver(
                forName: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil, queue: .main
            ) { [weak self] _ in
                DispatchQueue.main.async { self?.reach() }
            }
        }

        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            reach()
        }

        func reach() {
            guard let scroll = enclosingScrollView else { return }
            let dark = effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            FileViewerNSView.applyScrollerStyle(to: scroll, isDark: dark)
            Self.hold(scroll)
        }

        nonisolated(unsafe) private static var holds = 0

        /// A SwiftUI list gives its scroll view the system's bar at every update.
        /// Taken back at once, before a layout sees it. Kept by the scroll view:
        /// this view goes when the row it lies in is scrolled away.
        private static func hold(_ scroll: NSScrollView) {
            guard objc_getAssociatedObject(scroll, &holds) == nil else { return }
            let watch = scroll.observe(\.scrollerStyle) { scroll, _ in
                MainActor.assumeIsolated {
                    if scroll.scrollerStyle != .overlay { scroll.scrollerStyle = .overlay }
                }
            }
            objc_setAssociatedObject(scroll, &holds, watch, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        }
    }

    func makeNSView(context: Context) -> Anchor { Anchor() }
    func updateNSView(_ view: Anchor, context: Context) { view.reach() }
}

/// The search field at the top of a palette (Quick Open, symbols, tasks,
/// commands): one height, one clear button.
@MainActor struct PaletteSearchBar: View {
    let symbol: String
    let prompt: String
    @Binding var text: String
    var focused: FocusState<Bool>.Binding
    var busy = false
    var onSubmit: () -> Void

    var body: some View {
        HStack(spacing: MarvinSpace.m) {
            Image(systemName: symbol)
                .font(.system(size: MarvinIcon.regular))
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(width: 16)
                .accessibilityHidden(true)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .font(MarvinFont.body)
                .focused(focused)
                .onSubmit(onSubmit)
            if busy {
                ProgressView().controlSize(.small)
                    .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
            } else {
                Button { text = "" } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(MarvinTheme.textMuted)
                        .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .help("Clear search")
                .accessibilityLabel("Clear search")
                // Kept in place while empty, so the field does not jump.
                .opacity(text.isEmpty ? 0 : 1)
                .disabled(text.isEmpty)
                .accessibilityHidden(text.isEmpty)
            }
        }
        .padding(.leading, MarvinSpace.l)
        .padding(.trailing, MarvinSpace.m)
        .padding(.vertical, MarvinSpace.s)
        .background(MarvinTheme.elevated)
    }
}

/// The count and the keys, under a palette's list.
@MainActor struct PaletteFooter: View {
    let count: String
    let keys: String

    var body: some View {
        HStack {
            Text(count)
            Spacer()
            Text(keys)
        }
        .font(MarvinFont.detail)
        .foregroundStyle(MarvinTheme.textMuted)
        .padding(.horizontal, MarvinSpace.l)
        .padding(.vertical, MarvinSpace.s)
        .background(MarvinTheme.elevated)
    }
}

/// What a palette shows in place of its list.
@MainActor struct PaletteMessage: View {
    let symbol: String
    let headline: String
    var detail: String? = nil
    var tint: Color = MarvinTheme.textMuted
    var retry: (() -> Void)? = nil

    var body: some View {
        VStack(spacing: MarvinSpace.m) {
            Image(systemName: symbol)
                .font(.system(size: MarvinIcon.hero, weight: .light))
                .foregroundStyle(tint)
                .accessibilityHidden(true)
            Text(headline)
                .font(MarvinFont.headline)
            if let detail {
                Text(detail)
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let retry {
                Button("Retry", action: retry)
            }
        }
        .multilineTextAlignment(.center)
        .padding(MarvinSpace.xxl)
        .frame(maxWidth: .infinity)
        .frame(height: 240)
    }
}
