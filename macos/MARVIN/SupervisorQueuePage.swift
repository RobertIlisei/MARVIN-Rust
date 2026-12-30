// SupervisorQueuePage — the approved queue, and the places for open and
// working tabs (ADR-0133, ADR-0151).

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var queue: SupervisorPageEntry? {
        SupervisorPageEntry(
            summary: { $0.queue.map(SupervisorQueuePresentation.rowSummary) },
            needsUser: { $0.queue?.entries.contains { $0.status == "failed" } ?? false },
            load: { await $0.refreshQueue() },
            view: { AnyView(SupervisorQueueSection(model: $0)) })
    }
}
