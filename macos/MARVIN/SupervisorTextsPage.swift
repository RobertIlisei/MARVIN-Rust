// SupervisorTextsPage — the files a tab's first message is made of (ADR-0151).
//
// The user approves the exact text that is on the screen: its digest goes along,
// so a file that changed in between is refused. Taking one away is one click.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var texts: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.templates.value?.summary },
                            needsUser: { m in m.templates.value.map { $0.error != nil || $0.files.contains { $0.problem != nil } } ?? false },
                            load: { await $0.load(.templates) }, view: { AnyView(SupervisorTextsView(model: $0)) })
    }
}

@MainActor struct SupervisorTextsView: View {
    let model: SupervisorModel
    @State private var approving: SupervisorTextSheet.Start?
    @State private var refusal: String?

    var body: some View {
        SupervisorAnswerView(answer: model.templates, retry: { Task { await model.load(.templates) } }) { all in
            SupervisorNote("A tab's first message can be built from these files of your project, as you approved them.")
            if let error = all.error {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The approved files cannot be read", detail: error)).padding(.horizontal, -10)
            }
            SupervisorRefusal(why: refusal)
            if all.files.isEmpty, all.error == nil { SupervisorNote("None yet, so each first message is only its brief.") }
            ForEach(all.files) { row($0) }
            Button("Approve a File…") { approving = .init() }.rowChip(.primary).disabled(all.error != nil)
        }
        .sheet(item: $approving) { SupervisorTextSheet(model: model, start: $0, onClose: { approving = nil }) }
    }

    private func row(_ f: SupervisorTemplates.File) -> some View {
        SupervisorRightRow(title: f.name, line: "\(f.kindLabel) · \(f.path)", tone: f.problem == nil ? .on : .wrong,
                           detail: f.whyNotUsed) {
            PaneOverflowMenu(label: "More for \(f.name)") {
                Button("Approve Its Text Again…") { approving = .init(path: f.path, name: f.name, kind: f.kind) }
                Button("Remove") { Task { refusal = await model.change(.templates) { SupervisorTemplates.removeBody(projectId: $0, name: f.name) } } }
            }
        }
    }
}

@MainActor struct SupervisorTextSheet: View {
    /// What the sheet opens with: nothing, or a file that is approved again.
    struct Start: Identifiable, Equatable {
        var path = ""
        var name = ""
        var kind = "template"
        var id: String { path }
    }

    let model: SupervisorModel
    let onClose: () -> Void
    @State private var path: String
    @State private var name: String
    @State private var kind: String
    @State private var busy = false
    @State private var refusal: String?

    init(model: SupervisorModel, start: Start, onClose: @escaping () -> Void) {
        self.model = model; self.onClose = onClose
        _path = State(initialValue: start.path)
        _name = State(initialValue: start.name)
        _kind = State(initialValue: start.kind)
    }

    private var wanted: String { path.trimmingCharacters(in: .whitespaces) }
    /// The text of the file that is named now, never of the one before.
    private var shown: SupervisorTemplates.Shown? { model.templates.value?.shown.flatMap { $0.path == wanted ? $0 : nil } }
    private var problem: String? { model.templates.value?.problem(name: name, kind: kind) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: "Approve a file for first messages", symbol: "text.quote",
                              message: "It must be committed in your main folder. When its text changes later, it is not used until you approve it again.")
            HStack(spacing: MarvinSpace.s) {
                TextField("File", text: $path, prompt: Text("docs/first-message.md")).textFieldStyle(.roundedBorder).font(MarvinFont.code)
                    .accessibilityLabel("File, from the project's main folder")
                    .onSubmit(show)
                Button(shown == nil ? "Show Its Text" : "Read Again", action: show).disabled(wanted.isEmpty || busy)
            }
            SupervisorRefusal(why: refusal ?? shown?.error ?? model.templates.problem.map { $0.detail ?? $0.headline })
            if let text = shown?.text { approval(text) }
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                Button("Approve This Text", action: approve)
                    .buttonStyle(.borderedProminent)
                    .disabled(shown?.text == nil || shown?.digest == nil || problem != nil || busy)
            }
        }
        .marvinSheet(width: 520)
        // A file that is approved again shows what it says now at once.
        .task { if !wanted.isEmpty, shown == nil { show() } }
    }

    @ViewBuilder private func approval(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Text("Exactly this text").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                Text(text).font(MarvinFont.code).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(MarvinSpace.m)
            }
            .frame(height: 220)
            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous).fill(MarvinTheme.elevated))
            .accessibilityLabel("The text of the file")
        }
        HStack(spacing: MarvinSpace.m) {
            TextField("Name", text: $name, prompt: Text("Its name, like brief")).textFieldStyle(.roundedBorder)
                .accessibilityLabel("Name the supervisor calls it by")
            Picker("Used as", selection: $kind) {
                ForEach(SupervisorTemplates.kinds, id: \.id) { Text($0.title).tag($0.id) }
            }
            .fixedSize()
        }
        .font(MarvinFont.label)
        if let problem, !name.isEmpty {
            Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
        } else {
            SupervisorNote(about)
        }
    }

    private var about: String {
        if kind == "standing" { return "It stands at the end of every first message." }
        return shown?.text?.contains(SupervisorTemplates.task) == true ? "The task goes where \(SupervisorTemplates.task) stands." : "The task comes after this text."
    }

    private func show() {
        guard !wanted.isEmpty else { return }
        let path = wanted
        busy = true
        refusal = nil
        Task {
            await model.load(.templates, query: [URLQueryItem(name: "path", value: path)])
            busy = false
        }
    }

    private func approve() {
        guard let shown else { return }
        let (n, k) = (name, kind)
        busy = true
        Task {
            refusal = await model.change(.templates) { SupervisorTemplates.approveBody(projectId: $0, name: n, kind: k, shown: shown) }
            busy = false
            if refusal == nil { onClose() }
        }
    }
}
