// AuthSettingsSection — which credential turns use: an API key from the Claude
// Console or OpenRouter, or the user's Claude Code login. What Anthropic says
// about the login is in docs/security/credentials.md.
//
// Backed by the sidecar's GET / POST / DELETE /api/auth/config which
// stores the choice (and the optional API key) at
// `~/.marvin/auth-config.json` with `0600`.
//
// Resolution precedence (in `sidecar/packages/runtime/src/auth.ts`):
//   1. file: mode=api-key + key   →  use that key
//   2. file: mode=cli             →  force host-credentials, ignore env
//   3. no file (default)          →  ANTHROPIC_API_KEY env, then host
//
// The raw key never leaves this view — POST sends it once, every GET
// gets the masked `keyHint` (last 4 chars only). On save the field is
// cleared so a stale draft can't sit in memory.

import MARVINLogic
import SwiftUI

struct AuthConfigStatus: Decodable {
    let config: ConfigBody
    let effective: EffectiveBody

    struct ConfigBody: Decodable {
        let mode: String?       // "cli" | "api-key" | null (no file)
        let provider: String?   // "anthropic" | "openrouter" | null
        let keyHint: String?    // "…wxyz" | null
        let savedAt: String?    // ISO timestamp | null
    }

    struct EffectiveBody: Decodable {
        let mode: String        // "host-credentials" | "api-key" | "oauth" | "none"
        let credentialHint: String?
        let error: String?
    }
}

/// Which Claude Code a turn runs on, or where to get one.
@MainActor struct ClaudeCodeSection: View {
    let engine: SidecarHealth
    @Environment(HealthMonitor.self) private var health

    var body: some View {
        Section("Claude Code") {
            if let used = ClaudeCode.inUse(version: engine.claudeVersion, path: engine.claudeBinary) {
                LabeledContent("In use") {
                    Text(used)
                        .font(MarvinFont.code)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .textSelection(.enabled)
                }
            } else {
                Label(engine.binaryNote ?? ClaudeCode.headline, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.warning)
                    .fixedSize(horizontal: false, vertical: true)
                HStack {
                    Link(ClaudeCode.link, destination: ClaudeCode.installPage)
                    Spacer()
                    Button("Check Again") { Task { await health.refreshNow() } }
                }
            }
        }
    }
}

@MainActor struct AuthSettingsSection: View {
    @Environment(HealthMonitor.self) private var health
    @State private var status: AuthConfigStatus?
    @State private var draftMode: String = "api-key"  // local picker state
    @State private var draftProvider: String = "anthropic"
    @State private var draftKey: String = ""          // SecureField draft
    @State private var inFlight: Bool = false
    @State private var lastError: String?
    @State private var confirmReset = false

    /// Only a click saves: reading the stored mode into the picker must not
    /// write it back.
    private var modeSelection: Binding<String> {
        Binding(get: { draftMode }, set: { mode in
            guard mode != draftMode else { return }
            draftMode = mode
            lastError = nil
            if mode == "cli" {
                // No key to type, so apply immediately.
                Task { await save(mode: "cli", key: nil) }
            }
        })
    }

