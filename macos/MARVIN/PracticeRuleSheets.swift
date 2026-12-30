// PracticeRuleSheets: the sheets behind the user's own working rules.
// ADR-0156: write a rule, try it, and put a line into the project's file.
// ADR-0158: choose a rule set, and the question at the first project.

import MARVINLogic
import SwiftUI

/// The text under a field.
@MainActor private func fieldHelp(_ text: String) -> some View {
    Text(text)
        .font(MarvinFont.detail)
        .foregroundStyle(MarvinTheme.textMuted)
        .fixedSize(horizontal: false, vertical: true)
}

@MainActor private func failure(_ text: String?) -> some View {
    Group {
        if let text {
            Label(text, systemImage: "exclamationmark.triangle")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.warning)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

// MARK: - Try it

/// What a rule would have done in the last days. Closing the sheet ends the
/// read.
@MainActor struct PracticeTryView: View {
    let run: () async throws -> PracticeTry
    @State private var result: PracticeTry?
    @State private var error: String?
    @State private var task: Task<Void, Never>?

    /// `seed` is for the snapshot harness: a sheet with its result.
    init(seed: PracticeTry? = nil, run: @escaping () async throws -> PracticeTry) {
        self.run = run
        _result = State(initialValue: seed)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(spacing: MarvinSpace.m) {
                Button(task == nil ? "Try It on the Last 30 Days" : "Stop") {
                    if let task { task.cancel(); self.task = nil } else { start() }
                }
                if task != nil { ProgressView().controlSize(.small) }
            }
            if let result {
                Text(result.text)
                    .font(MarvinFont.label)
                    .fixedSize(horizontal: false, vertical: true)
                ForEach(Array(result.examples.enumerated()), id: \.offset) { _, example in
                    Text(example.what)
                        .font(MarvinFont.code)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1).truncationMode(.middle)
                        .help(example.what)
                }
            }
            failure(error)
        }
        .onDisappear { task?.cancel() }
    }

    private func start() {
        result = nil; error = nil
        task = Task {
            do {
                let out = try await run()
                if !Task.isCancelled { result = out }
            } catch {
                if !Task.isCancelled { self.error = ErrorText.plain(error) }
            }
            if !Task.isCancelled { task = nil }
        }
    }
}

// MARK: - A rule in the user's own words

@MainActor struct PracticeOwnRuleSheet: View {
    let projectId: String
    let workDir: String
    let done: (PracticeView) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var form: PracticeRuleForm
    @State private var error: String?
    @State private var saving = false
    @State private var line: PracticeLine?

