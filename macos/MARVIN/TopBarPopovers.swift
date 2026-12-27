// TopBarPopovers — Phase 5d. Native peers of the web app's
// LayoutPopover + SetupPopover (sidecar/src/components/shell/
// top-bar-popovers.tsx). Mounted as NSToolbar items in MARVINApp.
//
// Why native peers instead of letting the web popovers stand:
//
//   • The web top bar reads as a duplicate stripe inside the SwiftUI
//     shell — there's already a native NSToolbar above it. Hiding the
//     web stripe lost the popovers (the user complained); building
//     native peers gets us back to a single chrome layer.
//   • IDE feel — VS Code, Xcode, IntelliJ all surface settings +
//     panes from the title bar / toolbar, not from a content-area
//     stripe.
//   • The setters cross the bridge cleanly: each control fires a
//     marvin:set-* CustomEvent which the prefs context handles.
//     localStorage stays the source of truth.
//
// Wire shape (each setter):
//   marvin:set-personality         { value: "ultron" | "marvin" | "neutral" }
//   marvin:set-permission-strategy { value: "auto" | "gated" | "full" }
//   marvin:set-models              { executor: string|null, advisor: string|null }
//   marvin:toggle-pane             { key: "files"|"graph"|"brain"|"preview"|"terminal" }

import SwiftUI
import AppKit
import MARVINLogic

// MARK: - Layout popover

/// Toolbar popover surface for pane visibility — files / graph /
/// brain / preview / terminal. Mirrors the web LayoutPopover row
/// for row.
@MainActor struct LayoutPopoverContent: View {
    @Environment(MarvinBridge.self) private var bridge

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            MarvinSectionLabel("Show panes")
                .padding(.horizontal, 12)
                .padding(.top, 12)
                .padding(.bottom, 6)
            paneRow(
                key: "files",
                label: "Files",
                kbd: "⌘B",
                tip: "project file tree",
                active: bridge.panes.files,
                disabled: false
            )
            paneRow(
                key: "graph",
                label: "Graph",
                kbd: "⌘G",
                tip: "map of how the code connects",
                active: bridge.panes.graph,
                disabled: bridge.projectWorkDir == nil
            )
            paneRow(
                key: "brain",
                label: "Brain",
                kbd: nil,
                tip: "live view of what MARVIN is doing",
                active: bridge.panes.brain,
                disabled: false
            )
            paneRow(
                key: "preview",
                label: "Preview",
                // ^⇧P — ⇧⌘P belongs to the Command Palette. The row's own
                // toggle routes through `togglePane("preview")`, which now
                // flips the editor-surface flag rather than a bottom tab.
                kbd: "^⇧P",
                tip: "web preview, opens in the editor",
                active: bridge.panes.preview,
                disabled: bridge.projectWorkDir == nil
            )
            paneRow(
                key: "terminal",
                label: "Terminal",
                kbd: "⌘J",
                tip: "terminal in the project folder",
                active: bridge.panes.terminal,
                disabled: bridge.projectWorkDir == nil
            )
            if bridge.projectWorkDir == nil {
                Text("Graph, Preview and Terminal need an open project.")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 12)
                    .padding(.top, 6)
            }
        }
        .frame(width: 280)
        .padding(.bottom, 8)
    }

    private func paneRow(
        key: String,
        label: String,
        kbd: String?,
        tip: String,
        active: Bool,
        disabled: Bool
    ) -> some View {
        Button {
            NativePrefs.shared.togglePane(key)
        } label: {
            HStack(spacing: 8) {
                // Shown panes carry a checkmark, as in the View menu: it reads
                // as state, where an "on"/"off" pill read as the action (U19).
                Image(systemName: "checkmark")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Color.accentColor)
                    .opacity(active ? 1 : 0)
                    .frame(width: 12)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(label)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textPrimary)
                    Text(tip)
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                if let kbd {
                    Text(kbd)
                        .font(MarvinFont.codeSmall)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(active ? "shown" : "hidden")
        .accessibilityHint("Shows or hides the \(label.lowercased()) pane")
        .disabled(disabled)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .opacity(disabled ? 0.4 : 1)
    }
}

// MARK: - Models dialog

/// Sheet-presented model picker. Fetches /api/models, lets the user
/// pick an executor and advisor, dispatches `set-models` on apply.
/// Mirrors the web ModelsDialog at a smaller surface — preset cards
/// are deferred (they're ergonomic sugar; the two pickers cover the
/// functional case fully).
@MainActor struct ModelsDialog: View {
    @Environment(MarvinBridge.self) private var bridge
    @Environment(\.dismiss) private var dismiss

