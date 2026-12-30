// SupervisorParts — the small views the supervisor's pages share
// (docs/design/supervisor-screens.md, "The views").
//
// Layout rules of the inspector hold for all of them (ADR-0062 / ADR-0114): no
// `GeometryReader`, no `.textSelection`, no height animation, and one layout
// for 260 and 420 pt.

import AppKit
import MARVINLogic
import SwiftUI

// MARK: - The states of an answer

/// Loading, too old, refused, silent, or the value. A value that is there stays, with the reason above it.
@MainActor struct SupervisorAnswerView<Value: Equatable & Sendable, Content: View>: View {
    let answer: SupervisorAnswer<Value>
    let retry: () -> Void
    @ViewBuilder let content: (Value) -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            if answer.problem == .tooOld {
                // Not a failure, and nothing to try again.
                SupervisorNote([SupervisorProblem.tooOld.headline, SupervisorProblem.tooOld.detail].compactMap { $0 }.joined(separator: ". "))
            } else if let p = answer.problem {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: p.headline, detail: p.detail), onAction: retry)
                    .padding(.horizontal, -10)
            }
            if let value = answer.value {
                content(value)
            } else if answer.problem == nil {
                PaneLoadingView()
            }
        }
    }
}

/// The engine's refusal of the last act, beside the control that asked. It stays until the next try.
@MainActor struct SupervisorRefusal: View {
    let why: String?

    var body: some View {
        if let why {
            PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: why))
                .padding(.horizontal, -10)
        }
    }
}

/// One sentence on what is here, or would be.
@MainActor struct SupervisorNote: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(ActText.visible(text))
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// What no right covers. On every sheet that gives one.
@MainActor struct SupervisorStaysYours: View {
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
            Image(systemName: "lock").font(.system(size: 10, weight: .medium)).foregroundStyle(MarvinTheme.textMuted)
                .accessibilityHidden(true)
            SupervisorNote(SupervisorLimits.staysYours)
        }
        .accessibilityElement(children: .combine)
    }
}

// MARK: - A right

enum SupervisorTone {
    case on, waits, wrong, plain

    var color: Color {
        switch self {
        case .on: return MarvinTheme.success
        case .waits: return MarvinTheme.warning
        case .wrong: return GitDecorationColor.deleted
        case .plain: return MarvinTheme.textMuted
        }
    }
    var symbol: String {
        switch self {
        case .on: return "checkmark.circle.fill"
        case .waits: return "circle.dashed"
        case .wrong: return "exclamationmark.triangle.fill"
        case .plain: return "circle"
        }
    }
}

/// One thing the user gave or set: its state as a sign, its name, one line in words, and what can be done about it.
@MainActor struct SupervisorRightRow<Trailing: View>: View {
    let title: String
    let line: String
    let tone: SupervisorTone
    /// A second line: how often it would have agreed, why it no longer counts.
    var detail: String? = nil
    @ViewBuilder let trailing: () -> Trailing

    var body: some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Image(systemName: tone.symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(tone.color)
                .frame(width: 14, height: 16)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                Text(line).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                if let detail { SupervisorNote(detail) }
            }
            Spacer(minLength: 0)
            trailing()
        }
        .padding(.vertical, 3)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
        .accessibilityValue([line, detail].compactMap { $0 }.joined(separator: ". "))
    }
}

// MARK: - The raw act

/// Exactly what runs, or ran: never shortened without saying so. A command, or a text such as a policy, stands as
/// it is; any other act is said in words, with its fields behind "Show Exact Act".
@MainActor struct SupervisorRawAct: View {
    private let parts: [SupervisorActPart]
    /// What it is, for VoiceOver: "The exact command".
    var label = "The exact act"
    /// The act in words; nil for a command or a text.
    private var words: String?
    @State private var whole = false
    @State private var exact = false

    init(text: String, label: String = "The exact act") {
        parts = [SupervisorActPart("", text, isCode: true)]; self.label = label
    }

