// SupervisorMergePage — the standing merge (ADR-0134, ADR-0153).

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var merge: SupervisorPageEntry? {
        SupervisorPageEntry(
            summary: { model in
                guard let m = model.merge else { return nil }
                if let red = m.targets.first(where: { $0.red != nil }) { return "\(red.target) fails its own test" }
                guard let first = m.targets.first else { return "Off" }
                return (m.targets.count == 1 ? "Into \(first.target)" : "Into \(m.targets.count) branches")
                    + (first.expired ? " · ended" : " · " + SupervisorDates.until(first.expiresAt))
            },
            needsUser: { $0.merge?.targets.contains { $0.red != nil } ?? false },
            load: { await $0.refreshMerge() },
            view: { AnyView(SupervisorMergeSection(model: $0)) })
    }
}
