// SupervisorCommandSheet — a new command, or other terms for one (ADR-0152).
//
// Nothing is approved here. It raises a card that shows the command as the
// engine reads it, with the files it names, and that card is where it counts.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorCommandSheet: View {
    let model: SupervisorModel
    let all: SupervisorCommands
    let onClose: () -> Void
    @State private var draft: SupervisorCommandDraft
    @State private var busy = false
    @State private var refusal: String?
    @State private var raised: Bool

    init(model: SupervisorModel, all: SupervisorCommands, draft: SupervisorCommandDraft, raised: Bool = false, onClose: @escaping () -> Void) {
        self.model = model; self.all = all; self.onClose = onClose
        _draft = State(initialValue: draft)
        _raised = State(initialValue: raised)
    }

    private var replaced: SupervisorCommand? { draft.replaces(all) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: replaced == nil ? "New command" : "Change “\(replaced?.name ?? "")”", symbol: "terminal",
                              message: "You approve this exact text once. It runs on this Mac, with your rights.")
            if raised {
                SupervisorCardRaised(what: "the command", onClose: onClose, onShow: { onClose(); SupervisorWorkspace.showOldestItem(model) })
            } else {
                form
            }
        }
        .marvinSheet(width: 460)
    }

    // MARK: The form

    @ViewBuilder private var form: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            field("Name") {
                TextField("Name", text: $draft.name, prompt: Text("docs")).textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("Name")
            }
            field("Command") {
                TextEditor(text: $draft.command)
                    .font(MarvinFont.code).hidesIdleScroller().frame(height: 56)
                    .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                    .accessibilityLabel("Command")
            }
            field("Folder") {
                TextField("Folder", text: $draft.folder, prompt: Text("The project's folder")).textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("Folder")
            }
            field("Stops after") { number($draft.minutes, "Time limit in minutes"); unit("min") }
            field("At most") { number($draft.perDay, "At most, a day"); unit("a day") }
        }
        MarvinDivider()
        starters
        MarvinDivider()
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            Toggle("It may run twice at once", isOn: $draft.overlap)
            Toggle("Its files may change once they are committed", isOn: $draft.afterCommit)
                .help("Without this, a change to a file the command names asks for a new approval.")
        }
        .font(MarvinFont.label)
        if let old = replaced { SupervisorNote(old.command == draft.command ? "It takes the place of the terms you approved." : "It takes the place of: \(old.command)") }
        if let p = draft.problem(all), !(draft.name.isEmpty && draft.command.isEmpty) {
            Text(p).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
        }
        SupervisorRefusal(why: refusal)
        MarvinSheetFooter {
            Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
            Button("Review on a Card", action: send)
                .buttonStyle(.borderedProminent)
                .disabled(draft.problem(all) != nil || busy)
                .help("Raises a card with the exact command. It counts when you approve that card.")
        }
    }

    // MARK: Who may start it

    private var starters: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Who may start it")
                Spacer(minLength: 0)
                Menu("Add a Start…") {
                    Button("At a Time of Day") { draft.addTime(.at("18:00", days: [])) }
                    Button("Every So Often") { draft.addTime(.every(minutes: 60)) }
                    Divider()
                    ForEach(events, id: \.self) { e in
                        Button(SupervisorCommand.event(e).capitalizedStart) { draft.events.append(e) }.disabled(draft.events.contains(e))
                    }
                }
                .controlSize(.small)
                .fixedSize()
                .disabled(draft.onlyYou || (draft.times.count >= SupervisorCommandDraft.maxTimes && draft.events.count >= SupervisorCommandDraft.maxEvents))
            }
            Toggle("Only you, by clicking Run", isOn: $draft.onlyYou)
            if draft.onlyYou { SupervisorNote("A command that touches what stays yours needs this.") }
            if !draft.onlyYou {
                Toggle("The supervisor too", isOn: $draft.bySupervisor)
                // Up to eight of each: past a few they scroll, so the buttons stay on screen.
                if draft.times.count + draft.events.count > 3 {
                    ScrollView { added }.frame(height: 210)
                } else {
                    added
                }
                if draft.startsAlone {
                    Toggle("Start it late, once, when this Mac slept or MARVIN was closed", isOn: $draft.lateOnce)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .font(MarvinFont.label)
    }

    private var added: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            ForEach(draft.times) { time($0) }
            ForEach(draft.events, id: \.self) { e in
                HStack(spacing: MarvinSpace.s) {
                    Text(SupervisorCommand.event(e).capitalizedStart).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                    Spacer(minLength: 0)
                    remove("Remove: \(SupervisorCommand.event(e))") { draft.events.removeAll { $0 == e } }
                }
                .padding(.horizontal, MarvinSpace.m)
            }
        }
    }

    private var events: [String] {
        let name = draft.name.trimmingCharacters(in: .whitespaces)
        return ["branch-merged", "merge-failed", "tab-closed"]
            + all.commands.filter { $0.name != name }.flatMap { ["succeeded:\($0.name)", "failed:\($0.name)"] }
    }

    private func time(_ t: SupervisorCommandDraft.Time) -> some View {
        HStack(alignment: .top, spacing: MarvinSpace.s) {
            let binding = Binding<SupervisorSchedule?>(get: { t.schedule }, set: { draft.setTime(t.id, $0) })
            if t.repeats { SupervisorEveryRow(schedule: binding) } else { SupervisorScheduleRow(schedule: binding) }
            Spacer(minLength: 0)
            remove("Remove this time") { draft.removeTime(t.id) }
        }
        .padding(MarvinSpace.m)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous).fill(MarvinTheme.elevated))
    }

    private func remove(_ label: String, _ act: @escaping () -> Void) -> some View {
        Button(action: act) {
            Image(systemName: "xmark").font(.system(size: 9, weight: .semibold)).foregroundStyle(MarvinTheme.textMuted)
                .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum).contentShape(Rectangle())
        }
        .buttonStyle(.plain).help("Remove").accessibilityLabel(label)
    }

    // MARK: Parts

    private static let labelWidth: CGFloat = 76

    private func field(_ name: String, @ViewBuilder _ control: () -> some View) -> some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Text(name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).frame(width: Self.labelWidth, alignment: .trailing).padding(.top, 3)
            control()
            Spacer(minLength: 0)
        }
    }
    private func number(_ text: Binding<String>, _ label: String) -> some View {
        TextField(label, text: text).textFieldStyle(.roundedBorder).labelsHidden().multilineTextAlignment(.trailing).frame(width: 56).accessibilityLabel(label)
    }
    private func unit(_ text: String) -> some View { Text(text).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).padding(.top, 3) }

    private func send() {
        busy = true
        let d = draft
        Task {
            refusal = await model.change(.commands) { d.body(projectId: $0) }
            busy = false
            raised = refusal == nil
        }
    }
}

/// "Every 60 min". The text stays as typed while it is not a number.
@MainActor struct SupervisorEveryRow: View {
    @Binding var schedule: SupervisorSchedule?
    @State private var minutes: String

    init(schedule: Binding<SupervisorSchedule?>) {
        _schedule = schedule
        if case .every(let n)? = schedule.wrappedValue { _minutes = State(initialValue: String(n)) } else { _minutes = State(initialValue: "") }
    }

    var body: some View {
        HStack(spacing: MarvinSpace.s) {
            Text("Every").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
            TextField("Minutes", text: $minutes).textFieldStyle(.roundedBorder).labelsHidden().font(MarvinFont.codeSmall)
                .multilineTextAlignment(.trailing).frame(width: 60).accessibilityLabel("Minutes between two starts")
            Text("min").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
        }
        .onChange(of: minutes) { _, t in schedule = Int(t.trimmingCharacters(in: .whitespaces)).map { .every(minutes: $0) } }
    }
}
