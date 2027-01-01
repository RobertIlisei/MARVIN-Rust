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
//   2. How does it reach Claude? (read /api/health, show the login or key we
//      found, and point at Settings ▸ Authentication if there is neither.)
//   3. How do I start? (a "Pick a project" button that drops them at
//      the existing WelcomeView once dismissed.)
//
// The steps:
//   Welcome  → identity + one-paragraph product framing + Continue
//   Program  → only in the build that carries no claude program (ADR-0023):
//              ask before it is downloaded
//   Setup    → credential status + Open Settings, or Get Started once there is one
//
// "Get started" flips `hasCompletedOnboarding` and the underlying
// WelcomeView re-renders so the user can pick their first project.

import MARVINLogic
import SwiftUI

@MainActor struct OnboardingView: View {
    @State private var step: Step
    @State private var credentialStatus: CredentialStatus = .checking
    @Environment(\.openSettings) private var openSettings

    private enum Step { case welcome, program, setup }

    /// The steps of this launch. One that has the program does not ask for it.
    @State private var steps: [Step]
    private let service = ClaudeProgramService.shared
    /// Instead of the service's, in the snapshot harness.
    private let shown: (package: ClaudePackage, phase: ClaudeProgramPhase)?

    /// `startAtKey` opens on the last step, `program` on the question about the
    /// claude program (snapshot harness).
    init(startAtKey: Bool = false, program: (package: ClaudePackage, phase: ClaudeProgramPhase)? = nil) {
        shown = program
        let asks = program != nil || ClaudeProgramService.shared.phase != .ready
        _steps = State(initialValue: asks ? [.welcome, .program, .setup] : [.welcome, .setup])
        _step = State(initialValue: startAtKey ? .setup : program != nil ? .program : .welcome)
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
            guard step == .setup, credentialStatus != .detected, credentialStatus != .login else { return }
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
                ForEach(steps, id: \.self) { one in
                    Circle()
                        .fill(step == one ? Color.accentColor : MarvinTheme.controlBorder)
                        .frame(width: 8, height: 8)
                }
            }
            .padding(.top, 8)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Step \((steps.firstIndex(of: step) ?? 0) + 1) of \(steps.count)")

            Spacer()
        }
        .padding(32)
    }

    // MARK: - Step routing

    @ViewBuilder
    private var stepContent: some View {
        switch step {
        case .welcome: welcomeStep
        case .program: programStep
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

                bullet("Runs on your Claude Code login on this Mac, or on an API key from the Claude Console or OpenRouter.")
                bullet("Local-first. Your code leaves this Mac only in the model requests MARVIN makes for you.")
                bullet(PermissionStrategyChoice.onboardingNote)
            }
            .padding(40)

            Spacer()
            MarvinDivider()
            HStack {
                Spacer()
                primary("Continue") { go(1) }
            }
            .padding(20)
        }
    }

    // MARK: - The claude program

    @ViewBuilder
    private var programStep: some View {
        if let package = shown?.package ?? service.package {
            let phase = shown?.phase ?? service.phase
            VStack(alignment: .leading, spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        Text(ClaudeProgramText.title)
                            .font(MarvinFont.display.weight(.semibold))

                        Text(ClaudeProgramText.why)
                            .font(MarvinFont.body)
                            .foregroundStyle(MarvinTheme.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)

                        ClaudeProgramDetails(package: package, phase: phase)
                    }
                    .padding(40)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                MarvinDivider()
                HStack(spacing: MarvinSpace.m) {
                    Button("Back") { go(-1) }
                        .buttonStyle(.bordered)
                        .disabled(phase.isFetching)

                    Spacer()

                    switch phase {
                    case .ready:
                        primary("Continue") { go(1) }
                    case .downloading, .checking:
                        Button("Cancel") { service.cancel() }
                            .controlSize(.large)
                    case .missing, .failed:
                        Button("Not Now") { service.later(); go(1) }
                            .controlSize(.large)
                        primary(phase == .missing ? "Download" : "Retry") { service.download() }
                    }
                }
                .padding(20)
            }
        }
    }

    private func go(_ by: Int) {
        guard let now = steps.firstIndex(of: step), steps.indices.contains(now + by) else { return }
        step = steps[now + by]
        if step == .setup { Task { await refreshCredentialStatus() } }
    }

    // MARK: - The credential

    private var setupStep: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 20) {
                Text("Connect to Claude")
                    .font(MarvinFont.display.weight(.semibold))

                Text(LocalizedStringKey("MARVIN uses your Claude Code login on this Mac (`claude auth login`), or an API key from the [Claude Console](https://platform.claude.com/) or [OpenRouter](https://openrouter.ai) that you paste in Settings ▸ Authentication. Anthropic asks for API keys in apps like MARVIN: [what Anthropic says](\(MarvinRepository.document("docs/security/credentials.md"))#using-your-claude-code-login)." as String))
                    .font(MarvinFont.body)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)

                credentialBanner
            }
            .padding(40)

            Spacer()
            MarvinDivider()
            HStack(spacing: MarvinSpace.m) {
                Button("Back") { go(-1) }
                    .buttonStyle(.bordered)

                Spacer()

                if credentialStatus == .detected || credentialStatus == .login {
                    primary("Get Started") { complete() }
                } else {
                    Button("Skip for Now") { complete() }
                        .controlSize(.large)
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
            }
            Spacer()
            Button("Check Again") {
                Task { await refreshCredentialStatus() }
            }
            .controlSize(.small)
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
            // Health shape: { ok, auth: { mode, ...} }
            // mode ∈ "host-credentials" | "api-key" | "oauth" | "none"
            struct H: Decodable {
                let auth: Auth?
                struct Auth: Decodable { let mode: String? }
            }
            let parsed = try? JSONDecoder().decode(H.self, from: data)
            let status: CredentialStatus
            switch parsed?.auth?.mode {
            case "api-key":                    status = .detected
            case "host-credentials", "oauth":  status = .login
            default:                           status = .missing
            }
            await MainActor.run { self.credentialStatus = status }
        } catch {
            await MainActor.run { self.credentialStatus = .missing }
        }
    }

    private func complete() {
        NativePrefs.shared.markOnboardingComplete()
    }
}
