// ClaudeProgramViews — asks before Anthropic's claude program is downloaded
// (ADR-0023): as a step of the onboarding, and as a sheet on a later launch.

import MARVINLogic
import SwiftUI

/// What is fetched, from whom, how big it is, and how far it is.
@MainActor struct ClaudeProgramDetails: View {
    let package: ClaudePackage
    let phase: ClaudeProgramPhase

    private var text: ClaudeProgramText { ClaudeProgramText(package) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: MarvinSpace.l, verticalSpacing: MarvinSpace.s) {
                ForEach(text.facts, id: \.name) { fact in
                    GridRow {
                        Text(fact.name).foregroundStyle(MarvinTheme.textMuted)
                        Text(fact.value)
                            .foregroundStyle(MarvinTheme.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .font(MarvinFont.label)

            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                if phase != .ready {
                    Text(ClaudeProgramText.without)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Link("Anthropic's Terms", destination: ClaudeProgramText.terms)
            }
            .font(MarvinFont.label)

            state
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    @ViewBuilder
    private var state: some View {
        switch phase {
        case .missing:
            EmptyView()
        case .downloading(let bytes):
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                ProgressView(value: Double(min(bytes, package.downloadBytes)), total: Double(package.downloadBytes))
                    .accessibilityLabel("Download")
                Text(text.progress(bytes))
                    .font(MarvinFont.detail.monospacedDigit())
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        case .checking:
            HStack(spacing: MarvinSpace.m) {
                ProgressView().controlSize(.small)
                Text("Checking the download…")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        case .failed(let error):
            notice("exclamationmark.triangle.fill", MarvinTheme.warning, text.problem(error))
        case .ready:
            notice("checkmark.seal.fill", MarvinTheme.success, "The program is in place. It is checked each time MARVIN starts.")
        }
    }

    private func notice(_ symbol: String, _ tint: Color, _ words: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
            Image(systemName: symbol)
                .foregroundStyle(tint)
                .accessibilityHidden(true)
            Text(words)
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(MarvinSpace.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint.opacity(0.08), in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
    }
}

/// The same question on a later launch, for example after an update of MARVIN.
@MainActor struct ClaudeProgramSheet: View {
    let package: ClaudePackage
    let phase: ClaudeProgramPhase
    let onDownload: () -> Void
    let onCancel: () -> Void
    let onClose: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            MarvinSheetHeader(title: ClaudeProgramText.title, symbol: "arrow.down.circle.fill",
                              tint: MarvinTheme.info, message: ClaudeProgramText.why)
            ClaudeProgramDetails(package: package, phase: phase)
            MarvinSheetFooter {
                switch phase {
                case .ready:
                    Button("Done", action: onClose).keyboardShortcut(.defaultAction)
                case .downloading, .checking:
                    Button("Cancel", action: onCancel).keyboardShortcut(.cancelAction)
                case .missing, .failed:
                    Button("Not Now", action: onClose).keyboardShortcut(.cancelAction)
                    Button(phase == .missing ? "Download" : "Retry", action: onDownload)
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .marvinSheet(width: 480)
        .interactiveDismissDisabled(phase.isFetching)
    }
}

/// Shows the sheet over the main window.
struct ClaudeProgramQuestion: ViewModifier {
    @State private var service = ClaudeProgramService.shared

    func body(content: Content) -> some View {
        content.sheet(isPresented: $service.asking) {
            if let package = service.package {
                ClaudeProgramSheet(package: package, phase: service.phase, onDownload: service.download,
                                   onCancel: service.cancel, onClose: service.later)
            }
        }
    }
}
