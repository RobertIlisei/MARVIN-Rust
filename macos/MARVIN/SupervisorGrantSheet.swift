// SupervisorGrantSheet — allow one exact command, in one tab, one time
// (ADR-0151). It raises a card; the click on that card allows it.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorGrantSheet: View {
    struct Tab: Identifiable, Equatable {
        let id: String
        let title: String
        /// Where its commands start; the engine takes only commands that go there first.
        let folder: String?
    }

    let model: SupervisorModel
    let tabs: [Tab]
    let maxHours: Int
    let onClose: () -> Void
    @State private var tab: String
    @State private var command: String
    @State private var hours = 4
    @State private var busy = false
    @State private var refusal: String?
    @State private var raised = false

    init(model: SupervisorModel, tabs: [Tab], maxHours: Int, command: String = "", onClose: @escaping () -> Void) {
        self.model = model; self.tabs = tabs; self.maxHours = maxHours; self.onClose = onClose
        _tab = State(initialValue: tabs.first?.id ?? "")
        _command = State(initialValue: command)
    }

    static func openTabs(_ model: SupervisorModel) -> [Tab] {
        let registry = SessionRegistry.shared
        return registry.openTabs.compactMap { id in
            guard !registry.isDraft(id) else { return nil }
            let e = registry.entry(id) ?? SessionEntry(id: id)
            return Tab(id: id, title: SupervisorTabTitle.text(e, inbox: model.inbox), folder: e.tree?.path ?? MarvinBridge.shared.projectWorkDir)
        }
    }

    private var exact: String { SupervisorGrants.command(command, folder: tabs.first { $0.id == tab }?.folder) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: "Allow one command once", symbol: "1.circle",
                              message: "The tab may run exactly this, one time, without asking you again. Any other text asks as before.")
            if tabs.isEmpty {
                SupervisorNote("Open a tab first. The permission is for one tab.")
                MarvinSheetFooter { Button("Close", action: onClose).keyboardShortcut(.cancelAction) }
            } else if raised {
                SupervisorNote("A card in Needs you shows the command in full. Nothing is allowed until you approve it there.")
                MarvinSheetFooter {
                    Button("Close", action: onClose).keyboardShortcut(.cancelAction)
                    Button("Show the Card") {
                        onClose()
                        SupervisorWorkspace.showOldestItem(model)
                    }
                    .buttonStyle(.borderedProminent)
                }
            } else {
                form
            }
        }
        .marvinSheet(width: 460)
    }

    @ViewBuilder private var form: some View {
        HStack(spacing: MarvinSpace.m) {
            Picker("Tab", selection: $tab) { ForEach(tabs) { Text($0.title).tag($0.id) } }
            Picker("Ends", selection: $hours) {
                ForEach([1, 4, 12, 24].filter { $0 <= maxHours }, id: \.self) { Text("In \($0) h").tag($0) }
            }
            .fixedSize()
        }
        .font(MarvinFont.label)
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Text("Command").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            TextEditor(text: $command)
                .font(MarvinFont.code)
                .hidesIdleScroller()
                .frame(height: 64)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.controlBorder, lineWidth: 1))
                .accessibilityLabel("Command")
        }
        if !exact.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Text("Exactly this is allowed").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                SupervisorRawAct(text: exact, label: "The exact command")
            }
        }
        SupervisorStaysYours()
        SupervisorRefusal(why: refusal)
        MarvinSheetFooter {
            Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
            Button("Review on a Card") {
                busy = true
                let (t, c, end) = (tab, exact, Date().addingTimeInterval(Double(hours) * 3600 - 30))
                Task {
                    refusal = await model.change(.grants) { SupervisorGrants.proposeBody(projectId: $0, sessionId: t, command: c, expiresAt: end) }
                    busy = false
                    raised = refusal == nil
                }
            }
            .buttonStyle(.borderedProminent)
            .disabled(exact.isEmpty || busy)
        }
    }
}