    init(projectId: String, workDir: String, seed: PracticeRuleForm = PracticeRuleForm(), done: @escaping (PracticeView) -> Void) {
        self.projectId = projectId
        self.workDir = workDir
        self.done = done
        _form = State(initialValue: seed)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "New rule",
                message: "A rule that MARVIN can check is enforced. One that it cannot check is advice, and the assistant can ignore advice."
            )
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                MarvinSectionLabel("What the assistant is told")
                // The rounded style draws one line and cuts the sentence.
                TextField("Never edit generated files; change the template instead", text: $form.text, axis: .vertical)
                    .textFieldStyle(.plain)
                    .lineLimit(2...4)
                    .padding(MarvinSpace.s)
                    .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
                    .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).stroke(MarvinTheme.controlBorder, lineWidth: 1))
                fieldHelp("Say what to do instead, not only what is wrong.")
            }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Picker("When", selection: $form.moment) {
                    ForEach(PracticeRuleForm.Moment.allCases, id: \.self) { Text($0.title).tag($0) }
                }
                switch form.moment {
                case .edit, .commit:
                    TextField("src/generated/**", text: $form.paths).textFieldStyle(.roundedBorder)
                case .command:
                    TextField("git push", text: $form.command).textFieldStyle(.roundedBorder)
                case .tool:
                    TextField("WebFetch", text: $form.tool).textFieldStyle(.roundedBorder)
                case .always:
                    EmptyView()
                }
                fieldHelp(form.moment.help)
            }
            if form.moment != .always {
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    MarvinSectionLabel("Only until a skill has run (optional)")
                    TextField("pr-review", text: $form.skills).textFieldStyle(.roundedBorder)
                    fieldHelp("The rule is met when one of these skills ran in the session.")
                }
            }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Picker("What happens", selection: Binding(get: { form.chosen }, set: { form.place = $0 })) {
                    ForEach(form.places, id: \.self) { place in
                        Text(place == form.recommended ? "\(place.title) — recommended" : place.title).tag(place)
                    }
                }
                fieldHelp(form.effect)
                if form.canAlwaysStop {
                    Picker("How firmly", selection: $form.alwaysStop) {
                        Text("Always stop").tag(true)
                        Text("Stop twice, then let it pass and record it").tag(false)
                    }
                    .pickerStyle(.radioGroup)
                    .padding(.top, MarvinSpace.s)
                }
            }
            if form.chosen != .file {
                Toggle("In every project", isOn: $form.everyProject)
            }
            if form.moment != .always {
                PracticeTryView { [form] in
                    try await PracticeService.shared.tryRule(projectId: projectId, own: form.body)
                }
                .disabled(form.missing != nil)
            }
            failure(error)
            MarvinSheetFooter {
                if let missing = form.missing { fieldHelp(missing) }
            } actions: {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                ConsentButton(form.chosen == .file ? "Show the Change…" : "Add Rule", for: "rule") { Task { await save() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(form.missing != nil || saving)
            }
        }
        .marvinSheet(width: 480)
        .sheet(item: $line) { shown in
            PracticeLineSheet(projectId: projectId, workDir: workDir, text: form.text, remove: false, line: shown) {
                Task { await create() }
            }
        }
    }

    private func save() async {
        guard form.chosen == .file else { return await create() }
        saving = true; defer { saving = false }
        do {
            line = try await PracticeService.shared.projectLine(projectId: projectId, text: form.text, file: nil, remove: false)
        } catch { self.error = ErrorText.plain(error) }
    }

    private func create() async {
        saving = true; defer { saving = false }
        do {
            done(try await PracticeService.shared.createOwn(projectId: projectId, own: form.body))
            dismiss()
        } catch { self.error = ErrorText.plain(error) }
    }
}

// MARK: - A line in the project's file

extension PracticeLine: Identifiable { var id: String { file + line } }

