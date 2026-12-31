// SupervisorMandateSheet — give a mandate, or change one (ADR-0151).
//
// Nothing here gives a right: what widens becomes a card in Needs you, which
// shows the terms in the engine's own words and is approved there. What only
// narrows is sent at once.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorMandateSheet: View {
    let model: SupervisorModel
    let view: SupervisorMandates
    /// The one that is changed; nil for a new one.
    let changing: SupervisorMandate?
    let forProgram: Bool
    let onClose: () -> Void
    @State private var draft: SupervisorMandateDraft
    @State private var perDay: String
    @State private var busy = false
    @State private var refusal: String?
    @State private var raised: Bool

    init(model: SupervisorModel, view: SupervisorMandates, draft: SupervisorMandateDraft, changing: SupervisorMandate?,
         forProgram: Bool = false, raised: Bool = false, onClose: @escaping () -> Void) {
        self.model = model; self.view = view; self.changing = changing; self.forProgram = forProgram; self.onClose = onClose
        _draft = State(initialValue: draft)
        _perDay = State(initialValue: String(draft.perDay))
        _raised = State(initialValue: raised)
    }

    private var category: SupervisorMandateCategory? { view.category(draft.category) }
    private var categories: [SupervisorMandateCategory] {
        forProgram ? view.categories.filter { view.forPrograms.contains($0.id) } : view.categories
    }
    private var change: SupervisorMandateDraft.Change { changing.map { draft.change(from: $0) } ?? .wider }
    private var problem: String? {
        if forProgram, draft.program.trimmingCharacters(in: .whitespaces).isEmpty { return "Write the name the program gives itself." }
        return draft.problem(view)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: changing == nil ? "Give a mandate" : "Change the mandate", symbol: "checkmark.shield",
                              message: forProgram
                                ? "The program answers these cards for you, up to the limits below. Every act is listed in Today."
                                : "The supervisor decides these for you, up to the limits below. Every act is listed in Today, with its reason.")
            if raised { sent } else { form }
        }
        .marvinSheet(width: 460)
    }

    // MARK: The form

    @ViewBuilder private var form: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            if forProgram {
                field("Program") {
                    TextField("Program", text: $draft.program, prompt: Text("night watch"))
                        .textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("The name the program gives itself")
                }
            }
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                field("Category") {
                    Picker("Category", selection: $draft.category) {
                        ForEach(categories) { Text($0.label).tag($0.id) }
                    }
                    .labelsHidden().fixedSize()
                    .disabled(changing != nil)
                }
                if let c = category {
                    SupervisorNote([c.what, forProgram ? nil : c.agreementLine, reach(c)].compactMap { $0 }.joined(separator: " "))
                        .padding(.leading, Self.labelWidth + MarvinSpace.m)
                }
            }
            if !forProgram {
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    field("Mode") {
                        Picker("Mode", selection: $draft.on) {
                            Text("In shadow").tag(false)
                            Text("On").tag(true)
                        }
                        .pickerStyle(.segmented).labelsHidden().fixedSize()
                    }
                    SupervisorNote(draft.on ? "It decides, and you can look it up in Today." : "It says what it would do, and does nothing.")
                        .padding(.leading, Self.labelWidth + MarvinSpace.m)
                }
                if draft.category != "open" {
                    field("Where") {
                        Picker("Where", selection: $draft.tabs) {
                            ForEach(["opened", "watched"], id: \.self) { Text(SupervisorLabels.tabs($0).capitalizedFirst).tag($0) }
                        }
                        .labelsHidden().fixedSize()
                    }
                }
            }
            if !forProgram, draft.category == "open" {
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    field("Tasks") {
                        Toggle("Opens tasks in its own words", isOn: $draft.ownWords).toggleStyle(.checkbox)
                    }
                    SupervisorNote(draft.ownWords
                        ? "A brief needs no click because of its words or its language. Tabs in auto and full run most things without asking. It can be misled by what a tab or a file says; the card says how far it is checked."
                        : "A brief that names a push, a payment, a deletion or a skipped check comes to you as a card. So does one in another language, unless its tab asks before it acts.")
                        .padding(.leading, Self.labelWidth + MarvinSpace.m)
                }
            }
            field("At most") {
                TextField("A day", text: $perDay)
                    .textFieldStyle(.roundedBorder).labelsHidden().multilineTextAlignment(.trailing).frame(width: 56)
                    .accessibilityLabel("At most, a day")
                    .onChange(of: perDay) { _, t in draft.perDay = Int(t.trimmingCharacters(in: .whitespaces)) ?? 0 }
                Text("a day").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            }
            field("Until") {
                DatePicker("Until", selection: Binding(get: { draft.expiresAt }, set: { draft.expiresAt = SupervisorMandateDraft.end(of: $0, view: view) }),
                           in: Date()...Date().addingTimeInterval(Double(view.maxDays) * 86_400), displayedComponents: .date)
                    .labelsHidden().fixedSize()
                Text("\(view.maxDays) days at the latest").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
            }
        }
        if changing == nil, let old = view.standing(draft.category, program: forProgram) {
            SupervisorNote("It takes the place of: \(old.line())")
        }
        SupervisorStaysYours()
        if let problem, busy == false { Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning) }
        SupervisorRefusal(why: refusal)
        MarvinSheetFooter {
            Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
            Button(change == .narrower ? "Narrow Now" : "Review on a Card", action: send)
                .buttonStyle(.borderedProminent)
                .disabled(problem != nil || busy || change == .none)
                .help(change == .narrower ? "Less than it may do now, so it counts at once." : "Raises a card with the exact terms. It counts when you approve that card.")
        }
    }

    private static let labelWidth: CGFloat = 76

    private func field(_ name: String, @ViewBuilder _ control: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
            Text(name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).frame(width: Self.labelWidth, alignment: .trailing)
            control()
            Spacer(minLength: 0)
        }
    }

    /// A mandate widens no tab: the level of the tab still has to allow it.
    private func reach(_ c: SupervisorMandateCategory) -> String? {
        guard !forProgram, draft.category != "open", let level = SupervisorDelegation(rawValue: c.needs) else { return nil }
        return "It counts in tabs set to “\(level.title)” or more."
    }

    // MARK: After the card is up

    @ViewBuilder private var sent: some View {
        SupervisorNote("A card in Needs you shows the terms in full. Nothing counts until you approve it there.")
        MarvinSheetFooter {
            Button("Close", action: onClose).keyboardShortcut(.cancelAction)
            Button("Show the Card") {
                onClose()
                SupervisorWorkspace.showOldestItem(model)
            }
            .buttonStyle(.borderedProminent)
        }
    }

    private func send() {
        busy = true
        let (d, m) = (draft, changing)
        Task {
            refusal = await model.change(.mandates) { pid in
                if let m, d.change(from: m) == .narrower { return d.narrowBody(projectId: pid, from: m) }
                return d.proposeBody(projectId: pid)
            }
            busy = false
            guard refusal == nil else { return }
            if let m, d.change(from: m) == .narrower { onClose() } else { raised = true }
        }
    }
}

private extension String {
    var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}
