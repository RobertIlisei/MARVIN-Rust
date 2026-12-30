// ContextDetailPopover — the status-bar "ctx" chip's click target. A
// /context-style breakdown of the context window.
//
// Headline (EXACT): resident tokens / model window, as a % with a colour bar.
// `resident` is the live SDK figure (cache_read + input) already on the bridge.
//
// Breakdown (ESTIMATED): the fixed prompt prefix from GET /api/context —
// system prompt, tools+MCP, project-context sections — plus a derived
// transcript row (resident − prefix) and the free remainder. Category rows are
// ~length/4 estimates and are labeled as such; only the headline is exact.

import SwiftUI
import MARVINLogic

@MainActor struct ContextDetailPopover: View {
    let resident: Int
    let billable: Int?
    let workDir: String?
    let model: String?
    /// The SDK's own figure for the running model (ADR-0087). Authoritative;
    /// the status-bar chip already preferred it and this panel did not.
    let reportedWindow: Int?
    let personality: String?
    let graphCalls: Int
    let fileReadCalls: Int

    /// The status bar's own copy, so both divide by the same window.
    @Binding var estimate: ContextEstimate?
    @State private var loadFailed = false

    private var window: Int {
        ContextUsageReader.resolveWindow(
            reported: reportedWindow,
            server: estimate?.contextWindow,
            modelId: model)
    }
    private var band: ContextBand {
        ContextUsageReader.band(forTokens: resident, window: window)
    }
    private var fraction: Double {
        window > 0 ? min(1.0, Double(resident) / Double(window)) : 0
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Context window")
                .font(MarvinFont.headline)
                .accessibilityAddTraits(.isHeader)

            headline

            if let est = estimate {
                breakdown(est)
            } else if loadFailed {
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                    Text("The breakdown couldn't be loaded. The figure above is still exact.")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Retry") {
                        loadFailed = false
                        Task { await load() }
                    }
                    .controlSize(.small)
                }
            } else {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text("Estimating the breakdown…")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }

            MarvinDivider()

            HStack {
                Image(systemName: "point.3.connected.trianglepath.dotted")
                    .font(.system(size: 10))
                Text("\(graphCalls) graph lookups · \(fileReadCalls) file reads")
                    .monospacedDigit()
                Spacer()
            }
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)

            Button {
                NotificationCenter.default.post(name: .marvinRequestSdkReset, object: nil)
            } label: {
                Label("Reset Context for Next Message", systemImage: "arrow.counterclockwise")
                    .font(MarvinFont.label)
            }
            .controlSize(.small)
            .help("Drops the SDK cache that's making decisions slow. The visible chat stays intact; only the next turn starts fresh.")
        }
        .padding(16)
        .frame(width: 340)
        .task { await load() }
    }

    // MARK: - Headline

    private var headline: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text("\(Int((fraction * 100).rounded()))%")
                    .font(MarvinFont.display.monospacedDigit())
                    .foregroundStyle(colour(band) == MarvinTheme.textMuted ? MarvinTheme.textPrimary : colour(band))
                Spacer()
                Text("\(fmtK(resident)) of \(fmtK(window)) used")
                    .font(MarvinFont.label.monospacedDigit())
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            .accessibilityElement(children: .combine)
            GeometryReader { geo in
                ZStack(alignment: .leading) {
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.badge, style: .continuous)
                        .fill(MarvinTheme.textMuted.opacity(0.18))
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.badge, style: .continuous)
                        .fill(colour(band))
                        .frame(width: max(2, geo.size.width * fraction))
                }
            }
            .frame(height: 6)
            Text(band.hint)
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
        }
    }

    // MARK: - Breakdown

    @ViewBuilder
    private func breakdown(_ est: ContextEstimate) -> some View {
        let prefix = est.estimate.systemPrompt + est.estimate.tools + est.estimate.projectContext.total
        let transcript = max(0, resident - prefix)
        let free = max(0, window - resident)
        VStack(spacing: 4) {
            row("System prompt", est.estimate.systemPrompt, estimated: true)
            row("Tools and MCP", est.estimate.tools, estimated: true)
            row("Project context", est.estimate.projectContext.total, estimated: true)
            ForEach(est.estimate.projectContext.sections) { s in
                row(s.label, s.approxTokens, estimated: true, indent: true)
            }
            row("Conversation", transcript, estimated: true)
            MarvinDivider().padding(.vertical, 2)
            row("Free", free, estimated: false)
        }
        .font(MarvinFont.label)

        Text("The rows are estimates (about 4 characters a token) and may not add up to the exact total.")
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func row(_ label: String, _ tokens: Int, estimated: Bool, indent: Bool = false) -> some View {
        HStack(spacing: 6) {
            if indent { Text("·").foregroundStyle(MarvinTheme.textMuted) }
            Text(label)
                .foregroundStyle(MarvinTheme.textMuted)
                .lineLimit(1)
            Spacer()
            Text(fmtK(tokens))
                .monospacedDigit()
                .foregroundStyle(indent ? MarvinTheme.textMuted : MarvinTheme.textPrimary)
        }
        .padding(.leading, indent ? MarvinSpace.m : 0)
        .accessibilityElement(children: .combine)
    }

    // MARK: - Helpers

    private func load() async {
        guard let workDir, !workDir.isEmpty else { loadFailed = true; return }
        do {
            estimate = try await ContextService.shared.fetch(
                workDir: workDir, model: model, personality: personality
            )
        } catch {
            loadFailed = true
        }
    }

    private func colour(_ band: ContextBand) -> Color {
        switch band {
        case .healthy:  return MarvinTheme.textMuted
        case .climbing: return MarvinTheme.info
        case .high:     return MarvinTheme.warning
        case .critical: return MarvinTheme.danger
        }
    }

    /// Compact "142K" / "1.0M" token label.
    private func fmtK(_ n: Int) -> String {
        if n >= 1_000_000 {
            return String(format: "%.1fM", Double(n) / 1_000_000)
        }
        if n >= 1_000 {
            return "\(Int((Double(n) / 1000).rounded()))K"
        }
        return "\(n)"
    }
}