/// The change of AGENTS.md or CLAUDE.md. It is saved by the click, through the
/// editor's own save.
@MainActor struct PracticeLineSheet: View {
    let projectId: String
    let workDir: String
    let text: String
    let remove: Bool
    @State var line: PracticeLine
    let saved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var error: String?
    @State private var saving = false

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: remove ? "Take the line out of \(line.file)?" : "Write this line into \(line.file)?",
                message: remove
                    ? "Only the line that MARVIN wrote is taken out."
                    : "Everybody who works in this project gets it, and so do other tools that read the file. It is advice: a line in the project never stops anything."
            )
            if !remove {
                Picker("File", selection: Binding(get: { line.file }, set: { file in Task { await show(file) } })) {
                    ForEach(["AGENTS.md", "CLAUDE.md"], id: \.self) { Text($0).tag($0) }
                }
                .pickerStyle(.segmented)
            }
            if !remove, !line.exists {
                fieldHelp("The project has no \(line.file) yet. This makes one.")
            }
            let rows = PracticeLineDiff.rows(before: line.before, after: line.after)
            if rows.isEmpty {
                fieldHelp(remove ? "The line is not there any more." : "The file already says this. Nothing is written.")
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { row in
                        // The sign stands in its own column, so a long line wraps under its text.
                        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                            Text(sign(row.kind))
                            Text(row.text.isEmpty ? " " : row.text)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .font(MarvinFont.code)
                        .foregroundStyle(row.kind == .same ? MarvinTheme.textMuted : MarvinTheme.textPrimary)
                        .background(tint(row.kind))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityElement(children: .combine)
                    }
                }
                .padding(MarvinSpace.s)
                .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            }
            failure(error)
            MarvinSheetFooter {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                ConsentButton(rows.isEmpty ? "Go On" : (remove ? "Take It Out" : "Write It"), for: "file") { Task { await save(unchanged: rows.isEmpty) } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(saving)
            }
        }
        .marvinSheet(width: 520)
    }

    private func sign(_ kind: PracticeLineDiff.Kind) -> String {
        switch kind {
        case .same: return " "
        case .added: return "+"
        case .removed: return "\u{2212}"
        }
    }

    private func tint(_ kind: PracticeLineDiff.Kind) -> Color {
        switch kind {
        case .same: return .clear
        case .added: return GitDecorationColor.added.opacity(0.15)
        case .removed: return GitDecorationColor.deleted.opacity(0.15)
        }
    }

    private func show(_ file: String?) async {
        do {
            line = try await PracticeService.shared.projectLine(projectId: projectId, text: text, file: file, remove: remove)
            error = nil
        } catch { self.error = ErrorText.plain(error) }
    }

    private func save(unchanged: Bool) async {
        saving = true; defer { saving = false }
        if !unchanged {
            do {
                // A new file is created on purpose: this click is the user's.
                let out = try await FilesService.shared.saveFile(
                    cwd: workDir, path: line.file, content: line.after, expectedMtime: line.mtime, recreate: !line.exists)
                switch out {
                case .ok: break
                case .stale:
                    await show(line.file)
                    error = "\(line.file) changed meanwhile. This is the change against the present text."
                    return
                case .needsConfirm(_, let reason, _):
                    error = reason
                    return
                }
            } catch {
                self.error = ErrorText.plain(error)
                return
            }
        }
        saved()
        dismiss()
    }
}

// MARK: - The rule set

/// The three starts, as a list with one marked.
@MainActor private struct PracticeSetPicker: View {
    @Binding var chosen: String

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            ForEach(["template", "own", "blank"], id: \.self) { each in
                Button { chosen = each } label: {
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                        Image(systemName: chosen == each ? "largecircle.fill.circle" : "circle")
                            .foregroundStyle(chosen == each ? Color.accentColor : MarvinTheme.textMuted)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                            Text(PracticeChoiceWords.title(each)).font(MarvinFont.label.weight(.semibold))
                            fieldHelp(PracticeChoiceWords.explanation(each))
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(chosen == each ? .isSelected : [])
            }
        }
    }
}

/// Changes the rule set, after saying what goes on and off. `first` is the
/// question at the first project of a new installation.
@MainActor struct PracticeSetSheet: View {
    let projectId: String
    let first: Bool
    /// How many rules of their own the user has.
    let ownRules: Int
    let done: (PracticeView) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var chosen: String
    /// Empty: the start the user's own list had last.
    @State private var from: String
    @State private var forNew: Bool
    /// Stays while the next one is read, so that the sheet does not jump.
    @State private var preview: PracticeSwitch?
    @State private var looking = true
    @State private var understood = false
    @State private var error: String?
    @State private var saving = false

