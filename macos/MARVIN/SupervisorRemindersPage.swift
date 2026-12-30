// SupervisorRemindersPage — when MARVIN says again that something waits
// (ADR-0152 rule 11). One setting for all projects; it gives no right.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var reminders: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.reminders.value?.summary },
                            load: { await $0.load(.reminders) }, view: { AnyView(SupervisorRemindersView(model: $0)) })
    }
}

@MainActor struct SupervisorRemindersView: View {
    let model: SupervisorModel

    var body: some View {
        SupervisorAnswerView(answer: model.reminders, retry: { Task { await model.load(.reminders) } }) { r in
            SupervisorRemindersForm(model: model, reminders: r)
        }
    }
}

@MainActor struct SupervisorRemindersForm: View {
    private struct Draft: Equatable {
        var after: Int?
        var isQuiet: Bool
        var from: String
        var to: String

        init(_ r: SupervisorReminders) {
            after = r.afterMinutes
            isQuiet = r.quietFrom != nil
            from = r.quietFrom ?? "22:00"
            to = r.quietTo ?? "07:00"
        }
        var quiet: (String, String)? { isQuiet ? (from, to) : nil }
    }

    let model: SupervisorModel
    let reminders: SupervisorReminders
    /// Nil while nothing was changed: the form then follows the engine.
    @State private var edited: Draft?
    @State private var busy = false
    @State private var refusal: String?

    init(model: SupervisorModel, reminders: SupervisorReminders) { self.model = model; self.reminders = reminders }

    private var draft: Draft { edited ?? Draft(reminders) }
    private func bind<T>(_ path: WritableKeyPath<Draft, T>) -> Binding<T> {
        Binding(get: { draft[keyPath: path] }, set: { new in
            var d = draft
            d[keyPath: path] = new
            edited = d
        })
    }

    var body: some View {
        let problem = SupervisorReminders.problem(after: draft.after, quiet: draft.quiet)
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            SupervisorNote("MARVIN tells you again about cards and questions that wait for you. Each next reminder waits twice as long, and one comes at least once a day.")
            HStack(spacing: MarvinSpace.s) {
                Text("Remind me").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                Spacer(minLength: 0)
                Picker("Remind me", selection: bind(\.after)) {
                    ForEach(SupervisorReminders.choices(with: reminders.afterMinutes), id: \.self) { Text(SupervisorReminders.words($0)).tag(Int?.some($0)) }
                    Divider()
                    Text(SupervisorReminders.words(nil)).tag(Int?.none)
                }
                .labelsHidden()
                .controlSize(.small)
                .fixedSize()
            }
            if draft.after != nil { quietHours(problem) }
            SupervisorNote("One setting for all your projects. While the supervisor is off, nothing is announced.")
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                SupervisorRefusal(why: refusal)
                SupervisorSaveBar(isChanged: draft != Draft(reminders), isValid: problem == nil, busy: busy, save: save,
                                  undo: { edited = nil; refusal = nil })
            }
        }
    }

    private func quietHours(_ problem: String?) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(spacing: MarvinSpace.s) {
                Text("Quiet hours").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                Spacer(minLength: 0)
                PaneEnableToggle(isOn: draft.isQuiet, name: "Quiet hours") { bind(\.isQuiet).wrappedValue = $0 }
            }
            if draft.isQuiet {
                HStack(spacing: MarvinSpace.s) {
                    clock("From", bind(\.from))
                    clock("to", bind(\.to))
                    Spacer(minLength: 0)
                }
                if let problem {
                    Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func clock(_ name: String, _ text: Binding<String>) -> some View {
        HStack(spacing: MarvinSpace.s) {
            Text(name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).accessibilityHidden(true)
            TextField(name, text: text, prompt: Text("22:00"))
                .textFieldStyle(.roundedBorder)
                .labelsHidden()
                .font(MarvinFont.codeSmall)
                .frame(width: 56)
                .accessibilityLabel("Quiet hours \(name.lowercased()), a time like 22:00")
        }
    }

    private func save() {
        let d = draft
        busy = true
        Task {
            refusal = await model.change(.reminders) { _ in SupervisorReminders.body(after: d.after, quiet: d.quiet) }
            busy = false
            if refusal == nil { edited = nil; VoiceOver.announce("Reminders saved") }
        }
    }
}
