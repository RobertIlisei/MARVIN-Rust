// SupervisorMachinePage — the limits of this Mac (ADR-0152 rule 10).
//
// One set for the whole Mac. A tighter limit is saved at once; a looser one, and
// letting MARVIN end programs, asks once and names what changes.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var machine: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.machine.value?.summary }, needsUser: { $0.machine.value?.error != nil || $0.machine.value?.programsError != nil },
                            load: { await $0.load(.machine) }, view: { AnyView(SupervisorMachineView(model: $0)) })
    }
}

/// Save, and back to what the engine has. The same under every form of Settings.
@MainActor struct SupervisorSaveBar: View {
    let isChanged: Bool
    let isValid: Bool
    let busy: Bool
    let save: () -> Void
    let undo: () -> Void

    var body: some View {
        HStack(spacing: MarvinSpace.s) {
            Button("Save", action: save).rowChip(.primary).disabled(!isChanged || !isValid || busy)
            if isChanged { Button("Undo Changes", action: undo).rowChip(.neutral).disabled(busy) }
            if busy { ProgressView().controlSize(.mini) }
        }
    }
}

@MainActor struct SupervisorMachineView: View {
    let model: SupervisorModel

    var body: some View {
        SupervisorAnswerView(answer: model.machine, retry: { Task { await model.load(.machine) } }) { m in
            SupervisorMachineForm(model: model, machine: m)
        }
    }
}

@MainActor struct SupervisorMachineForm: View {
    let model: SupervisorModel
    let machine: SupervisorMachine
    /// Nil while nothing was changed: the form then follows the engine.
    @State private var typed: [String: String]?
    @State private var ends: Bool?
    @State private var asks = false
    @State private var busy = false
    @State private var refusal: String?

    init(model: SupervisorModel, machine: SupervisorMachine, typed: [String: String]? = nil) {
        self.model = model; self.machine = machine
        _typed = State(initialValue: typed)
    }

    private var texts: [String: String] { typed ?? machine.texts }
    private var stop: Bool { ends ?? machine.stopPrograms }

    var body: some View {
        let form = SupervisorMachine.parse(texts)
        let wider = machine.wider(to: form.values, stopPrograms: stop)
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            if let held = machine.held { waits(held) }
            if let error = machine.error {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The limits cannot be read", detail: error)).padding(.horizontal, -10)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel("Nothing new starts unless the Mac has")
                ForEach(SupervisorMachine.fields.filter { $0.reading != nil }) { field($0, form.problems) }
                SupervisorNote("These limits are for the whole Mac: all projects share them. A tab you open yourself is never held back.")
            }
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel("A program that grows too big")
                ForEach(SupervisorMachine.fields.filter { $0.reading == nil }) { field($0, form.problems) }
                if let why = machine.programsError {
                    Label(why, systemImage: "exclamationmark.triangle.fill")
                        .font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
                }
                endsRow(hasLimit: form.values["maxProgramGb"] != nil)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                SupervisorRefusal(why: refusal)
                SupervisorSaveBar(isChanged: !form.problems.isEmpty || machine.isChanged(form.values, stopPrograms: stop), isValid: form.problems.isEmpty, busy: busy,
                                  save: { if wider.isEmpty { save(form.values) } else { asks = true } },
                                  undo: { typed = nil; ends = nil; refusal = nil })
            }
        }
        .confirmationDialog("Loosen the limits of this Mac?", isPresented: $asks) {
            Button("Save") { save(form.values) }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(wider.joined(separator: "\n"))
        }
    }

    private func waits(_ why: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
            Image(systemName: "hourglass").font(.system(size: 11, weight: .semibold)).foregroundStyle(MarvinTheme.warning).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text("Nothing new starts now: \(why)").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                SupervisorNote("The queue, the backlog, merges and commands that are due wait, and go on by themselves.")
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func field(_ f: SupervisorMachine.Field, _ problems: [String: String]) -> some View {
        SupervisorLimitField(title: f.title, text: Binding(get: { texts[f.id] ?? "" }, set: { new in
            var all = texts
            all[f.id] = new
            typed = all
        }), unit: f.unit, note: note(f), problem: problems[f.id])
    }

    private func note(_ f: SupervisorMachine.Field) -> String {
        guard let reading = f.reading else { return "With all it started. Over it, you get a card." }
        return machine.now[reading].map { "Now \(SupervisorMachine.amount($0, f.unit))" } ?? "Not measured yet"
    }

    private func endsRow(hasLimit: Bool) -> some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            VStack(alignment: .leading, spacing: 2) {
                Text("End programs over the limit").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                SupervisorNote(hasLimit ? "MARVIN ends such a program and all it started, without asking. What it had not saved is lost." : "Set the limit above first.")
            }
            Spacer(minLength: 0)
            PaneEnableToggle(isOn: stop && hasLimit, name: "End programs over the limit") { ends = $0 }.disabled(!hasLimit)
        }
    }

    private func save(_ values: [String: Double]) {
        let stop = stop
        busy = true
        Task {
            refusal = await model.change(.machine) { _ in SupervisorMachine.body(values, stopPrograms: stop) }
            busy = false
            if refusal == nil { typed = nil; ends = nil; VoiceOver.announce("Limits saved") }
        }
    }
}