    init(projectId: String, set: String, first: Bool, ownRules: Int, done: @escaping (PracticeView) -> Void) {
        self.projectId = projectId
        self.first = first
        self.ownRules = ownRules
        self.done = done
        _chosen = State(initialValue: set)
        _forNew = State(initialValue: first)
        _from = State(initialValue: first ? "template" : "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: first ? "How should the assistant work?" : "Change the working rules",
                message: first ? "You can change this at any time in the Practice pane." : nil
            )
            PracticeSetPicker(chosen: $chosen)
            if chosen == "own" {
                Picker("Start from", selection: $from) {
                    if !first { Text("As I left it").tag("") }
                    Text("MARVIN’s rules").tag("template")
                    Text("No rules").tag("blank")
                }
                .pickerStyle(.segmented)
            }
            if let preview, !first {
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    ForEach(PracticeChoiceWords.switchLines(
                        on: preview.on, off: preview.off, changed: preview.changed,
                        ownRules: preview.ownRules, own: ownRules), id: \.self) { fieldHelp($0) }
                }
            }
            if let warning = preview?.warning {
                Label(warning, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.warning)
                    .fixedSize(horizontal: false, vertical: true)
                Toggle("I understand", isOn: $understood)
            }
            fieldHelp(PracticeChoiceWords.protection)
            Toggle("Also for new projects", isOn: $forNew)
            failure(error)
            MarvinSheetFooter {
                // The question must be answered, unless the engine cannot take the answer.
                if !first || error != nil {
                    Button(first ? "Not Now" : "Cancel", role: .cancel) { dismiss() }
                        .keyboardShortcut(.cancelAction)
                }
                ConsentButton(first ? "Start" : "Change", for: "set") { Task { await save() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(saving || looking || preview == nil || (preview?.endsReview == true && !understood))
            }
        }
        .marvinSheet(width: 500)
        .interactiveDismissDisabled(first)
        .task(id: "\(chosen) \(from) \(forNew)") { await look() }
    }

    private var start: String? { chosen == "own" && !from.isEmpty ? from : nil }

    private func look() async {
        looking = true; understood = false
        do {
            let next = try await PracticeService.shared.previewSet(projectId: projectId, set: chosen, from: start, forNew: forNew)
            guard !Task.isCancelled else { return }
            // A yes given while this was read was for the choice before it.
            preview = next; understood = false
            error = nil
        } catch {
            guard !Task.isCancelled else { return }
            preview = nil
            self.error = ErrorText.plain(error)
        }
        looking = false
    }

    private func save() async {
        saving = true; defer { saving = false }
        do {
            done(try await PracticeService.shared.chooseSet(
                projectId: projectId, set: chosen, from: start, forNew: forNew, confirmed: understood))
            dismiss()
        } catch { self.error = ErrorText.plain(error) }
    }
}

/// Asks once, when the first project of a new installation opens.
@MainActor struct WorkingRulesQuestion: ViewModifier {
    let projectId: String?
    @State private var asking: Asked?

    private struct Asked: Identifiable { let id: String }

    func body(content: Content) -> some View {
        content
            .task(id: projectId) {
                guard let project = projectId else { return }
                // An engine that does not answer asks nothing.
                guard let view = try? await PracticeService.shared.load(projectId: project), view.ask == true else { return }
                asking = Asked(id: project)
            }
            .sheet(item: $asking) { asked in
                PracticeSetSheet(projectId: asked.id, set: "template", first: true, ownRules: 0) { _ in }
            }
    }
}

/// The sheets the Practice pane opens for rules.
@MainActor struct PracticeRuleSheetSet: ViewModifier {
    let projectId: String?
    let workDir: String?
    let view: PracticeView?
    @Binding var writing: Bool
    @Binding var choosing: Bool
    @Binding var trying: PracticeFinding?
    let onView: (PracticeView) -> Void

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $writing) {
                PracticeOwnRuleSheet(projectId: projectId ?? "", workDir: workDir ?? "", done: onView)
            }
            .sheet(isPresented: $choosing) {
                PracticeSetSheet(
                    projectId: projectId ?? "", set: view?.choice?.set ?? "own", first: false,
                    ownRules: view?.rules.filter { !$0.isBuiltin && $0.status == "active" && $0.tier != "file" }.count ?? 0,
                    done: onView)
            }
            .sheet(item: $trying) { finding in
                VStack(alignment: .leading, spacing: MarvinSpace.l) {
                    MarvinSheetHeader(title: "Try the rule", message: finding.title)
                    PracticeTryView {
                        try await PracticeService.shared.tryRule(projectId: projectId ?? "", findingId: finding.id)
                    }
                    MarvinSheetFooter {
                        Button("Close") { trying = nil }.keyboardShortcut(.defaultAction)
                    }
                }
                .marvinSheet(width: 460)
            }
    }
}
