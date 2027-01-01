// PanelWindow — a window of its own beside the main one, for the Project
// Backlog and the Plans: title bar, movable, full screen, in the Window menu,
// never in the way of the main window. There is one of each; asking for it
// again brings it to the front.
//
// The window is AppKit's, its content SwiftUI's. The content has no say in the
// window's size (`sizingOptions`): it lays itself out in what it gets, and the
// smallest size is the window's alone. That is what holds the minimum and
// keeps the layout from feeding back into the window while an edge is dragged.
//
// Where it opens is `MARVINLogic.PanelFrame`.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor
final class PanelWindow: NSObject, NSWindowDelegate {
    static let backlog = PanelWindow("backlog", ideal: BacklogWindowLayout.ideal, least: BacklogWindowLayout.least) {
        AnyView(BacklogWindowContent())
    }
    static let plans = PanelWindow("plans", ideal: CGSize(width: 720, height: 600), least: CGSize(width: 480, height: 320)) {
        AnyView(PlansWindowContent())
    }

    /// Set by the window check only: a screen nobody has. The windows open there,
    /// and AppKit does not pull them back into view.
    static var stage: CGRect?

    /// The usable part of every screen, the main one first.
    private static var screens: [CGRect] { stage.map { [$0] } ?? NSScreen.screens.map(\.visibleFrame) }

    /// Is this one of them? The main window is looked up among all windows.
    static func isPanel(_ window: NSWindow) -> Bool { window is FlooredWindow }

    let name: String
    private let ideal: CGSize
    private let least: CGSize
    private let content: () -> AnyView
    private(set) var window: NSWindow?
    private var changesFullScreen = false

    init(_ name: String, ideal: CGSize, least: CGSize, content: @escaping () -> AnyView) {
        (self.name, self.ideal, self.least, self.content) = (name, ideal, least, content)
    }

    private var frameKey: String { "marvin.\(name).windowFrame" }

    /// Opens the window, or brings the open one to the front.
    func show() {
        let window = window ?? make()
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
    }

    func close() { window?.close() }

    func retitle(_ title: String) {
        window?.title = title
    }

    private func make() -> NSWindow {
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let window = FlooredWindow(contentRect: CGRect(origin: .zero, size: ideal), styleMask: style, backing: .buffered, defer: true)
        window.identifier = NSUserInterfaceItemIdentifier("marvin-\(name)")
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.tabbingMode = .disallowed
        window.collectionBehavior = [.fullScreenPrimary]
        // One flat surface with the content, as in the main window.
        window.titlebarAppearsTransparent = true
        window.backgroundColor = MarvinTheme.backgroundNSColor
        window.contentMinSize = least
        window.floor = window.frameRect(forContentRect: CGRect(origin: .zero, size: least)).size
        window.delegate = self
        // Before its content, which sets the title.
        self.window = window
        let host = NSHostingView(rootView: content())
        host.sizingOptions = []
        window.contentView = host
        let main = NSApp.windows.first { $0.isVisible && MainWindowFocus.isMainCandidate($0) }
        window.setFrame(PanelFrame.opening(saved: UserDefaults.standard.string(forKey: frameKey), screens: Self.screens,
                                           over: main?.frame, ideal: ideal, least: window.floor), display: false)
        return window
    }

    // MARK: - Remembering

    private var resting: Task<Void, Never>?

    /// Once the window rests. A write per step of a move or a resize would draw
    /// everything again that reads a preference.
    private func rememberSoon() {
        resting?.cancel()
        resting = Task {
            try? await Task.sleep(for: .milliseconds(300))
            if !Task.isCancelled { remember() }
        }
    }

    private func remember() {
        resting?.cancel()
        guard let window, !changesFullScreen, !window.styleMask.contains(.fullScreen) else { return }
        UserDefaults.standard.set(PanelFrame.encode(window.frame), forKey: frameKey)
    }

    func windowDidMove(_ notification: Notification) { rememberSoon() }
    func windowDidEndLiveResize(_ notification: Notification) { remember() }
    func windowDidResize(_ notification: Notification) {
        if window?.inLiveResize == false { rememberSoon() }
    }
    /// A move just before is kept: the place is not written again until it is back.
    func windowWillEnterFullScreen(_ notification: Notification) { remember(); changesFullScreen = true }
    func windowDidExitFullScreen(_ notification: Notification) { changesFullScreen = false; rememberSoon() }
    func windowDidFailToEnterFullScreen(_ window: NSWindow) { changesFullScreen = false }

    func windowWillClose(_ notification: Notification) {
        remember()
        changesFullScreen = false
        // The content goes with the window: a text in the making is saved when
        // its view leaves, and the next opening starts fresh.
        let closing = window
        window = nil
        closing?.delegate = nil
        closing?.contentView = nil
    }
}

