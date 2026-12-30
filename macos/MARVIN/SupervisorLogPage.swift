// SupervisorLogPage — every line of the supervisor's log, newest first.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var log: SupervisorPageEntry? {
        SupervisorPageEntry(
            summary: { $0.ledgerTodayCount == 0 ? nil : "\($0.ledgerTodayCount) line\($0.ledgerTodayCount == 1 ? "" : "s") today" },
            load: { await $0.refreshLedger() },
            view: { model in
                AnyView(SupervisorLogSection(model: model, tabTitle: { SupervisorTabTitle.text(id: $0, inbox: model.inbox) }))
            })
    }
}
