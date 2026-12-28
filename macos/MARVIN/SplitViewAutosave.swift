// SplitViewAutosave — persist NSSplitView divider positions across
// launches, and ask for the thin divider style.
//
// SwiftUI's HSplitView / VSplitView give no API for either. Both are
// backed by an NSSplitView somewhere up the AppKit hierarchy of any
// child view, so a zero-size NSViewRepresentable placed in a pane's
// `.background` can walk `superview` until it finds it and configure
// it directly. The walk waits until the view is in a window: at
// makeNSView time the hierarchy isn't attached, and one runloop tick
// later it is not always attached either. A launch where that tick came
// too early neither restored the divider nor saved it.
//
// ## What NOT to do here (2026-08-29)
//
// A first attempt at a themed 1pt divider re-classed the live split view
// at runtime (`objc_allocateClassPair` subclass of SwiftUI's private
// NSSplitView subclass, overriding `dividerThickness` / `drawDivider`).
// It crashed the app at launch: the change tripped AppKit's
// update-constraints-loop breaker, and the ADR-0062 crash logger then
// segfaulted in `_typeName` on the re-classed view, which has no Swift
// type metadata. Don't re-class SwiftUI's views. If the system divider
// still looks wrong, the fix is a custom split container, not this.

import AppKit
import SwiftUI

@MainActor struct SplitViewAutosave: NSViewRepresentable {
    /// NSUserDefaults key under "NSSplitView Subview Frames <name>".
    /// Bump when the split's pane order or count changes — old
    /// frames don't apply to a new layout.
    let name: String
    /// How wide the first pane opens when there is no saved divider to restore:
    /// a first launch, or the pane shown again after it was hidden. SwiftUI does
    /// not read `idealWidth` there; it opened at 100 pt, which is collapsed.
    var leadingWidth: CGFloat? = nil
    /// Set once a saved first pane of 100 to 126 pt was put right. Earlier
    /// versions left it at those widths by themselves (100 at launch, 108 to
    /// 126 when shown again): collapsed, though nobody had closed it. Only
    /// once, because a user can drag it there too.
    static let repairedKey = "marvin.sidebarWidthRepaired.v1"

    /// The split view the walk found. Without it `updateNSView` queues a
    /// main-queue block on EVERY SwiftUI update, and a live pane drag produces
    /// one update per frame — hundreds of superview walks that can only ever
    /// reach the same answer.
    final class Coordinator {
        weak var split: NSSplitView?
        /// From when the pane appeared, before its first layout.
        let leadingWidth: CGFloat?
        init(leadingWidth: CGFloat?) { self.leadingWidth = leadingWidth }
    }

    func makeCoordinator() -> Coordinator { Coordinator(leadingWidth: leadingWidth) }

    func makeNSView(context: Context) -> NSView {
        let v = SplitAnchor()
        let coordinator = context.coordinator
        v.onWindow = { [weak v] in
            // A tick later: the other panes are not in the split view yet.
            DispatchQueue.main.async {
                if let v { attach(from: v, coordinator) }
            }
        }
        return v
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        // Some SwiftUI redraws rebuild the host views, so the tag can drop off
        // and the walk has to be repeatable — but only until it succeeds.
        guard context.coordinator.split == nil else { return }
        let coordinator = context.coordinator
        DispatchQueue.main.async {
            attach(from: nsView, coordinator)
        }
    }

    private final class SplitAnchor: NSView {
        var onWindow: (() -> Void)?
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window != nil { onWindow?() }
        }
    }

    /// Finds the enclosing `NSSplitView` and tags it, once.
    private func attach(from anchor: NSView, _ coordinator: Coordinator) {
        guard anchor.window != nil else { return }
        var current: NSView? = anchor.superview
        while let view = current {
            if let split = view as? NSSplitView {
                guard coordinator.split !== split else { return }
                coordinator.split = split
                let target = NSSplitView.AutosaveName(name)
                var restored = false
                if split.autosaveName != target {
                    let saved = UserDefaults.standard.array(forKey: "NSSplitView Subview Frames \(name)")
                    restored = saved?.count == split.arrangedSubviews.count
                    split.autosaveName = target
                }
                if let width = coordinator.leadingWidth {
                    let first = split.arrangedSubviews.first?.frame.width ?? 0
                    let damaged = !UserDefaults.standard.bool(forKey: Self.repairedKey) && (100...126).contains(first)
                    if !restored || damaged { split.setPosition(width, ofDividerAt: 0) }
                    UserDefaults.standard.set(true, forKey: Self.repairedKey)
                }
                // Do NOT touch `dividerStyle` here. SwiftUI's split view
                // re-applies its own style on every layout pass; writing
                // `.thin` from this hook (which runs on every SwiftUI
                // update) made the two reset each other — a relayout
                // ping-pong the ADR-0062 storm monitor caught at 150
                // invalidations / 0.5 s in the left pane on every launch
                // (2026-08-29, stack: SplitViewContentProvider →
                // _setDefaultKeyViewLoop → NSHostingView.updateSize →
                // setNeedsUpdate), and which tips AppKit's
                // update-constraints breaker on larger windows. The
                // divider stays whatever SwiftUI draws.
                return
            }
            current = view.superview
        }
    }
}

/// Reach the enclosing `NSSplitView` from a SwiftUI subtree and re-open a pane
/// that has been dragged shut.
///
/// The activity rail survives a collapse (that is the point — it is the thing
/// you click to come back), but clicking it only changed the selected tab: the
/// tab was switching behind a zero-width pane. Antigravity re-opens the sidebar
/// on that click, so MARVIN does too.
///
/// SwiftUI exposes no handle on the `NSSplitView` its `HSplitView` is built
/// from, so this walks up from any `NSView` in the pane — the rail's own hit
/// layer, which is already an `NSView` — exactly like `SplitViewAutosave`
/// finds the split view it tags.
enum SplitPaneResizer {
    /// Re-open the pane containing `anchor` if it is currently narrower than
    /// `threshold`. No-op when the pane is already open, so the rail's click
    /// stays a plain tab switch in the normal case.
    static func expandIfCollapsed(
        from anchor: NSView,
        restoreTo width: CGFloat,
        threshold: CGFloat
    ) {
        // The arranged subview is the child of the split view, several hosting
        // layers above the anchor.
        var pane: NSView = anchor
        while let parent = pane.superview {
            if let split = parent as? NSSplitView {
                guard let index = split.arrangedSubviews.firstIndex(of: pane) else { return }
                guard pane.frame.width < threshold else { return }
                // Divider N sits after arranged subview N, so its position IS
                // the trailing edge of that pane — for pane 0 that's its width.
                split.setPosition(width, ofDividerAt: index)
                return
            }
            pane = parent
        }
    }
}
