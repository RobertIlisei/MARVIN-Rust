// ChatModeToolbar — the row of per-turn behaviour controls that sits
// directly BELOW the chat input, Cursor-style: the autonomy mode
// (Ask · Agent · Plan) on the left, reasoning effort (executor + advisor)
// on the right. These used to live in the crowded top agents bar with the
// model pills; moving the "what will it do / how hard will it think"
// controls under the textarea matches Cursor / Zed and keeps the top bar
// focused on identity (models, voice, permission posture).

import MARVINLogic
import SwiftUI

@MainActor struct ChatModeToolbar: View {
    @Environment(MarvinBridge.self) private var bridge

    var body: some View {
        HStack(spacing: 6) {
            autonomyModePicker
            Spacer(minLength: 8)
            thinkingModePicker
            advisorEffortPicker
        }
        .task { await ModelList.shared.load() }
    }

    // MARK: - Autonomy mode (Ask · Agent · Plan)

    /// Autonomy-mode picker (ADR-0036): Ask · Agent · Plan — Cursor-style.
    /// Orthogonal to the auto/gated permission badge: this is *what* MARVIN
    /// may do, that is *how* its edits get confirmed. Ask = read-only;
    /// Agent = full autonomy (default); Plan = plan-first, approval-gated.
    private var autonomyModePicker: some View {
        let active = bridge.mode
        return Menu {
            ForEach(["ask", "agent", "plan"], id: \.self) { m in
                Button {
                    NativePrefs.shared.setMode(m)
                } label: {
                    Label(
                        autonomyModeLabel(m),
                        systemImage: active == m ? "checkmark" : autonomyModeIcon(m)
                    )
                }
            }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: autonomyModeIcon(active))
                    .font(.system(size: 10))
                Text(autonomyModeLabel(active))
                    .font(MarvinFont.detail)
                // ADR-0127 brief §6.8 — the supervisor narrowed this tab's posture.
                if NativePrefs.shared.activeSupervisorPostureAt != nil {
                    Image(systemName: "binoculars")
                        .font(.system(size: 9))
                        .foregroundStyle(MarvinTheme.textMuted)
                        .accessibilityLabel("set by the supervisor")
                }
                Image(systemName: "chevron.up")
                    .font(.system(size: 9))
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            .foregroundStyle(autonomyModeColour(active))
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
            )
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(supervisorPostureHelp ?? autonomyModeHelp(active))
    }

    private var supervisorPostureHelp: String? {
        guard let at = NativePrefs.shared.activeSupervisorPostureAt else { return nil }
        let f = DateFormatter()
        f.dateFormat = "HH:mm"
        return "Narrowed by the supervisor at \(f.string(from: at)) — click to change"
    }

    private func autonomyModeLabel(_ m: String) -> String {
        switch m {
        case "ask": return "Ask"
        case "plan": return "Plan"
        default: return "Agent"
        }
    }

    private func autonomyModeIcon(_ m: String) -> String {
        switch m {
        case "ask": return "bubble.left.and.text.bubble.right"
        case "plan": return "checklist"
        default: return "wand.and.stars"
        }
    }

    private func autonomyModeColour(_ m: String) -> Color {
        switch m {
        case "ask": return MarvinTheme.info
        case "plan": return MarvinTheme.plan
        default: return MarvinTheme.accentText
        }
    }

    private func autonomyModeHelp(_ m: String) -> String {
        switch m {
        case "ask":
            return "Ask — read-only. MARVIN explores and explains but cannot edit (enforced at the gate)."
        case "plan":
            return "Plan — MARVIN drafts a plan + to-do list and waits for your approval before executing."
        default:
            return "Agent — full autonomy: reads, edits, runs. The auto/gated badge controls how edits are confirmed."
        }
    }

    // MARK: - Reasoning effort (executor)

    /// Reasoning-effort picker — the full SDK ladder (Low / Medium /
    /// High / XHigh / Max). Maps to the SDK's `effort` field. A level the
    /// executor's model does not have is disabled. XHigh enables Claude's
    /// dynamic-workflow ("ultracode") path.
    private var thinkingModePicker: some View {
        let active = bridge.thinkingMode
        let levels = ModelList.shared.efforts(of: bridge.executorModel)
        return Menu {
            effortButton("low", "Low", "hare", levels: levels)
            effortButton("medium", "Medium", "gauge.with.dots.needle.33percent", levels: levels)
            effortButton("high", "High", "brain", levels: levels)
            Divider()
            effortButton("xhigh", "XHigh", "brain.head.profile", levels: levels)
            effortButton("max", "Max", "bolt.fill", levels: levels)
        } label: {
            HStack(spacing: 5) {
                Image(systemName: thinkingModeIcon(active))
                    .font(.system(size: 9))
                Text(effortLabel(active))
                    .font(MarvinFont.detail)
                Image(systemName: "chevron.up")
                    .font(.system(size: 9))
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .foregroundStyle(thinkingModeColour(active))
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
            )
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help(thinkingModeHelp(active, levels: levels))
    }

    // MARK: - Reasoning effort (advisor)

    /// Advisor-specific effort picker (ADR-0033). "follow" = inherit the
    /// executor's effort (the pre-0033 default).
    private var advisorEffortPicker: some View {
        let active = bridge.advisorThinkingMode // nil = follow executor
        let levels = ModelList.shared.efforts(of: bridge.advisorModel)
        return Menu {
            Button {
                NativePrefs.shared.setAdvisorThinkingMode(nil)
            } label: {
                Label("Follow Executor", systemImage: "arrow.turn.down.left")
            }
            Divider()
            advisorEffortButton("low", "Low", "hare", levels: levels)
            advisorEffortButton("medium", "Medium", "gauge.with.dots.needle.33percent", levels: levels)
            advisorEffortButton("high", "High", "brain", levels: levels)
            Divider()
            advisorEffortButton("xhigh", "XHigh", "brain.head.profile", levels: levels)
            advisorEffortButton("max", "Max", "bolt.fill", levels: levels)
        } label: {
            // "adv" read as an abbreviation nobody could decode (U11).
            advisorEffortLabel(active)
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .foregroundStyle(active.map(thinkingModeColour) ?? MarvinTheme.textMuted)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
            )
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel("Advisor effort")
        .accessibilityValue(active.map(effortLabel) ?? "follows the executor")
        .help(active == nil
              ? "Advisor effort: follows the executor's effort. Click to set independently."
              : "Advisor effort: \(effortLabel(active!)) — set independently of the executor.")
    }

    /// One `Text` on purpose: a borderless `Menu` draws its label as an icon
    /// plus the FIRST text only, so the old separate "adv" and value texts
    /// showed "adv" and dropped the value itself (U11).
    private func advisorEffortLabel(_ active: String?) -> some View {
        HStack(spacing: 5) {
            Image(systemName: active.map(thinkingModeIcon) ?? "arrow.turn.down.left")
                .font(.system(size: 9))
            Text("advisor \(active.map(effortLabel) ?? "follow")")
                .font(MarvinFont.detail)
            Image(systemName: "chevron.up")
                .font(.system(size: 9))
                .foregroundStyle(MarvinTheme.textMuted)
        }
    }

    // MARK: - Effort helpers

    @ViewBuilder
    private func effortButton(
        _ value: String,
        _ title: String,
        _ icon: String,
        levels: [String]
    ) -> some View {
        Button {
            NativePrefs.shared.setThinkingMode(value)
        } label: {
            Label(title, systemImage: icon)
        }
        .disabled(!levels.contains(value))
    }

    @ViewBuilder
    private func advisorEffortButton(
        _ value: String,
        _ title: String,
        _ icon: String,
        levels: [String]
    ) -> some View {
        Button {
            NativePrefs.shared.setAdvisorThinkingMode(value)
        } label: {
            Label(title, systemImage: icon)
        }
        .disabled(!levels.contains(value))
    }

    private func effortLabel(_ mode: String) -> String {
        switch mode {
        case "fast", "low": return "low"
        case "medium": return "medium"
        case "thinking", "high": return "high"
        case "xhigh": return "xhigh"
        case "max": return "max"
        default: return mode
        }
    }

    private func thinkingModeIcon(_ mode: String) -> String {
        switch mode {
        case "fast", "low": return "hare"
        case "medium": return "gauge.with.dots.needle.33percent"
        case "xhigh": return "brain.head.profile"
        case "max": return "bolt.fill"
        default: return "brain"
        }
    }

    private func thinkingModeColour(_ mode: String) -> Color {
        switch mode {
        case "fast", "low": return MarvinTheme.textMuted
        case "xhigh", "max": return MarvinTheme.accentText
        default: return .primary
        }
    }

    private func thinkingModeHelp(_ mode: String, levels: [String]) -> String {
        let runs = ModelFacts.effort(mode, among: levels)
        if runs != mode {
            return "Effort: \(effortLabel(mode)) — this model does not have it and runs at \(effortLabel(runs))."
        }
        switch mode {
        case "fast", "low":
            return "Effort: Low — minimal extended reasoning, quickest responses."
        case "medium":
            return "Effort: Medium — moderate reasoning."
        case "xhigh":
            return "Effort: XHigh — deeper than High. Enables dynamic workflows (parallel subagents for large audits/migrations)."
        case "max":
            return "Effort: Max — maximum reasoning, longest budget."
        default:
            return "Effort: High — deep reasoning when needed. Default."
        }
    }
}
