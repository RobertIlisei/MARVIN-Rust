// SupervisorNotesPage — what the supervisor keeps for its later wakes
// (ADR-0151). The user reads, changes and deletes them like its own.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var notes: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.notes.value?.summary }, needsUser: { $0.notes.value?.error != nil },
                            load: { await $0.load(.notes) }, view: { AnyView(SupervisorNotesView(model: $0)) })
    }
}

@MainActor struct SupervisorNotesView: View {
    let model: SupervisorModel
    /// "" is a new note.
    @State private var editing: String?
    @State private var deleting: String?
    @State private var refusal: String?

    var body: some View {
        SupervisorAnswerView(answer: model.notes, retry: { Task { await model.load(.notes) } }) { all in
            SupervisorNote("It reads all of them each time it wakes. A note never allows anything.")
            if let error = all.error {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The notes cannot be read", detail: "\(error). Nothing is written over them."))
                    .padding(.horizontal, -10)
            } else {
                Button("Add a Note…") { editing = "" }.rowChip(.primary).disabled(all.notes.count >= all.count)
            }
            SupervisorRefusal(why: refusal)
            if all.notes.isEmpty, all.error == nil { SupervisorNote("No notes yet.") }
            ForEach(all.newest) { row($0) }
            if !all.notes.isEmpty { SupervisorNote(all.room) }
        }
        .sheet(isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            if let all = model.notes.value, let name = editing {
                SupervisorNoteSheet(model: model, all: all, changing: all.notes.first { $0.name == name }, onClose: { editing = nil })
            }
        }
        .confirmationDialog("Delete the note “\(deleting ?? "")”?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            if let name = deleting {
                Button("Delete Note", role: .destructive) {
                    Task { refusal = await model.change(.notes) { SupervisorNotes.deleteBody(projectId: $0, name: name) } }
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The supervisor no longer knows what it says.")
        }
    }

    private func row(_ n: SupervisorNotes.Note) -> some View {
        let who = SupervisorLabels.person(n.by)
        return HStack(alignment: .top, spacing: MarvinSpace.s) {
            VStack(alignment: .leading, spacing: 2) {
                Text(n.name).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(n.text).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                SupervisorNote([who.prefix(1).uppercased() + who.dropFirst(), SupervisorDates.moment(n.updatedAt)].filter { !$0.isEmpty }.joined(separator: " · "))
            }
            Spacer(minLength: 0)
            PaneOverflowMenu(label: "More for \(n.name)") {
                Button("Change…") { editing = n.name }
                Button("Delete…") { deleting = n.name }
            }
        }
        .padding(.vertical, MarvinSpace.xs)
        .accessibilityElement(children: .contain)
    }
}

@MainActor struct SupervisorNoteSheet: View {
    let model: SupervisorModel
    let all: SupervisorNotes
    let changing: SupervisorNotes.Note?
    let onClose: () -> Void
    @State private var name: String
    @State private var text: String
    @State private var busy = false
    @State private var refusal: String?

    init(model: SupervisorModel, all: SupervisorNotes, changing: SupervisorNotes.Note?, name: String = "", text: String = "", onClose: @escaping () -> Void) {
        self.model = model; self.all = all; self.changing = changing; self.onClose = onClose
        _name = State(initialValue: changing?.name ?? name)
        _text = State(initialValue: changing?.text ?? text)
    }

    var body: some View {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let problem = all.problem(name: name, text: trimmed)
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: changing.map { "Change “\($0.name)”" } ?? "Add a note", symbol: "note.text",
                              message: "The supervisor reads it each time it wakes. Do not write a password or a key into it.")
            if changing == nil {
                TextField("Name", text: $name, prompt: Text("release-window")).textFieldStyle(.roundedBorder).font(MarvinFont.code)
                    .accessibilityLabel("Name of the note")
            }
            TextEditor(text: $text)
                .font(MarvinFont.body)
                .hidesIdleScroller()
                .frame(height: 140)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.controlBorder, lineWidth: 1))
                .accessibilityLabel("Text of the note")
            // A form nobody has filled in yet is not wrong.
            if let problem, !name.isEmpty, !trimmed.isEmpty {
                Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
            } else {
                SupervisorNote("\(trimmed.utf16.count) of \(all.perNote) characters")
            }
            SupervisorRefusal(why: refusal)
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                Button("Save") {
                    let (n, t) = (name, trimmed)
                    busy = true
                    Task {
                        refusal = await model.change(.notes) { SupervisorNotes.writeBody(projectId: $0, name: n, text: t) }
                        busy = false
                        if refusal == nil { onClose() }
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(problem != nil || busy || trimmed == changing?.text)
            }
        }
        .marvinSheet(width: 460)
    }
}
