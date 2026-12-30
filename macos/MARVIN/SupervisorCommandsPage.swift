// SupervisorCommandsPage — the commands the user approved once (ADR-0152): what
// each runs, who may start it, what became of it, and the starts that wait or
// were missed.
//
// Run starts exactly the approved text. A new or changed command goes over a
// card. What a program printed is data: shown as text, only when asked for.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var commands: SupervisorPageEntry? {
        SupervisorPageEntry(
            summary: { $0.commands.value?.summary },
            needsUser: { $0.commands.value?.commands.contains { $0.stateLine != nil } ?? false },
            load: { await $0.load(.commands) },
            view: { AnyView(SupervisorCommandsView(model: $0)) })
    }
}

@MainActor struct SupervisorCommandsView: View {
    let model: SupervisorModel
    @State private var sheet: SupervisorCommandDraft?
    @State private var refusal: String?
    @State private var allMissed = false

    var body: some View {
        SupervisorAnswerView(answer: model.commands, retry: { Task { await model.load(.commands) } }) { c in
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                approved(c)
                if !c.waiting.isEmpty { starts("Waits to start", c.waiting) }
                if !c.missed.isEmpty { missed(c.missed) }
                runs(c)
                suggestions(c)
            }
        }
        .sheet(isPresented: Binding(get: { sheet != nil }, set: { if !$0 { sheet = nil } })) {
            if let d = sheet, let c = model.commands.value {
                SupervisorCommandSheet(model: model, all: c, draft: d, onClose: { sheet = nil })
            }
        }
    }

    private func act(_ body: @escaping (String) -> [String: Any]) { Task { refusal = await model.change(.commands, body) } }

    // MARK: Approved

    private func approved(_ c: SupervisorCommands) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel("Approved")
            SupervisorRefusal(why: refusal)
            if c.commands.isEmpty {
                SupervisorNote("A command is a text you approve once, like “make docs”. Then one click runs exactly that, and the supervisor, a time or an event may start it if you say so.")
            }
            ForEach(c.ordered) { one in
                SupervisorCommandRow(command: one, blocked: one.blocked(by: c.runs),
                                     run: { act { SupervisorCommand.runBody(projectId: $0, name: one.name) } },
                                     change: { sheet = SupervisorCommandDraft(one) },
                                     withdraw: { act { SupervisorCommand.withdrawBody(projectId: $0, id: one.id) } })
            }
            Button("New Command…") { sheet = SupervisorCommandDraft() }.rowChip(.primary).padding(.top, MarvinSpace.xs)
        }
    }

    // MARK: Starts and runs

    private func starts(_ title: String, _ all: [SupervisorCommandStart], over: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel(title)
            ForEach(all) { start($0, over: over) }
        }
    }

    private func missed(_ all: [SupervisorCommandStart]) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            starts("Did not start", allMissed ? all : Array(all.prefix(3)), over: true)
            if all.count > 3 {
                Button(allMissed ? "Show Fewer" : "Show All \(all.count)") { allMissed.toggle() }.buttonStyle(.link).font(MarvinFont.detail)
            }
        }
    }

    private func start(_ s: SupervisorCommandStart, over: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            WrapLayout(spacing: MarvinSpace.s, lineSpacing: 2) {
                Text(s.name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                if let short = s.code.flatMap(SupervisorLabels.refusal) { MarvinBadge(text: short) }
            }
            SupervisorNote([s.at.map { "Due \(SupervisorDates.moment($0).replacingOccurrences(of: "Yesterday", with: "yesterday"))" }, s.cause].compactMap { $0 }.joined(separator: " · "))
            if let why = SupervisorLabels.why(s.code, s.why, over: over) { SupervisorNote(why) }
        }
        .accessibilityElement(children: .combine)
    }

    private func runs(_ c: SupervisorCommands) -> some View {
        let today = c.runs.filter { $0.at.map { SupervisorDates.heading($0) == "Today" } ?? false }
        return VStack(alignment: .leading, spacing: MarvinSpace.m) {
            if !c.commands.isEmpty || !today.isEmpty {
                MarvinSectionLabel("Runs today")
                if today.isEmpty { SupervisorNote("None yet.") }
                ForEach(today) { SupervisorCommandRunRow(run: $0) }
            }
        }
    }

    // MARK: What the project suggests

    @ViewBuilder private func suggestions(_ c: SupervisorCommands) -> some View {
        let new = c.suggestions.filter { s in !c.commands.contains { $0.command == s.command } }
        if !new.isEmpty || c.suggestionsError != nil {
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel("Suggested by the project's file")
                SupervisorNote("Anyone who can write to the project can write these. Read one before you approve it; none runs from here.")
                if let e = c.suggestionsError {
                    PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "The file could not be read", detail: e), onDismiss: nil).padding(.horizontal, -10)
                }
                ForEach(new) { s in
                    HStack(alignment: .top, spacing: MarvinSpace.m) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(s.name.isEmpty ? "Unnamed" : s.name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                            Text(s.command).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textMuted).lineLimit(1).truncationMode(.tail)
                            if !s.why.isEmpty { SupervisorNote(s.why) }
                        }
                        Spacer(minLength: 0)
                        Button("Set Up…") { sheet = SupervisorCommandDraft(s) }.rowChip(.neutral).fixedSize()
                    }
                }
            }
        }
    }
}

