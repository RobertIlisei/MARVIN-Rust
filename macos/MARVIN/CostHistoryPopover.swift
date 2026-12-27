// CostHistoryPopover — the status bar's cost segment popover. Moved out of
// ContentView.swift (no behaviour change) so the status-bar surfaces own their
// files.

import MARVINLogic
import SwiftUI

// Phase 5f retired CostToolbarItem and ConnectionStatusToolbarItem.
// Both used to live in the toolbar's primary-action slot; the global
// AppStatusBar now hosts the cost segment (with the same daily-
// history popover) and the connection pip (clickable to re-probe),
// so the toolbar stays focused on actions and the bottom bar owns
// status — Cursor / VS Code split.

/// Native counterpart to the web `<CostPill>` popover. Renders the
/// same fields (today / 7d / lifetime / turns / tokens) plus a
/// daily-history bar chart with day labels and immediate hover
/// feedback (matching the web pill's group-hover overlay). Phase 1d.6.
///
/// Lifted to file scope in Phase 5f so `AppStatusBar` (the new
/// global bottom strip) can reuse it from its own cost segment —
/// the toolbar pill it used to anchor was retired in the same
/// phase as part of de-duplicating top + bottom chrome.
@MainActor struct CostHistoryPopover: View {
    let summary: CostSummary
    /// The clock the plan-window expiry reads; injectable for the snapshot harness.
    var now: Date = Date()
    @State private var hoveredDay: String? = nil
    @State private var modelPeriod: ModelPeriod = .today

    enum ModelPeriod: String, CaseIterable, Identifiable {
        case today = "Today", week = "7 days"
        var id: String { rawValue }
    }

    /// Modes seen this week or today, the costliest first. Each gets its own
    /// figures — they are never one total.
    private var modes: [String] {
        var seen: [String] = []
        for (k, _) in summary.weekPeriod.modes + summary.lifetimePeriod.modes where !seen.contains(k) { seen.append(k) }
        return seen
    }