    var body: some View {
        if case .online(let engine) = health.state, engine.claudeNeeded != nil {
            ClaudeCodeSection(engine: engine)
        }
        Section {
            Picker("Credential", selection: modeSelection) {
                Text("API key").tag("api-key")
                Text("Claude Code login").tag("cli")
            }
            .pickerStyle(.inline)
            .labelsHidden()
            .disabled(inFlight)

            if draftMode == "cli" {
                errorLine
            }

            if draftMode == "api-key" {
                Picker("Provider", selection: $draftProvider) {
                    Text("Anthropic").tag("anthropic")
                    Text("OpenRouter").tag("openrouter")
                }
                .pickerStyle(.inline)
                .disabled(inFlight)

                LabeledContent("API key") {
                    HStack(spacing: 8) {
                        SecureField(draftProvider == "openrouter" ? "sk-or-…" : "sk-ant-…", text: $draftKey)
                            .labelsHidden()
                            .textFieldStyle(.roundedBorder)
                            .disabled(inFlight)
                            .onSubmit {
                                guard !inFlight, !draftKey.trimmingCharacters(in: .whitespaces).isEmpty else { return }
                                Task { await save(mode: "api-key", provider: draftProvider, key: draftKey) }
                            }
                        Button("Save") {
                            Task { await save(mode: "api-key", provider: draftProvider, key: draftKey) }
                        }
                        .disabled(inFlight || draftKey.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                }
                errorLine
            }

            if let s = status {
                LabeledContent("In use") {
                    Text(effectiveLabel(s.effective))
                        .font(MarvinFont.code)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                if let warning = credentialWarning(s.effective) {
                    Label(warning, systemImage: "exclamationmark.triangle.fill")
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if s.config.mode != nil {
                    HStack {
                        if let savedAt = s.config.savedAt {
                            Text("Saved \(Self.readable(savedAt))")
                                .font(MarvinFont.detail)
                                .foregroundStyle(MarvinTheme.textMuted)
                        }
                        Spacer()
                        Button("Remove Saved Choice…") {
                            confirmReset = true
                        }
                        .disabled(inFlight)
                        .confirmationDialog(
                            "Remove the saved credentials?",
                            isPresented: $confirmReset,
                            titleVisibility: .visible
                        ) {
                            Button("Remove", role: .destructive) {
                                Task { await clear() }
                            }
                            Button("Cancel", role: .cancel) {}
                        } message: {
#if MARVIN_RUST
                            Text("Deletes ~/.marvin-rust/auth-config.json. MARVIN then uses ANTHROPIC_API_KEY from the environment, or your Claude Code login if there is one. A pasted API key can't be recovered.")
#else
                            Text("Deletes ~/.marvin/auth-config.json. MARVIN then uses ANTHROPIC_API_KEY from the environment, or your Claude Code login if there is one. A pasted API key can't be recovered.")
#endif
                        }
#if MARVIN_RUST
                        .help("Removes ~/.marvin-rust/auth-config.json, the saved key included.")
#else
                        .help("Removes ~/.marvin/auth-config.json, the saved key included.")
#endif
                    }
                }
            }

        } header: {
            Text("API key")
        } footer: {
            Text(LocalizedStringKey("An API key comes from the [Claude Console](https://platform.claude.com/) or [OpenRouter](https://openrouter.ai) and is billed for use. Your Claude Code login (`claude auth login`) counts towards your Claude plan; Anthropic asks for API keys in apps like MARVIN. [What Anthropic says](\(MarvinRepository.document("docs/security/credentials.md"))#using-your-claude-code-login)" as String))
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .task { await refresh() }
    }

    private func credentialWarning(_ e: AuthConfigStatus.EffectiveBody) -> String? {
        switch e.mode {
        case "none":
            return "No credential yet. Chat turns will fail until you save a key or sign in to Claude Code."
        default:
            return nil
        }
    }

    private static func readable(_ iso: String) -> String {
        let parser = ISO8601DateFormatter()
        parser.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let plain = ISO8601DateFormatter()
        guard let date = parser.date(from: iso) ?? plain.date(from: iso) else { return iso }
        return date.formatted(date: .abbreviated, time: .shortened)
    }

    @ViewBuilder private var errorLine: some View {
        if let err = lastError {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                Label(err, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if status == nil {
                    Button("Retry") {
                        lastError = nil
                        Task { await refresh() }
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    /// The route's own sentence when it sent one, else the status.
    private static func refusal(_ data: Data, status: Int) -> String {
        let body = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        return (body?["message"] as? String) ?? (body?["error"] as? String) ?? "The engine answered HTTP \(status)."
    }

    // MARK: - Networking

    private func endpoint() -> URL {
        ServerConfig.baseURL.appendingPathComponent("api/auth/config")
    }

    private func refresh() async {
        do {
            var req = URLRequest(url: endpoint())
            req.cachePolicy = .reloadIgnoringLocalCacheData
            let (data, _) = try await UserKey.send(req)
            let next = try JSONDecoder().decode(AuthConfigStatus.self, from: data)
            await MainActor.run {
                self.status = next
                // Sync the picker to the file. With no file, show the key
                // field: it is the next step.
                self.draftMode = next.config.mode ?? "api-key"
                self.draftProvider = next.config.provider ?? "anthropic"
            }
        } catch {
            await MainActor.run { self.lastError = "Couldn't read the key settings. \(ErrorText.plain(error))" }
        }
    }

    private func save(mode: String, provider: String? = nil, key: String?) async {
        await MainActor.run {
            self.inFlight = true
            self.lastError = nil
        }
        defer { Task { @MainActor in self.inFlight = false } }

        var req = URLRequest(url: endpoint())
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        var body: [String: String] = ["mode": mode]
        if let p = provider {
            body["provider"] = p
        }
        if let k = key?.trimmingCharacters(in: .whitespaces), !k.isEmpty {
            body["apiKey"] = k
        }
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)

        do {
            let (data, resp) = try await UserKey.send(req)
            if let http = resp as? HTTPURLResponse, http.statusCode >= 400 {
                await MainActor.run { self.lastError = Self.refusal(data, status: http.statusCode) }
                return
            }
            let next = try JSONDecoder().decode(AuthConfigStatus.self, from: data)
            await MainActor.run {
                self.status = next
                // Clear the SecureField draft so a stale key can't sit
                // around. The user's choice is now persisted; if they
                // need to update the key later, they re-enter it.
                self.draftKey = ""
            }
        } catch {
            await MainActor.run { self.lastError = "Couldn't save. \(ErrorText.plain(error))" }
        }
    }

    private func clear() async {
        await MainActor.run {
            self.inFlight = true
            self.lastError = nil
        }
        defer { Task { @MainActor in self.inFlight = false } }

        var req = URLRequest(url: endpoint())
        req.httpMethod = "DELETE"
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        do {
            let (data, resp) = try await UserKey.send(req)
            if let http = resp as? HTTPURLResponse, http.statusCode >= 400 {
                await MainActor.run { self.lastError = Self.refusal(data, status: http.statusCode) }
                return
            }
            let next = try JSONDecoder().decode(AuthConfigStatus.self, from: data)
            await MainActor.run {
                self.status = next
                self.draftMode = next.config.mode ?? "api-key"
                self.draftProvider = next.config.provider ?? "anthropic"
                self.draftKey = ""
            }
        } catch {
            await MainActor.run { self.lastError = "Couldn't remove the credentials. \(ErrorText.plain(error))" }
        }
    }

    private func effectiveLabel(_ e: AuthConfigStatus.EffectiveBody) -> String {
        switch e.mode {
        case "host-credentials":
            return "Claude Code login"
        case "api-key":
            return "API key · \(e.credentialHint ?? "")"
        case "oauth":
            return "Claude OAuth token"
        case "none":
            return "nothing"
        default:
            return e.mode
        }
    }
}