/// One approved command: closed it says what runs and how it last went; open, every term.
@MainActor struct SupervisorCommandRow: View {
    let command: SupervisorCommand
    /// Why Run cannot be pressed.
    let blocked: String?
    let run: () -> Void
    let change: () -> Void
    let withdraw: () -> Void
    @State var open = false

    private var last: String {
        guard let l = command.last else { return "Never run" }
        return [l.outcome, l.at.map { SupervisorDates.moment($0) }].compactMap { $0 }.joined(separator: " · ")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(alignment: .top, spacing: MarvinSpace.s) {
                Button { open.toggle() } label: {
                    HStack(alignment: .top, spacing: MarvinSpace.s) {
                        Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold))
                            .foregroundStyle(MarvinTheme.textMuted).frame(width: 10, height: 16).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(command.name).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1).truncationMode(.middle)
                            if let s = command.stateLine {
                                Label(s, systemImage: "exclamationmark.triangle.fill").font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            SupervisorNote(last)
                        }
                        Spacer(minLength: 0)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityValue(open ? "expanded" : "collapsed")
                if command.stateLine == nil {
                    Button("Run", action: run).rowChip(.neutral).fixedSize().disabled(blocked != nil)
                        .help(blocked ?? "Runs the approved command now.")
                        .accessibilityLabel("Run \(command.name)")
                } else {
                    Button("Review…", action: change).rowChip(.neutral).fixedSize()
                        .help("Look at it and approve it again.")
                        .accessibilityLabel("Review \(command.name)")
                }
                PaneOverflowMenu(label: "\(command.name), options") {
                    Button("Change…", action: change)
                    Button("Withdraw", action: withdraw)
                }
            }
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                if !open {
                    Text(command.command).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textMuted).lineLimit(2).truncationMode(.tail)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if open || command.stateLine != nil {
                    if let w = command.why { SupervisorNote(w.capitalizedStart) }
                    if open {
                        SupervisorRawAct(text: command.command, label: "The exact command")
                        SupervisorNote(command.folder == "." ? "In the project's folder." : "In \(command.folder).")
                        SupervisorNote("Started by: \(command.onlyYou ? "you alone" : command.starters.prefix(1).lowercased() + command.starters.dropFirst()).")
                        SupervisorNote("\(command.limits).")
                        if !command.times.isEmpty || !command.events.isEmpty {
                            SupervisorNote(command.lateOnce ? "A start that is late still happens, once." : "A start that is late is left out.")
                        }
                    }
                }
            }
            .padding(.leading, 10 + MarvinSpace.s)
        }
        .padding(.vertical, 2)
    }
}

/// One run; what the program printed only on a click, as text.
@MainActor struct SupervisorCommandRunRow: View {
    let run: SupervisorCommandRun
    @State var open = false

    private var hasMore: Bool { run.tail != nil || run.detail != nil }
    private var symbol: (String, Color) {
        if run.isRunning { return ("circle.dotted", .accentColor) }
        return run.ok == true ? ("checkmark.circle.fill", MarvinTheme.success) : ("exclamationmark.triangle.fill", GitDecorationColor.deleted)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(alignment: .top, spacing: MarvinSpace.m) {
                Image(systemName: symbol.0).font(.system(size: 11, weight: .semibold)).foregroundStyle(symbol.1).frame(width: 14, height: 16)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(run.name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1).truncationMode(.middle)
                    SupervisorNote([run.outcome, run.at.map { SupervisorDates.moment($0) }, run.took, run.starter].compactMap { $0 }.joined(separator: " · "))
                }
                Spacer(minLength: 0)
                if hasMore {
                    Button(open ? "Hide" : "Output") { open.toggle() }.rowChip(.neutral).fixedSize()
                        .accessibilityLabel(open ? "Hide the output of \(run.name)" : "Show the output of \(run.name)")
                }
            }
            if open {
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    if let d = run.detail { SupervisorNote(d.capitalizedStart) }
                    if let t = run.tail { SupervisorRawAct(text: t, label: "The end of what it printed") }
                }
                .padding(.leading, 14 + MarvinSpace.m)
            }
        }
        .padding(.vertical, 2)
    }
}
