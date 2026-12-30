// SupervisorStopViews — the emergency stop and its end (ADR-0151).
//
// Stopping never asks: it acts at the first click and can be released.
// Releasing asks once, because everything that waited goes on with it.

import MARVINLogic
import SwiftUI

/// In the workspace header, and as a sign alone on the Sessions pane's line.
@MainActor struct SupervisorStopButton: View {
    let model: SupervisorModel
    let compact: Bool

    var body: some View {
        Group {
            if compact {
                Button(action: stop) { sign }.paneIconButton(11)
            } else {
                Button(action: stop) {
                    HStack(spacing: 4) {
                        sign
                        Text("Stop Everything")
                    }
                }
                .rowChip(.neutral)
                .fixedSize()
            }
        }
        .help("Stop Everything (⌃⌥⌘.). \(SupervisorStop.promise)")
        .accessibilityLabel("Stop everything")
        .accessibilityHint(SupervisorStop.promise)
    }

    private var sign: some View {
        Image(systemName: "octagon.fill").foregroundStyle(GitDecorationColor.deleted)
    }

    private func stop() { Task { await model.stopAll() } }
}

/// Under the workspace header for as long as everything is stopped, with the supervisor on or off.
@MainActor struct SupervisorStopPanel: View {
    let model: SupervisorModel
    let stop: SupervisorStop

    var body: some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Image(systemName: "octagon.fill")
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(GitDecorationColor.deleted)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Text(stop.headline())
                    .font(MarvinFont.label.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(stop.lines.joined(separator: " "))
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                WrapLayout(spacing: MarvinSpace.s, lineSpacing: MarvinSpace.xs) {
                    Button("Release…") { model.confirmRelease = true }
                        .rowChip(.primary)
                        .help(SupervisorStop.releaseQuestion)
                    if !stop.tabs {
                        Button("Also Stop Its Tabs") { Task { await model.stopAll(tabs: true) } }
                            .rowChip(.neutral)
                            .help("Ends the work that runs in the tabs the supervisor opened. The tabs stay open. Your own tabs go on.")
                    }
                }
                .padding(.top, 2)
            }
            Spacer(minLength: 0)
        }
        .padding(MarvinSpace.l)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
            .fill(GitDecorationColor.deleted.opacity(0.10)))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(stop.headline())
        .accessibilityValue(stop.lines.joined(separator: " "))
    }
}

extension View {
    /// The one question before a stop ends.
    func supervisorRelease(_ model: SupervisorModel, isPresented: Binding<Bool>) -> some View {
        confirmationDialog("Release the stop?", isPresented: isPresented) {
            Button("Release") { Task { await model.release() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(SupervisorStop.releaseQuestion)
        }
    }
}
