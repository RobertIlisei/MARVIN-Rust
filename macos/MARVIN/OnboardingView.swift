// OnboardingView — first-launch experience for new MARVIN users.
//
// Shown ONCE, the very first time MARVIN opens after install (or after
// `Help → Show Onboarding` is invoked manually). State lives in
// `NativePrefs.hasCompletedOnboarding`.
//
// Replaces the WelcomeView at first launch so a stranger who just ran
// `brew install --cask marvin-ai` lands somewhere that answers the
// three questions every new user has:
//
//   1. What is this thing? (one paragraph, no marketing.)
//   2. How does it reach Claude? (read /api/health: is Claude Code there, and
//      which login or key. Without them, say where to get one.)
//   3. How do I start? (a "Pick a project" button that drops them at
//      the existing WelcomeView once dismissed.)
//
// The steps:
//   Welcome  → identity + one-paragraph product framing + Continue
//   Setup    → the installation page while Claude Code is missing; then the
//              credential status + Open Settings, or Get Started once there is one
//
// "Get started" flips `hasCompletedOnboarding` and the underlying
// WelcomeView re-renders so the user can pick their first project.

import MARVINLogic
import SwiftUI

@MainActor struct OnboardingView: View {
    @State private var step: Step
    @State private var credentialStatus: CredentialStatus = .checking
    @Environment(\.openSettings) private var openSettings

    private enum Step: CaseIterable { case welcome, setup }

    /// Why no turn can run, in the engine's words. Nil: Claude Code is there.
    @State private var claudeNeeded: String?

    /// `startAtKey` opens on the last step, `claudeNeeded` without Claude Code
    /// (snapshot harness).
    init(startAtKey: Bool = false, claudeNeeded: String? = nil) {
        _step = State(initialValue: startAtKey ? .setup : .welcome)
        _claudeNeeded = State(initialValue: claudeNeeded)
    }

    private enum CredentialStatus: Equatable {
        case checking
        case detected              // an API key
        case login                 // the Claude Code login
        case missing
    }

    var body: some View {
        ZStack {
            // Reuse the WelcomeView's identity panel as the left side,
            // step content on the right. Same split, different right
            // pane content per step.
            HStack(spacing: 0) {
                identityPanel
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(MarvinTheme.background)

                MarvinDivider()

                stepContent
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(MarvinTheme.panel)
            }
        }
        .frame(minWidth: 720, minHeight: 480)
        .task { await refreshCredentialStatus() }
        // Back from the Settings window: look again without being asked.
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { _ in
            guard step == .setup, !ready else { return }
            Task { await refreshCredentialStatus(quietly: true) }
        }
    }

    // MARK: - Identity panel (matches WelcomeView's left column)

    private var identityPanel: some View {
        VStack(spacing: 16) {
            Spacer()
            Image(systemName: "brain.head.profile")
                .font(.system(size: 64, weight: .ultraLight))
                .foregroundStyle(MarvinTheme.textMuted)
                .symbolRenderingMode(.hierarchical)

            VStack(spacing: 4) {
                Text("MARVIN")
                    .font(.system(size: 36, weight: .bold, design: .monospaced))
                    .tracking(4)
                Text("Moderately Advanced Robotic\nVirtual Intelligence Network")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .multilineTextAlignment(.center)
            }

            // Stepper dots under the wordmark — gentle visual cue
            // that there's more than one screen.
            HStack(spacing: 8) {
                ForEach(Step.allCases, id: \.self) { one in
                    Circle()
                        .fill(step == one ? Color.accentColor : MarvinTheme.controlBorder)
                        .frame(width: 8, height: 8)
                }
            }
            .padding(.top, 8)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Step \(step == .welcome ? 1 : 2) of \(Step.allCases.count)")

            Spacer()
        }
        .padding(32)
    }

    // MARK: - Step routing

    @ViewBuilder
    private var stepContent: some View {
        switch step {
        case .welcome: welcomeStep
        case .setup:   setupStep
        }
    }

    // MARK: - Welcome