    @State private var executor: String? = nil
    @State private var advisor: String? = nil
    @State private var available: [ModelInfoLite] = []
    @State private var source: String = "loading"
    @State private var loadError: String? = nil
    @State private var isLoading: Bool = true
    /// ADR-0126 — helper roles from `/api/models/roles`, and the user's
    /// pick per role (nil = the role's default). `savedRoles` is what the
    /// server holds, so Apply only writes when something changed.
    @State private var roles: [HelperRole] = []
    @State private var roleChoices: [String: String] = [:]
    @State private var savedRoles: [String: String] = [:]
    @State private var roleSaveError: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            HStack(alignment: .top, spacing: MarvinSpace.m) {
                MarvinSheetHeader(
                    title: "Models",
                    message: "Which model runs your chat, and which one gives the second opinion. Leave either on Default to let MARVIN decide."
                )
                Spacer(minLength: 0)
                if source == "fallback" {
                    MarvinBadge(text: "Built-in list", tint: MarvinTheme.warning)
                        .help("The provider couldn't be reached, so this is a built-in list. It may be out of date.")
                }
            }

            if isLoading {
                ProgressView()
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 30)
            } else if let err = loadError {
                loadFailure(err)
            } else {
                pickerRow(
                    label: "Executor",
                    binding: $executor,
                    description: "Runs your chat turns"
                )
                pickerRow(
                    label: "Advisor",
                    binding: $advisor,
                    description: "Gives a second opinion on hard decisions"
                )
                // Soft floor (ADR-0033 rationale): the advisor exists to be the
                // stronger read. Warn, never block — a cheap advisor is a valid
                // choice, just rarely an accidental one.
                floorWarningBox
                if !roles.isEmpty {
                    helpers
                }
            }

            MarvinSheetFooter(leading: {
                Button("Reset to Default") {
                    executor = nil
                    advisor = nil
                    roleChoices = [:]
                }
                .buttonStyle(.borderless)
                .disabled(executor == nil && advisor == nil && roleChoices.isEmpty)
            }, actions: {
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Apply") {
                    NativePrefs.shared.setModels(executor: executor, advisor: advisor)
                    if roleChoices == savedRoles {
                        dismiss()
                    } else {
                        Task {
                            if await saveRoles() { dismiss() }
                        }
                    }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(executor == bridge.executorModel
                          && advisor == bridge.advisorModel
                          && roleChoices == savedRoles)
            })
        }
        .marvinSheet(width: 540)
        .onAppear {
            executor = bridge.executorModel
            advisor = bridge.advisorModel
            Task { await loadModels() }
        }
    }

    private func loadFailure(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Label("The model list couldn't be loaded", systemImage: "exclamationmark.triangle.fill")
                .font(MarvinFont.headline)
                .foregroundStyle(MarvinTheme.danger)
            Text(message)
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            Button("Retry") {
                loadError = nil
                isLoading = true
                Task { await loadModels() }
            }
        }
        .padding(.vertical, MarvinSpace.m)
    }

    private var helpers: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinDivider()
            Text("Helpers")
                .font(MarvinFont.headline)
                .accessibilityAddTraits(.isHeader)
            Text("The other models MARVIN runs. Default follows the provider you're signed in to.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            ScrollView {
                VStack(alignment: .leading, spacing: MarvinSpace.l) {
                    ForEach(roles) { role in
                        pickerRow(
                            label: role.label,
                            binding: roleBinding(role.role),
                            description: role.description,
                            defaultLabel: "Default (\(role.resolvedLabel))"
                        )
                    }
                }
                .padding(.trailing, MarvinSpace.m)
            }
            // A fixed height: the sheet is sized from its content, and a
            // scroll view has no height of its own to give it.
            .frame(height: 240)
            if let roleSaveError {
                Label("Couldn't save the helpers. \(roleSaveError)", systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    @ViewBuilder private var floorWarningBox: some View {
        if let floorWarning = AdvisorTierFloor.warning(
            executorTier: tier(of: executor),
            advisorTier: tier(of: advisor),
            executorPrice: completionPrice(of: executor),
            advisorPrice: completionPrice(of: advisor)
        ) {
            HStack(alignment: .top, spacing: MarvinSpace.m) {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(MarvinTheme.warning)
                Text(floorWarning)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .padding(10)
            .background(MarvinTheme.warning.opacity(0.08))
            .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
        }
    }

    /// Tier of a selected model id, from the list `/api/models` returned.
    /// nil for "default" (the runtime picks) and for an id we have no row for.
    private func tier(of modelId: String?) -> String? {
        guard let modelId else { return nil }
        return available.first(where: { $0.id == modelId })?.tier
    }

    /// Per-output-token price, when the catalogue reports one. Only OpenRouter
    /// does; the Anthropic list carries no pricing, so this is nil there and
    /// the tier comparison is the only signal — which is correct, since every
    /// Anthropic model has a tier.
    private func completionPrice(of modelId: String?) -> Double? {
        guard let modelId else { return nil }
        guard let raw = available.first(where: { $0.id == modelId })?.completionPrice else { return nil }
        return Double(raw)
    }

    private func pickerRow(
        label: String,
        binding: Binding<String?>,
        description: String,
        defaultLabel: String = "Default (MARVIN decides)"
    ) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            VStack(alignment: .leading, spacing: 0) {
                Text(label)
                    .font(MarvinFont.label.weight(.semibold))
                Text(description)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Picker("", selection: binding) {
                Text(defaultLabel).tag(String?.none)
                ForEach(["opus", "sonnet", "haiku", "other"], id: \.self) { tier in
                    let group = available.filter { $0.tier == tier }
                    if !group.isEmpty {
                        // Tier header — section text via a divider-ish entry.
                        Section(header: Text(tier.capitalized)) {
                            ForEach(group, id: \.id) { m in
                                Text(m.displayName)
                                    .tag(Optional(m.id))
                            }
                        }
                    }
                }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            // Hidden visually, but the control's accessible name (audit W4):
            // "Supervisor model", not an unnamed pop-up.
            .accessibilityLabel("\(label) model")
        }
    }

    /// Fetch /api/models and parse into a small in-process model list.
    private func loadModels() async {
        defer { isLoading = false }
        let url = ServerConfig.baseURL.appendingPathComponent("api/models")
        var req = URLRequest(url: url)
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        do {
            let (data, _) = try await URLSession.shared.data(for: req)
            struct Wire: Codable {
                struct Pricing: Codable {
                    let completion: String?
                }
                struct Model: Codable {
                    let id: String
                    let displayName: String
                    let tier: String
                    let pricing: Pricing?
                }
                let models: [Model]
                let source: String
            }
            let parsed = try JSONDecoder().decode(Wire.self, from: data)
            available = parsed.models.map {
                ModelInfoLite(
                    id: $0.id,
                    displayName: $0.displayName,
                    tier: $0.tier,
                    completionPrice: $0.pricing?.completion
                )
            }
            source = parsed.source
        } catch {
            loadError = ErrorText.plain(error)
        }
        await loadRoles()
    }

    private func roleBinding(_ role: String) -> Binding<String?> {
        Binding(
            get: { roleChoices[role] },
            set: { roleChoices[role] = $0 }
        )
    }

    /// GET /api/models/roles. A failure leaves the Helpers section out
    /// rather than failing the dialog: executor/advisor still work.
    private func loadRoles() async {
        let url = ServerConfig.baseURL.appendingPathComponent("api/models/roles")
        var req = URLRequest(url: url)
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        guard let (data, _) = try? await URLSession.shared.data(for: req),
              let parsed = try? JSONDecoder().decode(HelperRolesWire.self, from: data)
        else { return }
        roles = parsed.roles
        var choices: [String: String] = [:]
        for r in parsed.roles { if let c = r.choice { choices[r.role] = c } }
        roleChoices = choices
        savedRoles = choices
    }

    /// PATCH /api/models/roles once per row the user changed — never the whole
    /// map, which would write back every row this dialog merely loaded (the
    /// supervisor's inline pick, made after it opened, included). True when all saved.
    private func saveRoles() async -> Bool {
        let url = ServerConfig.baseURL.appendingPathComponent("api/models/roles")
        for change in HelperRoleChanges.changes(saved: savedRoles, chosen: roleChoices) {
            var req = URLRequest(url: url)
            req.httpMethod = "PATCH"
            req.setValue("1", forHTTPHeaderField: "x-marvin-client")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            let body: [String: Any] = ["role": change.role, "model": change.model.map { $0 as Any } ?? NSNull()]
            req.httpBody = try? JSONSerialization.data(withJSONObject: body)
            do {
                let (data, resp) = try await URLSession.shared.data(for: req)
                guard (resp as? HTTPURLResponse)?.statusCode == 200 else {
                    struct Err: Decodable { let error: String }
                    roleSaveError = (try? JSONDecoder().decode(Err.self, from: data))?.error ?? "The engine refused it."
                    return false
                }
                // Per row, so a later failure leaves the rows already written marked saved.
                savedRoles[change.role] = change.model
            } catch {
                roleSaveError = ErrorText.plain(error)
                return false
            }
        }
        return true
    }

    struct HelperRolesWire: Decodable {
        let roles: [HelperRole]
    }

    /// One row of `/api/models/roles` (ADR-0126).
    struct HelperRole: Decodable, Identifiable {
        struct Default: Decodable { let kind: String; let tier: String? }
        let role: String
        let label: String
        let description: String
        let `default`: Default
        let choice: String?
        let resolved: String?
        var id: String { role }
        /// What "default" means for this role right now.
        var resolvedLabel: String {
            if self.default.kind == "off" { return "off" }
            if self.default.kind == "inherit" { return "session model" }
            return resolved ?? "none available"
        }
    }

    /// Tiny mirror of /api/models's ModelInfo. Lives here because no
    /// other Swift file consumes this shape today.
    struct ModelInfoLite: Identifiable, Equatable {
        let id: String
        let displayName: String
        let tier: String
        /// Per-output-token price as the catalogue reports it (a decimal
        /// string). OpenRouter populates this; the Anthropic list does not.
        let completionPrice: String?
    }
}
