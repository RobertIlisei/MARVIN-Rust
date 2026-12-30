// ConsentButton — every button that allows, approves, merges, discards or
// deletes. It looks as any button does; it takes no click and no key for the
// first moment, nor after its request changed (`ConsentGate`).

import AppKit
import MARVINLogic
import SwiftUI

@MainActor struct ConsentButton<Label: View>: View {
    private let role: ButtonRole?
    private let subject: AnyHashable
    private let action: () -> Void
    private let label: Label
    @State private var gate = ConsentGate()

    /// `subject`: what the click says yes to, such as the id of the request.
    init(role: ButtonRole? = nil, for subject: some Hashable, action: @escaping () -> Void, @ViewBuilder label: () -> Label) {
        self.role = role; self.subject = AnyHashable(subject); self.action = action; self.label = label()
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    var body: some View {
        Button(role: role) {
            let event = NSApp.currentEvent
            if gate.takes(at: Self.now, repeated: event?.type == .keyDown && event?.isARepeat == true) { action() }
        } label: { label }
            // A press that began on one request does not end on the next.
            .id(subject)
            .onAppear { gate.appeared(at: Self.now) }
            .onChange(of: subject) { gate.appeared(at: Self.now) }
    }
}

extension ConsentButton where Label == Text {
    init(_ title: String, role: ButtonRole? = nil, for subject: some Hashable, action: @escaping () -> Void) {
        self.init(role: role, for: subject, action: action) { Text(title) }
    }
}