    private var welcomeStep: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 20) {
                Text("Welcome")
                    .font(MarvinFont.display.weight(.semibold))

                Text("MARVIN is a pair-programming assistant for your Mac. You tell it what you want to build; it reads the code, proposes a plan, edits files, runs the tests, and commits.")
                    .font(MarvinFont.body)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                Text("It works on any project you point it at. The chat sits on the right; files and source control on the left. What it learns about a project is kept in that project's `.marvin/` folder.")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)

                bullet("Works with the Claude Code you have installed, on your login there or on an API key from the Claude Console or OpenRouter.")
                bullet("Local-first. Your code leaves this Mac only in the model requests MARVIN makes for you.")
                bullet(PermissionStrategyChoice.onboardingNote)
            }
            .padding(40)

            Spacer()
            MarvinDivider()
            HStack {
                Spacer()
                primary("Continue") {
                    step = .setup
                    Task { await refreshCredentialStatus() }
                }
            }
            .padding(20)
        }
    }

    // MARK: - Claude Code and the credential

    private var ready: Bool {
        claudeNeeded == nil && (credentialStatus == .detected || credentialStatus == .login)
    }

    private var setupStep: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 20) {
                Text("Connect to Claude")
                    .font(MarvinFont.display.weight(.semibold))

                Text(LocalizedStringKey("MARVIN works with Claude Code, which you install from Anthropic and keep up to date yourself. Sign in to it in Terminal with `claude auth login`, or paste an API key from the [Claude Console](https://platform.claude.com/) or [OpenRouter](https://openrouter.ai) in Settings ▸ Authentication. Anthropic asks for API keys in apps like MARVIN: [what Anthropic says](\(MarvinRepository.document("docs/security/credentials.md"))#using-your-claude-code-login)." as String))
                    .font(MarvinFont.body)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                if let claudeNeeded {
                    banner(symbol: "exclamationmark.triangle.fill", tint: MarvinTheme.warning,
                           title: "Claude Code is needed", detail: claudeNeeded)
                } else {
                    credentialBanner
                }
            }
            .padding(40)

            Spacer()
            MarvinDivider()
            HStack(spacing: MarvinSpace.m) {
                Button("Back") { step = .welcome }
                    .buttonStyle(.bordered)

                Spacer()

                if ready {
                    primary("Get Started") { complete() }
                } else {
                    Button("Skip for Now") { complete() }
                        .controlSize(.large)
                }
                if claudeNeeded != nil {
                    primary("How to Install") { NSWorkspace.shared.open(ClaudeCode.installPage) }
                } else if !ready {
                    primary("Open Settings…") {
                        UserDefaults.standard.set(SettingsView.Tab.authentication.rawValue,
                                                  forKey: SettingsView.tabDefaultsKey)
                        openSettings()
                    }
                }
            }
            .padding(20)
        }
    }

    private func primary(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).frame(minWidth: 120)
        }
        .keyboardShortcut(.defaultAction)
        .buttonStyle(.borderedProminent)
        .controlSize(.large)
    }

    @ViewBuilder
    private var credentialBanner: some View {
        switch credentialStatus {
        case .checking:
            HStack(spacing: 10) {
                ProgressView().controlSize(.small)
                Text("Looking for a credential…").foregroundStyle(MarvinTheme.textMuted)
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(MarvinTheme.elevated)
            .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))

        case .detected:
            banner(symbol: "checkmark.seal.fill", tint: MarvinTheme.success,
                   title: "API key found", detail: "You're ready. It can be changed in Settings ▸ Authentication.")

        case .login:
            banner(symbol: "checkmark.seal.fill", tint: MarvinTheme.success,
                   title: "Claude Code login found", detail: "You're ready. You can use an API key instead in Settings ▸ Authentication.")

        case .missing:
            banner(symbol: "exclamationmark.triangle.fill", tint: MarvinTheme.warning,
                   title: "No credential yet", detail: "Chat turns will fail until you sign in to Claude Code or add an API key.")
        }
    }

    private func banner(symbol: String, tint: Color, title: String, detail: String) -> some View {
        HStack(spacing: 10) {
            Image(systemName: symbol)
                .foregroundStyle(tint)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .fontWeight(.medium)
                Text(detail)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Check Again") {
                    Task { await refreshCredentialStatus() }
                }
                .controlSize(.small)
                .padding(.top, 6)
            }
            Spacer()
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint.opacity(0.08))
        .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
    }

    // MARK: - Helpers

    private func bullet(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: "circle.fill")
                .font(.system(size: 9))
                .foregroundStyle(MarvinTheme.textMuted)
                .padding(.top, 7)
            Text(text)
                .font(MarvinFont.label)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func refreshCredentialStatus(quietly: Bool = false) async {
        if !quietly { credentialStatus = .checking }
        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/health"))
        req.cachePolicy = .reloadIgnoringLocalCacheData
        do {
            let (data, _) = try await UserKey.send(req)
            // Health shape: { ok, auth: { mode, ...}, claudeNeeded, binaryNote }
            // mode ∈ "host-credentials" | "api-key" | "oauth" | "none"
            struct H: Decodable {
                let auth: Auth?
                let claudeNeeded: Bool?
                let binaryNote: String?
                struct Auth: Decodable { let mode: String? }
            }
            let parsed = try? JSONDecoder().decode(H.self, from: data)
            let status: CredentialStatus
            switch parsed?.auth?.mode {
            case "api-key":                    status = .detected
            case "host-credentials", "oauth":  status = .login
            default:                           status = .missing
            }
            await MainActor.run {
                self.credentialStatus = status
                self.claudeNeeded = parsed?.claudeNeeded == true ? parsed?.binaryNote : nil
            }
        } catch {
            await MainActor.run { self.credentialStatus = .missing }
        }
    }

    private func complete() {
        NativePrefs.shared.markOnboardingComplete()
    }
}