    private var visibleWindows: [CostSummary.ClaudeWindow] {
        summary.claudeWindows.filter {
            !PlanWindowClock.isExpired(resetsAt: $0.resetsAt, lastReportedAt: $0.lastReportedAt, now: now)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Cost for this project")
                .font(MarvinFont.headline)
                .accessibilityAddTraits(.isHeader)

            if modes.isEmpty {
                Text("No turns recorded yet with the current accounting.")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            ForEach(modes, id: \.self) { key in
                modeBlock(key)
            }

            if let legacy = summary.legacy {
                legacyNote(legacy)
            }

            tokenBlock

            if !summary.modelsToday.isEmpty || !summary.modelsWeek.isEmpty {
                modelBlock
            }

            if summary.openRouter != nil || summary.openRouterKey != nil {
                openRouterBlock
            }

            if !visibleWindows.isEmpty {
                claudePlanUsage
            }

            if !summary.daily.isEmpty {
                dailyChart
            }
        }
        .padding(16)
        .frame(width: 360)
    }

    @ViewBuilder
    private func modeBlock(_ key: String) -> some View {
        let mode = CostModeDisplay(key: key, plan: summary.account?.subscriptionType)
        let today = summary.todayPeriod.byAuthMode[key] ?? CostSummary.Aggregate()
        let week = summary.weekPeriod.byAuthMode[key] ?? CostSummary.Aggregate()
        let lifetime = summary.lifetimePeriod.byAuthMode[key] ?? CostSummary.Aggregate()
        let unpriced = lifetime.unpricedTurns ?? 0
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                Text(mode.title)
                    .font(MarvinFont.label.weight(.semibold))
                Text(mode.caption)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            // The three figures are the answer this popover is opened for.
            HStack(alignment: .top, spacing: MarvinSpace.m) {
                figure("Today", mode.chip(today.costUsd))
                figure("7 days", mode.chip(week.costUsd))
                figure("Total", mode.chip(lifetime.costUsd))
            }
            if unpriced > 0 {
                Text("\(unpriced.formatted()) \(unpriced == 1 ? "turn has" : "turns have") no price")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.warning)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func figure(_ label: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(value)
                .font(MarvinFont.title.monospacedDigit())
                .foregroundStyle(MarvinTheme.textPrimary)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
            Text(label)
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func legacyNote(_ legacy: CostSummary.Legacy) -> some View {
        Text("\(String(legacy.from.prefix(10))) to \(String(legacy.to.prefix(10))): \(legacy.turns.formatted()) turns recorded \(fmtUsd(legacy.costUsd)). Those entries counted each resumed session's running total as one turn's cost, so the figure overstates spend. It is not added to the totals above.")
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder
    private var tokenBlock: some View {
        let w = summary.weekPeriod.total
        let t = TokenBreakdown(uncached: w.inputTokens, cacheRead: w.cacheReadTokens ?? 0,
                               cacheWrite: w.cacheCreationTokens ?? 0, output: w.outputTokens)
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            MarvinDivider().padding(.vertical, 2)
            MarvinSectionLabel("Tokens, last 7 days (main thread)")
            row("Turns", text: w.turns.formatted())
            row("Input", text: TokenBreakdown.compact(t.totalInput))
            Text(t.inputParts)
                .font(MarvinFont.detail.monospacedDigit())
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(maxWidth: .infinity, alignment: .trailing)
            row("Output", text: TokenBreakdown.compact(t.output))
        }
        .font(MarvinFont.label)
    }

    @ViewBuilder
    private var modelBlock: some View {
        let rows = modelPeriod == .today ? summary.modelsToday : summary.modelsWeek
        VStack(alignment: .leading, spacing: 4) {
            MarvinDivider().padding(.vertical, 2)
            HStack {
                MarvinSectionLabel("By model")
                Spacer()
                Picker("Period", selection: $modelPeriod) {
                    ForEach(ModelPeriod.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                .controlSize(.small)
            }
            if rows.isEmpty {
                Text("No turns \(modelPeriod == .today ? "today" : "in the last 7 days").")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            ForEach(rows) { r in
                let mode = CostModeDisplay(key: r.authMode)
                VStack(alignment: .leading, spacing: 1) {
                    HStack {
                        Text(r.model)
                            .lineLimit(1)
                            .truncationMode(.middle)
                        Spacer()
                        // An estimated row at $0 had no price at all — say so, not "~$0.00".
                        Text(r.estimated && r.costUsd == 0 ? "no price"
                             : r.estimated && mode.isBill ? "~" + fmtUsd(r.costUsd) : mode.chip(r.costUsd))
                    }
                    // The mode is named only when several are present — the
                    // row's figure is already marked ≈ / ~ / plain.
                    Text((modes.count > 1 ? "\(mode.title) · " : "") + "\(r.turns.formatted()) \(r.turns == 1 ? "turn" : "turns") · \(TokenBreakdown.compact(r.inputTokens + r.cacheReadTokens + r.cacheCreationTokens)) in · \(TokenBreakdown.compact(r.outputTokens)) out")
                        .font(MarvinFont.detail.monospacedDigit())
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
        }
        .font(MarvinFont.code)
    }

    @ViewBuilder
    private var openRouterBlock: some View {
        VStack(alignment: .leading, spacing: 4) {
            MarvinDivider().padding(.vertical, 2)
            MarvinSectionLabel("OpenRouter's own billing")
            Text("For the whole key — every app that uses it, not only MARVIN.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
            if let k = summary.openRouterKey {
                if let d = k.usageDaily { row("Today", currency: d) }
                if let w = k.usageWeekly { row("This week", currency: w) }
                if let m = k.usageMonthly { row("This month", currency: m) }
                row("All time", currency: k.usage)
            }
            if let or = summary.openRouter {
                row("Credits bought", currency: or.totalCredits)
                row("Credits used", currency: or.totalUsage)
            }
        }
        .font(MarvinFont.label)
    }

    /// ADR-0082 — the Claude-subscription analogue of the OpenRouter credits
    /// block. Windows come from the server and nothing else: a type it has
    /// stopped sending shows dimmed with when it was last reported, and one
    /// whose refill time has passed with no report since is not shown.
    @ViewBuilder
    private var claudePlanUsage: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            MarvinDivider().padding(.vertical, 2)
            MarvinSectionLabel("Claude plan usage limits")
            ForEach(visibleWindows) { w in
                ClaudeWindowRow(window: w, now: now)
            }
        }
    }


    @ViewBuilder
    private var dailyChart: some View {
        let maxCost = max(summary.daily.map(\.costUsd).max() ?? 0, 0.0001)
        let hovered = summary.daily.first { $0.day == hoveredDay }
        VStack(alignment: .leading, spacing: 4) {
            // Header — always "last N days · max $X.YY". Earlier
            // versions swapped the right side to the hovered detail
            // and got clipped at any readable font. The hover
            // detail now lives on its own row below.
            MarvinDivider().padding(.vertical, 2)
            HStack {
                MarvinSectionLabel("Last \(summary.daily.count) active days")
                Spacer()
                Text("max \(fmtUsd(maxCost))")
                    .font(MarvinFont.detail.monospacedDigit())
                    .foregroundStyle(MarvinTheme.textMuted)
            }

            HStack(alignment: .bottom, spacing: 2) {
                ForEach(summary.daily) { entry in
                    let h = max(3.0, (entry.costUsd / maxCost) * 48.0)
                    let isHovered = entry.day == hoveredDay
                    RoundedRectangle(cornerRadius: 2, style: .continuous)
                        .fill(Color.accentColor.opacity(isHovered ? 1.0 : 0.75))
                        .frame(maxWidth: .infinity)
                        .frame(height: h)
                        .onHover { hovering in
                            hoveredDay = hovering ? entry.day : nil
                        }
                        // The day's figures are otherwise hover-only (audit W10).
                        .accessibilityElement()
                        .accessibilityLabel("\(entry.day.suffix(5)): \(fmtUsd(entry.costUsd)), \(entry.turns.formatted()) turns")
                }
            }
            .frame(height: 50, alignment: .bottom)

            // Day labels — "04-27", matching the web pill's
            // `day.slice(5)` truncation. Slightly bigger than the
            // pre-1d.8 `.caption2 + .quaternary` (which was hard to
            // read at native popover sizes); now `.caption + .tertiary`.
            HStack(spacing: 2) {
                ForEach(summary.daily) { entry in
                    Text(String(entry.day.suffix(5)))
                        .frame(maxWidth: .infinity)
                }
            }
            .font(MarvinFont.codeSmall)
            .foregroundStyle(MarvinTheme.textMuted)

            // Dedicated hover-detail row. Reserves the height even
            // when nothing is hovered so the popover doesn't reflow
            // mid-hover — a fixed-height row keeps the chart bars
            // exactly where the cursor expects them.
            HStack(spacing: 8) {
                if let h = hovered {
                    Text(String(h.day.suffix(5)))
                        .foregroundStyle(MarvinTheme.textMuted)
                    Text(fmtUsd(h.costUsd))
                        .foregroundStyle(MarvinTheme.textPrimary)
                    Spacer()
                    Text("\(h.turns.formatted()) turns")
                        .foregroundStyle(MarvinTheme.textMuted)
                } else {
                    Text("Hover a bar to see that day.")
                        .foregroundStyle(MarvinTheme.textMuted)
                    Spacer()
                }
            }
            .font(MarvinFont.detail.monospacedDigit())
            .frame(height: 18)
        }
    }

    private func row(_ label: String, currency value: Double) -> some View {
        row(label, text: fmtUsd(value))
    }

    private func row(_ label: String, text value: String) -> some View {
        HStack {
            Text(label)
                .foregroundStyle(MarvinTheme.textMuted)
            Spacer()
            Text(value)
                .monospacedDigit()
                .foregroundStyle(MarvinTheme.textPrimary)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Mirror of the web side's `fmtUsd` so a value like $0.0042
/// renders identically in both places. NumberFormatter would be
/// overkill — we want the bespoke micro-cent rendering. Lives at
/// file scope so both CostToolbarItem and CostHistoryPopover share
/// the same formatter.
/// One Claude plan window: label, percentage, bar, refill time (ADR-0082).
@MainActor private struct ClaudeWindowRow: View {
    let window: CostSummary.ClaudeWindow
    var now: Date = Date()

    /// The server's newest sized report left this window out — what is shown
    /// is the last value it sent, not the current one.
    private var absent: Bool { window.inLatestReport == false }

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack {
                Text(window.displayLabel)
                Spacer()
                if let u = window.utilization {
                    Text("\(percentLabel(u)) used")
                        .foregroundStyle(tint(u))
                } else {
                    // No `utilization` on this snapshot: either the event
                    // predates the unifiedWindows ingest (an older build) or
                    // the API did not size the window. Say that — a bare
                    // "allowed" with no number reads as a broken gauge.
                    Text(window.status == "allowed" ? "no % yet" : window.status.replacingOccurrences(of: "_", with: " "))
                        .foregroundStyle(window.status == "allowed" ? MarvinTheme.textMuted : MarvinTheme.warning)
                }
            }
            if let u = window.utilization {
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        RoundedRectangle(cornerRadius: 2)
                            .fill(MarvinTheme.textMuted.opacity(0.18))
                        RoundedRectangle(cornerRadius: 2)
                            .fill(tint(u))
                            .frame(width: max(2, geo.size.width * min(max(u, 0), 1)))
                    }
                }
                .frame(height: 5)
            }
            HStack(spacing: 6) {
                if let r = window.resetsAt {
                    Text("resets \(resetLabel(epoch: r))")
                }
                if window.utilization == nil {
                    Text("· fills on the next turn").foregroundStyle(MarvinTheme.textMuted)
                }
                if window.isUsingOverage == true {
                    Text("· using overage").foregroundStyle(MarvinTheme.warning)
                }
            }
            .font(MarvinFont.detail.monospacedDigit())
            .foregroundStyle(MarvinTheme.textMuted)
            if let at = window.lastReportedAt {
                Text(absent
                     ? "not in the latest report · \(PlanWindowClock.lastReported(at, now: now))"
                     : PlanWindowClock.lastReported(at, now: now))
                    .font(MarvinFont.detail)
                    .foregroundStyle(absent ? MarvinTheme.warning : MarvinTheme.textMuted)
            }
        }
        .font(MarvinFont.label)
        .accessibilityElement(children: .combine)
    }

    private func percentLabel(_ u: Double) -> String {
        "\(Int((u * 100).rounded()))%"
    }

    private func tint(_ u: Double) -> Color {
        if absent { return MarvinTheme.textMuted }
        if window.status == "rejected" || u >= 0.9 { return MarvinTheme.danger }
        if window.status == "allowed_warning" || u >= 0.7 { return MarvinTheme.warning }
        return MarvinTheme.success
    }

    private func resetLabel(epoch: Double) -> String {
        let date = Date(timeIntervalSince1970: epoch)
        let remaining = date.timeIntervalSince(now)
        let clock = date.formatted(date: .omitted, time: .shortened)
        if remaining <= 0 { return "now" }
        let h = Int(remaining) / 3600
        let m = (Int(remaining) % 3600) / 60
        let span = h > 0 ? "\(h)h \(m)m" : "\(m)m"
        return remaining < 86_400 ? "in \(span) (\(clock))" : date.formatted(date: .abbreviated, time: .shortened)
    }
}

private func fmtUsd(_ v: Double) -> String {
    if v == 0 { return "$0.00" }
    if v < 0.01 { return String(format: "$%.4f", v) }
    return String(format: "$%.2f", v)
}

// ConnectionStatusToolbarItem retired in Phase 5f — see the comment
// next to the CostToolbarItem retirement above. The pip + clickable
// re-probe live in AppStatusBar's connectionPip now.

/// Bridge to the underlying `NSWindow` for things SwiftUI's `Window`
/// scene doesn't expose (Phase 1c: `frameAutosaveName`). Phase 1+
/// may grow more uses; keep them all flowing through here so the
/// `view.window` resolution + main-thread dispatch lives in one place.