/// A window whose smallest size holds for everyone who sets its frame. AppKit's
/// `contentMinSize` holds only for the person who drags an edge.
@MainActor private final class FlooredWindow: NSWindow {
    var floor = CGSize.zero

    override func setFrame(_ frameRect: NSRect, display flag: Bool) {
        super.setFrame(PanelFrame.held(frameRect, least: floor, from: frame), display: flag)
    }

    /// AppKit gives the first click in a window that is not key to the window
    /// alone, and out of sight none ever is.
    override var isKeyWindow: Bool { PanelWindow.stage != nil || super.isKeyWindow }

    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect {
        PanelWindow.stage == nil ? super.constrainFrameRect(frameRect, to: screen) : frameRect
    }
}

/// What both windows have in common: the colours of the app, the title, and Esc
/// and Cmd-W, wherever the focus is.
@MainActor struct PanelWindowBody<Content: View>: View {
    let panel: PanelWindow
    let title: String
    @ViewBuilder let content: Content
    @State private var bridge = MarvinBridge.shared

    private var fullTitle: String { bridge.projectName.map { "\(title) \u{2014} \($0)" } ?? title }

    var body: some View {
        VStack(spacing: 0) {
            MarvinDivider()
            content.frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity)
        }
        .background(MarvinTheme.panel)
        .background {
            VStack {
                Button("Close") { panel.close() }.keyboardShortcut("w", modifiers: .command)
                Button("Close") { panel.close() }.keyboardShortcut(.cancelAction)
            }
            .opacity(0).frame(width: 0, height: 0).accessibilityHidden(true)
        }
        .environment(bridge)
        .preferredColorScheme(bridge.preferredColorScheme)
        .onChange(of: fullTitle, initial: true) { panel.retitle(fullTitle) }
    }
}

/// What the two windows ask of the chat, and the chat of them. A request waits
/// here until its reader is there: the main window may have been closed.
@MainActor @Observable
final class PanelRequests {
    static let shared = PanelRequests()

    struct Promotion: Equatable {
        let item: BacklogItem
        let workDir: String
    }

    /// Show what waits for a decision.
    var review = false
    /// Start work on this item in the chat that is open.
    var promotion: Promotion?
    /// Go on with the active plan.
    var continuesPlan = false

    static func openBacklog(review: Bool = false) {
        shared.review = review
        PanelWindow.backlog.show()
    }

    /// The chat takes the request; the person sees it there.
    func promote(_ item: BacklogItem, workDir: String) {
        promotion = Promotion(item: item, workDir: workDir)
        showChat()
    }

    func continuePlan() {
        continuesPlan = true
        showChat()
    }

    private func showChat() {
        SupervisorModel.shared.closeWorkspace()
        MainWindowFocus.bringForward()
    }
}

@MainActor private struct NoProject: View {
    let hint: String

    var body: some View {
        PaneEmptyView(state: PaneEmptyState(headline: "No project open", hint: hint, symbol: "folder"))
    }
}

@MainActor private struct BacklogWindowContent: View {
    @State private var bridge = MarvinBridge.shared

    var body: some View {
        PanelWindowBody(panel: .backlog, title: "Project Backlog") {
            if let workDir = bridge.projectWorkDir {
                BacklogPanel(workDir: workDir,
                             onPromote: { PanelRequests.shared.promote($0, workDir: workDir) },
                             onChanged: { BacklogLiveStore.shared.refresh() })
                    // Another project is another backlog: no selection, search or half-written item goes along.
                    .id(workDir)
            } else {
                NoProject(hint: "The backlog belongs to a project. Open one in the main window and it appears here.")
            }
        }
    }
}

@MainActor private struct PlansWindowContent: View {
    @State private var bridge = MarvinBridge.shared

    var body: some View {
        PanelWindowBody(panel: .plans, title: "Plans") {
            if bridge.projectWorkDir == nil {
                NoProject(hint: "Plans belong to a project. Open one in the main window.")
            } else {
                PlansOfTheTab().id(bridge.projectWorkDir)
            }
        }
    }
}

/// The plans change with every step a turn ticks off, so this alone reads them (ADR-0062, rule 13).
@MainActor private struct PlansOfTheTab: View {
    @State private var model = ChatPreviewModel.shared

    var body: some View {
        PlansPanel(plans: model.plans, activePlanId: model.activePlanId,
                   onSelect: { model.selectPlan($0) },
                   onOpenFile: { model.openPlanInEditor(); MainWindowFocus.bringForward() },
                   onContinue: { PanelRequests.shared.continuePlan() },
                   onRemove: { model.removePlan($0) })
    }
}
