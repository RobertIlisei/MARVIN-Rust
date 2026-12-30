// RewindSheet — "Rewind to here" (ADR-0144): the three choices, the exact
// files that would change, the ones left alone, and the call. The decisions are
// `RewindPreview` in MARVINLogic; the route is the user's alone (capability
// token, like the supervisor's).

import MARVINLogic
import SwiftUI

/// The message the sheet was opened on.
struct RewindTarget: Identifiable, Equatable {
    let turnId: String
    let projectId: String
    let sessionId: String
    var id: String { turnId }
}

extension SupervisorService {
    /// POST /api/sessions/rewind. A snapshot and a fork take longer than a
    /// status read, hence the timeout.
    func rewind(projectId: String, sessionId: String, action: String, extra: [String: Any] = [:]) async throws -> Data {
        var body: [String: Any] = ["projectId": projectId, "marvinSessionId": sessionId, "action": action]
        body.merge(extra) { _, new in new }
        return try await call("api/sessions/rewind", method: "POST", body: body, timeout: 90)
    }
}

@MainActor struct RewindSheet: View {
    let target: RewindTarget
    /// Called after a rewind ran; the caller reloads chat and files.
    let onDone: (RewindResult) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var preview: RewindPreview?
    @State private var scope: RewindScope
    @State private var error: String? = nil
    @State private var working = false

    /// `preview` is for the snapshot harness; the app leaves it nil and the
    /// sheet asks the engine when it appears.
    init(target: RewindTarget, preview: RewindPreview? = nil, onDone: @escaping (RewindResult) -> Void) {
        self.target = target
        self.onDone = onDone
        _preview = State(initialValue: preview)
        _scope = State(initialValue: preview?.defaultScope ?? .both)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            MarvinSheetHeader(
                title: "Rewind to here",
                symbol: "arrow.uturn.backward.circle",
                tint: MarvinTheme.warning,
                message: preview.map { "Back to before: \($0.message)" }
                    ?? (error == nil ? "Looking at what would change…" : nil))
                .lineLimit(4)
            if let preview {
                choices(preview)
                detail(preview)
            } else if error == nil {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity)
            }
            if let error { failure(error) }
            MarvinSheetFooter(leading: {
                Text("Can be undone until you send another message.")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }, actions: {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                // No Return: rewinding rewrites files, so it takes a click.
                ConsentButton("Rewind", for: "\(scope)") { Task { await apply() } }
                    .buttonStyle(.borderedProminent)
                    .disabled(working || preview.map { $0.unavailable(scope) != nil } ?? true)
            })
        }
        .marvinSheet(width: 520)
        .task { if preview == nil { await load() } }
    }

    private func failure(_ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(MarvinTheme.danger)
                .accessibilityHidden(true)
            Text(text)
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.textPrimary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: MarvinSpace.m)
            Button("Retry") {
                error = nil
                Task { await load() }
            }
            .controlSize(.small)
            .disabled(working)
        }
    }

    private func choices(_ preview: RewindPreview) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
            ForEach(RewindScope.allCases, id: \.self) { s in
                let why = preview.unavailable(s)
                let chosen = scope == s && why == nil
                Button {
                    scope = s
                } label: {
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                        Image(systemName: chosen ? "largecircle.fill.circle" : "circle")
                            .foregroundStyle(chosen ? Color.accentColor : MarvinTheme.textMuted)
                        VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                            Text(s.title)
                                .font(MarvinFont.label)
                                .foregroundStyle(why == nil ? MarvinTheme.textPrimary : MarvinTheme.textDisabled)
                            if let why {
                                Text(why).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        Spacer(minLength: 0)
                    }
                    .frame(minHeight: MarvinIcon.hitMinimum)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .disabled(why != nil || working)
                .accessibilityAddTraits(chosen ? .isSelected : [])
            }
        }
    }

    @ViewBuilder private func detail(_ preview: RewindPreview) -> some View {
        if preview.unavailable(scope) == nil {
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                ForEach(preview.notes(for: scope), id: \.self) { line in
                    Text(line).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        // Shown for conversation-only too when files are the point of doubt.
        if scope.includesFiles, preview.files.available {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    ForEach(preview.files.changes, id: \.path) { c in
                        fileRow(c.verb, c.path, nil)
                    }
                    ForEach(preview.files.skipped, id: \.path) { s in
                        fileRow("left alone", s.path, s.reason)
                    }
                    ForEach(preview.files.notCaptured, id: \.self) { path in
                        fileRow("left alone", path, "never captured (secret or too large)")
                    }
                }
                .padding(MarvinSpace.m)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(maxHeight: 260)
            .fixedSize(horizontal: false, vertical: true)
            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(Color(nsColor: .textBackgroundColor).opacity(0.5)))
        }
    }

    private func fileRow(_ verb: String, _ path: String, _ reason: String?) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                Text(verb)
                    .font(MarvinFont.detail.weight(.medium))
                    .foregroundStyle(reason == nil ? MarvinTheme.warning : MarvinTheme.textMuted)
                    .frame(width: 76, alignment: .leading)
                Text(path).font(MarvinFont.code).lineLimit(1).truncationMode(.middle)
                    .textSelection(.enabled)
                    .help(path)
            }
            if let reason {
                Text(reason).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                    .padding(.leading, 76 + MarvinSpace.m)
            }
        }
    }

    private func load() async {
        do {
            let data = try await SupervisorService.shared.rewind(
                projectId: target.projectId, sessionId: target.sessionId,
                action: "preview", extra: ["turnId": target.turnId])
            guard let p = RewindPreview.decode(data) else {
                error = "MARVIN couldn't read the engine's answer."
                return
            }
            preview = p
            scope = p.defaultScope ?? .conversation
        } catch {
            self.error = ErrorText.plain(error)
        }
    }

    private func apply() async {
        guard let preview else { return }
        working = true
        defer { working = false }
        do {
            let data = try await SupervisorService.shared.rewind(
                projectId: target.projectId, sessionId: target.sessionId, action: "apply",
                extra: ["turnId": target.turnId, "scope": scope.rawValue, "expect": preview.files.token])
            if let result = RewindResult.decode(data) { onDone(result) }
            dismiss()
        } catch {
            self.error = ErrorText.plain(error)
            // The list may be stale now; show the current one.
            await load()
        }
    }
}

@MainActor extension View {
    func rewindSheet(_ model: ChatPreviewModel) -> some View {
        sheet(item: Binding(get: { model.rewindTarget }, set: { model.rewindTarget = $0 })) { target in
            RewindSheet(target: target) { result in model.rewound(target, result) }
        }
    }
}