    /// `tab`: the one it was done in. `heading`: what stands above it in full; the same words are not said twice.
    /// `title`: a tab's title by its id.
    init(act: SupervisorAct, tab: String? = nil, heading: String? = nil, title: (String) -> String?) {
        parts = [SupervisorActPart("", act.full, isCode: true)]
        guard !act.isCommand else { return }
        let said = act.words(tab: tab, title: title)
        words = said == heading ? "" : said
    }

    var body: some View {
        if let words {
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                if !words.isEmpty { ExactText(text: ActText(words), isCode: false) }
                Button(exact ? "Hide Exact Act" : "Show Exact Act") { exact.toggle() }
                    .buttonStyle(.link)
                    .font(MarvinFont.detail)
                if exact { box }
            }
        } else {
            box
        }
    }

    private var box: some View { ExactAct(parts: parts, isOpen: $whole, label: label, fill: MarvinTheme.elevated) }
}

// MARK: - A limit and a schedule

/// A number with its unit and its bounds. Empty means no limit where the page says so.
@MainActor struct SupervisorLimitField: View {
    let title: String
    @Binding var text: String
    /// "" keeps the place of a unit, for a field among others that have one.
    var unit: String? = nil
    var prompt = "No limit"
    /// The value now, or what the limit is for.
    var note: String? = nil
    var problem: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: MarvinSpace.s) {
                Text(title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: MarvinSpace.xs)
                TextField(title, text: $text, prompt: Text(prompt))
                    .textFieldStyle(.roundedBorder)
                    .labelsHidden()
                    .font(MarvinFont.codeSmall)
                    .multilineTextAlignment(.trailing)
                    .frame(width: 80)
                    .accessibilityLabel(title)
                    .accessibilityHint([unit ?? "", note ?? ""].filter { !$0.isEmpty }.joined(separator: ", "))
                if let unit {
                    Text(unit).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).frame(width: 22, alignment: .leading)
                        .accessibilityHidden(true)
                }
            }
            if let problem {
                Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
            } else if let note {
                SupervisorNote(note)
            }
        }
    }
}

/// A time of day on some days of the week. The days wrap under the clock at 260 pt.
@MainActor struct SupervisorScheduleRow: View {
    /// Nil while the time that is typed is not a time.
    @Binding var schedule: SupervisorSchedule?
    @State private var clock: String
    @State private var days: Set<Int>

    init(schedule: Binding<SupervisorSchedule?>) {
        _schedule = schedule
        if case .at(let at, let on)? = schedule.wrappedValue {
            _clock = State(initialValue: at)
            _days = State(initialValue: on.isEmpty ? Set(1...7) : Set(on))
        } else {
            _clock = State(initialValue: "18:00")
            _days = State(initialValue: Set(1...7))
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(spacing: MarvinSpace.s) {
                Text("At").font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                TextField("Time", text: $clock, prompt: Text("18:00"))
                    .textFieldStyle(.roundedBorder)
                    .labelsHidden()
                    .font(MarvinFont.codeSmall)
                    .frame(width: 60)
                    .accessibilityLabel("Time of day, like 18:00")
                Spacer(minLength: 0)
            }
            WrapLayout(spacing: 4, lineSpacing: 4) {
                ForEach(1...7, id: \.self) { d in
                    Button(SupervisorSchedule.dayNames[d - 1]) {
                        // At least one day stays: none would mean every day.
                        if days.contains(d) { if days.count > 1 { days.remove(d) } } else { days.insert(d) }
                    }
                    .rowChip(days.contains(d) ? .primary : .neutral)
                    .accessibilityAddTraits(days.contains(d) ? .isSelected : [])
                }
            }
            if SupervisorSchedule.clock(clock) == nil {
                Text("Write the time like 18:00.").font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning)
            }
        }
        .onChange(of: clock) { _, _ in write() }
        .onChange(of: days) { _, _ in write() }
    }

    private func write() {
        schedule = SupervisorSchedule.clock(clock).map { .at($0, days: days.count == 7 ? [] : days.sorted()) }
    }
}
