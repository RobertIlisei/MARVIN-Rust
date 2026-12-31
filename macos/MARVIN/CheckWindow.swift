// CheckWindow — the windows of the checks and of the pictures, which nobody may
// see. Being put far outside of every display is not enough: AppKit pulls a
// window with a title bar back when it is ordered in (a frame at -12000 became
// (0, 90)), again when a sheet opens over it, and the frame that an autosave
// name brings back is on a display, at another size than the check asked for.

import AppKit

/// Is never on a display: whoever moves it there, it goes back out, with the size it was given.
@MainActor class CheckWindow: NSWindow {
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
    override func setFrameAutosaveName(_ name: NSWindow.FrameAutosaveName) -> Bool { false }
    override func setFrame(_ frameRect: NSRect, display flag: Bool) { super.setFrame(outside(frameRect), display: flag) }
    override func setFrame(_ frameRect: NSRect, display displayFlag: Bool, animate animateFlag: Bool) {
        super.setFrame(outside(frameRect), display: displayFlag)
    }
    override func setFrameOrigin(_ point: NSPoint) { super.setFrameOrigin(outside(NSRect(origin: point, size: frame.size)).origin) }

    private func outside(_ frame: NSRect) -> NSRect {
        guard CheckWindows.display(under: frame) != nil else { return frame }
        return NSRect(origin: NSPoint(x: -12_000, y: -12_000), size: frame.size)
    }

    override func order(_ place: NSWindow.OrderingMode, relativeTo otherWin: Int) {
        if place != .out { CheckWindows.stop(ifSeen: self) }
        super.order(place, relativeTo: otherWin)
    }

    override func orderFront(_ sender: Any?) {
        CheckWindows.stop(ifSeen: self)
        super.orderFront(sender)
    }
}

@MainActor enum CheckWindows {
    /// From here on this program ends itself rather than show a window. For
    /// every start of the app that checks or draws and then ends. It looks right
    /// before Core Animation draws (order 2,000,000). `ending`: what else has to stop.
    static func keepOffDisplays(ending: @escaping @MainActor () -> Void = {}) {
        self.ending = ending
        blind()
        look()
        let observer = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity([.beforeTimers, .beforeWaiting, .exit]).rawValue, true, 1_999_000) { _, _ in
            MainActor.assumeIsolated { look() }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
    }

    private static var ending: @MainActor () -> Void = {}

    /// Menus, tips and sheets are windows that AppKit makes and places itself, on
    /// a display. They are as clear as glass here, and the run ends before one is shown.
    private static func blind() {
        func wrap(_ name: String, _ make: (IMP) -> Any) {
            guard let method = class_getInstanceMethod(NSWindow.self, Selector((name))) else { return }
            method_setImplementation(method, imp_implementationWithBlock(make(method_getImplementation(method))))
        }
        wrap("setAlphaValue:") { old in
            let call = unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, CGFloat) -> Void).self)
            let block: @convention(block) (NSWindow, CGFloat) -> Void = { call($0, Selector(("setAlphaValue:")), $0 is CheckWindow ? $1 : 0) }
            return block
        }
        wrap("orderWindow:relativeTo:") { old in
            let call = unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, Int, Int) -> Void).self)
            let block: @convention(block) (NSWindow, Int, Int) -> Void = { window, place, other in
                MainActor.assumeIsolated { if place != NSWindow.OrderingMode.out.rawValue { shows(window) } }
                call(window, Selector(("orderWindow:relativeTo:")), place, other)
            }
            return block
        }
        for name in ["orderFront:", "makeKeyAndOrderFront:", "orderFrontRegardless"] {
            wrap(name) { old in
                let call = unsafeBitCast(old, to: (@convention(c) (NSWindow, Selector, AnyObject?) -> Void).self)
                let block: @convention(block) (NSWindow, AnyObject?) -> Void = { window, sender in
                    MainActor.assumeIsolated { shows(window) }
                    call(window, Selector((name)), sender)
                }
                return block
            }
        }
    }

    private static func shows(_ window: NSWindow) {
        if window.identifier?.rawValue.hasPrefix("marvin-main") == true { return }
        if !(window is CheckWindow) { window.alphaValue = 0 }
        guard !(window is CheckWindow), display(under: window.frame) != nil else { return }
        print(Thread.callStackSymbols.joined(separator: "\n"))
        stop(ifSeen: window)
    }

    private static func look() {
        for window in NSApp?.windows ?? [] where window.isVisible {
            // The app's own window, which the pictures are drawn behind.
            if window.identifier?.rawValue.hasPrefix("marvin-main") == true { window.orderOut(nil); continue }
            stop(ifSeen: window)
        }
    }

    static func display(under frame: NSRect) -> NSScreen? { NSScreen.screens.first { $0.frame.intersects(frame) } }

    static func stop(ifSeen window: NSWindow) {
        guard let display = display(under: window.frame) else { return }
        print("stopped: the check window \u{201C}\(window.title)\u{201D} (\(type(of: window))) at \(window.frame) is on the display \(display.localizedName)")
        fflush(stdout)
        ending()
        exit(3)
    }
}
