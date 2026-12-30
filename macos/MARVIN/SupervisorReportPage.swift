// SupervisorReportPage — the status page and the daily report (ADR-0155).
//
// The state in one line, then only what has something in it: a quiet day is one
// sentence. The report time is set at once in both directions; it gives nothing.

import AppKit
import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var report: SupervisorPageEntry? {
        SupervisorPageEntry(summary: { $0.report.value?.summary }, needsUser: { $0.report.value?.error != nil },
                            load: { await $0.load(.report) }, view: { AnyView(SupervisorReportView(model: $0)) })
    }
}

@MainActor struct SupervisorReportView: View {
    let model: SupervisorModel

    var body: some View {
        SupervisorAnswerView(answer: model.report, retry: { Task { await model.load(.report) } }) { r in
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                now(r)
                SupervisorReportTime(model: model, report: r)
                past(r)
            }
        }
    }

    private func now(_ r: SupervisorReport) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            if let state = r.state {
                Text(state).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
            }
            if let error = r.error { SupervisorNote("The daily report cannot be read: \(error)") }
            if let since = r.since.map({ SupervisorDates.moment($0) }), !since.isEmpty {
                WrapLayout(spacing: MarvinSpace.m, lineSpacing: MarvinSpace.xs) {
                    SupervisorNote("Since \(since.hasPrefix("Yesterday") ? "yesterday" + since.dropFirst(9) : since)").frame(minHeight: 22)
                    if let text = r.text {
                        Button("Copy as Text") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(text, forType: .string)
                            VoiceOver.announce("Copied")
                        }
                        .rowChip(.neutral)
                    }
                }
            }
            SupervisorReportSections(model: model, sections: r.filled)
            if let why = r.shapeError { SupervisorNote("Not all of the project's own page file was used: \(why)") }
        }
    }

    @ViewBuilder private func past(_ r: SupervisorReport) -> some View {
        if !r.reports.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                MarvinSectionLabel("Reports")
                ForEach(r.reports) { one in
                    let open = model.expandedDecisions.contains(one.id)
                    let day = one.at.map { SupervisorDates.moment($0) } ?? one.day
                    Button {
                        if open { model.expandedDecisions.remove(one.id) } else { model.expandedDecisions.insert(one.id) }
                    } label: {
                        HStack(spacing: MarvinSpace.s) {
                            Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold))
                                .foregroundStyle(MarvinTheme.textMuted).frame(width: 10)
                            Text(day).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                            Spacer(minLength: 0)
                        }
                        .frame(minHeight: 24)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Report of \(day)")
                    .accessibilityValue(open ? "Open" : "Closed")
                    if open {
                        let text = SupervisorReport.read(text: one.text)
                        VStack(alignment: .leading, spacing: MarvinSpace.m) {
                            if let state = text.state { SupervisorNote(state) }
                            SupervisorReportSections(model: model, sections: text.sections)
                        }
                        .padding(.leading, 16)
                        .padding(.bottom, MarvinSpace.m)
                    }
                }
            }
        }
    }
}

/// Headings with their lines; one sentence when there is nothing under any.
@MainActor struct SupervisorReportSections: View {
    let model: SupervisorModel
    let sections: [SupervisorReport.Section]

    var body: some View {
        if sections.isEmpty { SupervisorNote("Nothing waits for you, and nothing happened.") }
        ForEach(sections) { s in
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                MarvinSectionLabel(s.title)
                ForEach(Array(s.lines.enumerated()), id: \.offset) { _, line in
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                        Text("•").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).accessibilityHidden(true)
                        Text(SupervisorCards.plain(line) { SupervisorTabTitle.known(id: $0, inbox: model.inbox) })
                            .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }
}

/// When the daily report comes. Every change that is a time is saved by itself.
@MainActor struct SupervisorReportTime: View {
    let model: SupervisorModel
    let report: SupervisorReport
    @State private var schedule: SupervisorSchedule?
    @State private var refusal: String?

    init(model: SupervisorModel, report: SupervisorReport) {
        self.model = model; self.report = report
        _schedule = State(initialValue: report.schedule)
    }

    private var isOn: Bool { report.schedule != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Daily report")
                Spacer(minLength: 0)
                PaneEnableToggle(isOn: isOn, name: "Daily report") { on in
                    let want: SupervisorSchedule? = on ? .at("18:00", days: []) : nil
                    schedule = want
                    save(want)
                }
            }
            if isOn { SupervisorScheduleRow(schedule: $schedule) }
            SupervisorNote(isOn ? "This page as it is then, kept under Reports. None is written while the supervisor is off."
                                : "Switch it on to get this page once a day, kept under Reports.")
            SupervisorRefusal(why: refusal)
        }
        // The user may still be typing the time or choosing days.
        .task(id: schedule) {
            guard let want = schedule, isOn, want != report.schedule else { return }
            try? await Task.sleep(for: .milliseconds(700))
            if !Task.isCancelled { save(want) }
        }
    }

    private func save(_ want: SupervisorSchedule?) {
        Task { refusal = await model.change(.report) { SupervisorReport.body(projectId: $0, schedule: want) } }
    }
}
