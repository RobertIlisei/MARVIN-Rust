// SettingsView — native preferences panel (⌘,). Shipped as a
// SwiftUI `Settings` scene in MARVINApp.swift, which auto-creates
// the App-menu "Settings…" item with ⌘, on macOS.
//
// Phase 1d.9. Deliberately scoped to local native affordances:
// nothing here mutates the Node sidecar, no chat / project / cost
// state lives here. The web app's existing settings popover stays
// where the user can change those — this panel is for the things
// that only make sense at the SwiftUI shell layer.

#if MARVIN_RUST
import MARVINLogic
#endif
import AppKit
import ServiceManagement
import SwiftUI

@MainActor struct SettingsView: View {
    @Environment(HealthMonitor.self) private var health
    @Environment(MarvinBridge.self) private var bridge

    /// Phase 1d.35 — bound to UserDefaults via @AppStorage. Default
    /// true so a fresh install auto-launches the sidecar on first
    /// open; users on shared machines / non-conventional clone paths
    /// can flip it off here.
    @AppStorage("marvin.autoStartSidecar") private var autoStartSidecar: Bool = true

    /// Phase 2g.1 — permission strategy the native chat sends with
    /// each /api/chat POST. Default `auto` matches the web app's
    /// daily-driver mode (no confirm prompts; full bypass). Flipping
    /// to `gated` makes every dangerous tool call (Edit / Write /
    /// unsafe Bash) raise the confirm sheet from Phase 2e.
    @AppStorage("marvin.permissionStrategy") private var permissionStrategy: String = "auto"

    /// ADR-0045 — opt-in Playwright MCP browser server. Off by default
    /// (a browser subprocess per turn is heavy). When on, MARVIN gets
    /// gated browser tools; `browser_run_code_unsafe` stays denied.
    @AppStorage("marvin.playwrightEnabled") private var playwrightEnabled: Bool = false

    /// ADR-0107 — new chat tabs start in their own git worktree (Anthropic's
    /// desktop default). Off = new tabs share the checkout; the per-tab chip
    /// switches either way.
    @AppStorage("marvin.newTabsIsolated") private var newTabsIsolated: Bool = true

    /// Phase 1d.36 — Launch-at-login toggle. The actual registration
    /// lives in SMAppService.mainApp; the @AppStorage value mirrors
    /// it so the Toggle has reactive state. We resync on appear in
    /// case the user disabled the login item via System Settings →
    /// General → Login Items (which would leave our @AppStorage
    /// value stale).
    @State private var launchAtLogin: Bool = (SMAppService.mainApp.status == .enabled)

    /// `~/.marvin/` — same default as the sidecar's MARVIN_DATA_DIR.
    /// Built fresh per access so the path resolves correctly on a
    /// fresh user (no caching).
    private var dataDirectoryURL: URL {
#if MARVIN_RUST
        RustApp.dataDir()
#else
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent(".marvin", isDirectory: true)
#endif
    }

    enum Tab: String { case general, authentication, permissions, advanced }

    /// The tab last looked at. Onboarding sets it before opening Settings.
    static let tabDefaultsKey = "marvin.settingsTab"

    @AppStorage(SettingsView.tabDefaultsKey) private var storedTab = Tab.general.rawValue
    /// Set by the snapshot harness to hold one tab.
    private let forcedTab: Tab?

    init(initialTab: Tab? = nil) {
        forcedTab = initialTab
    }

    private var tab: Binding<Tab> {
        Binding(get: { forcedTab ?? Tab(rawValue: storedTab) ?? .general },
                set: { storedTab = $0.rawValue })
    }

    var body: some View {
        TabView(selection: tab) {
            page { generalSections }
                .tabItem { Label("General", systemImage: "gearshape") }
                .tag(Tab.general)
            // The API key (Claude Console or OpenRouter). Backed by
            // /api/auth/config, persisted at ~/.marvin/auth-config.json
            // with 0600.
            page { AuthSettingsSection() }
                .tabItem { Label("Authentication", systemImage: "key") }
                .tag(Tab.authentication)
            page { permissionSections }
                .tabItem { Label("Permissions", systemImage: "hand.raised") }
                .tag(Tab.permissions)
            page { advancedSections }
                .tabItem { Label("Advanced", systemImage: "wrench.and.screwdriver") }
                .tag(Tab.advanced)
        }
        .frame(width: 520, height: 480)
        // Phase 1d.17 — match the web theme so ⌘, doesn't pop a
        // light panel against a dark session. nil falls back to
        // system preference.
        .preferredColorScheme(bridge.preferredColorScheme)
        // Phase 1d.36 — re-read launch-at-login state on appear.
        // Catches the user toggling MARVIN off in System Settings →
        // General → Login Items between Settings opens.
        .onAppear {
            launchAtLogin = (SMAppService.mainApp.status == .enabled)
        }
    }

    private func page<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        Form { content() }
            .formStyle(.grouped)
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
    }

    // MARK: - General

    @ViewBuilder private var generalSections: some View {
        Section("Startup") {
            // Phase 1d.36 — Launch at Login. SMAppService.mainApp
            // registers the .app bundle as a login item via
            // launchd; macOS 13+ replaces the older LSSharedFile
            // dance with a clean public API that doesn't need a
            // privileged helper. Failures (e.g. ad-hoc build the
            // user moved out of /Applications) surface as the
            // Toggle reverting to its previous state — quiet,
            // matches what System Settings does on a similar
            // failure, and the help tooltip explains the fix.
#if MARVIN_RUST
            Toggle("Open MARVIN Rust at login", isOn: $launchAtLogin)
                .help("Adds MARVIN Rust to your login items. Move the app to Applications first: login items can't run from a Downloads folder.")
                .onChange(of: launchAtLogin) { _, newValue in
                    applyLaunchAtLogin(newValue)
                }
#else
            Toggle("Open MARVIN at login", isOn: $launchAtLogin)
                .help("Adds MARVIN to your login items. Move the app to Applications first: login items can't run from a Downloads folder.")
                .onChange(of: launchAtLogin) { _, newValue in
                    applyLaunchAtLogin(newValue)
                }
#endif
            // Only a build without its own engine can start one: the
            // installed app always runs and restarts its own.
            if !SidecarManager.shared.isBundled {
                Toggle("Start the engine when MARVIN opens", isOn: $autoStartSidecar)
                    .help("If no engine is running when MARVIN opens, start one. Turn this off only if you run it yourself, from launchd or a terminal.")
            }
        }

        Section("New tabs") {
            Toggle("New tabs start on their own branch", isOn: $newTabsIsolated)
            note("A tab on its own branch works in a separate git worktree cut from your current HEAD, so several tabs can work at once without touching each other's files. Off: new tabs share your checkout. The + menu beside the tabs offers either; the chip in the header switches a tab later.")
        }

#if !MARVIN_RUST
        Section("Skills and plugins") {
            LibraryUpdatesSettingsRow()
        }
#endif

        Section("Browser") {
            Toggle("Browser tools for MARVIN", isOn: $playwrightEnabled)
            note("On: MARVIN can navigate, take snapshots and click in a real browser, asking before it acts. Off (default): it only takes one-off screenshots from the command line. Running arbitrary browser code is always refused.")
        }
    }

    // MARK: - Permissions

    @ViewBuilder private var permissionSections: some View {
        // Phase 2g.1 — permission strategy. Lives on its own page
        // because it's the highest-stakes setting the native chat
        // surfaces (auto = full bypass; gated = confirm dangerous
        // tools per call). Defaulting to auto matches the web app's
        // daily-driver behaviour from ADR-0015.
        Section("When MARVIN changes things") {
            Picker("Approvals", selection: $permissionStrategy) {
                Text("Gated: confirm every edit and unsafe command").tag("gated")
                Text("Auto: run and log each call, ask before leaving the worktree").tag("auto")
                Text("Full auto: skip permissions entirely").tag("full")
            }
            .pickerStyle(.inline)
            .labelsHidden()
            note("This is the default for new tabs. Auto still asks before a tab touches the shared checkout or spends CI minutes.")
            if permissionStrategy == "full" {
                // ADR-0115. Named plainly rather than softened: this is the
                // one posture where an isolated tab edits the checkout you
                // are working in, without asking.
                Label(
                    "Full auto stops asking. An isolated tab will edit your shared checkout, switch branches and rebase without a confirm. Two things still ask: a question from MARVIN itself, and anything that spends CI minutes. The structural denials stay: a subagent still cannot write, and background execution is still refused.",
                    systemImage: "exclamationmark.triangle.fill"
                )
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.warning)
                .fixedSize(horizontal: false, vertical: true)
            }
        }

        Section("Shell commands") {
            CommandSandboxSettingsRows()
        }
    }

    // MARK: - Advanced

    @ViewBuilder private var advancedSections: some View {
        Section("Engine") {
            LabeledContent("Address") {
                Text(ServerConfig.baseURLString)
                    .font(MarvinFont.code)
                    .textSelection(.enabled)
            }
            LabeledContent("State") {
                HStack(spacing: MarvinSpace.m) {
                    Text(health.state.shortLabel)
                        .foregroundStyle(health.state.isOnline ? MarvinTheme.success : MarvinTheme.warning)
                    Button("Check Connection") {
                        Task { await health.refreshNow() }
                    }
                    .controlSize(.small)
                }
            }
        }

        Section("Folders") {
            LabeledContent("MARVIN's data") {
                folder(dataDirectoryURL.path) {
                    NSWorkspace.shared.activateFileViewerSelecting([dataDirectoryURL])
                }
            }
            LabeledContent("Active project") {
                if let workDir = bridge.projectWorkDir {
                    folder(workDir) {
                        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: workDir)])
                    }
                } else {
                    Text("None open")
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }
        }

        Section("Window") {
            // NSWindow's frameAutosaveName persists position +
            // size to UserDefaults under "NSWindow Frame <name>".
            // Removing the key restores the default frame on the
            // next launch — useful when the saved frame is off-
            // screen (e.g. after disconnecting an external
            // monitor) and the user can't drag it back.
            LabeledContent("Window position") {
                Button("Reset to Default") {
                    UserDefaults.standard.removeObject(
                        forKey: "NSWindow Frame MARVINMainWindow"
                    )
                }
                .controlSize(.small)
                .disabled(UserDefaults.standard.string(forKey: "NSWindow Frame MARVINMainWindow") == nil)
            }
            note("Takes effect the next time MARVIN opens. Use it if the window opens off screen.")
        }
    }

    private func folder(_ path: String, open: @escaping () -> Void) -> some View {
        HStack(spacing: MarvinSpace.m) {
            Text((path as NSString).abbreviatingWithTildeInPath)
                .font(MarvinFont.code)
                .foregroundStyle(MarvinTheme.textMuted)
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .help(path)
            Button("Open in Finder", action: open)
                .controlSize(.small)
                .fixedSize()
        }
    }

    /// Apply a launch-at-login toggle change. SMAppService throws
    /// rather than returning a Bool, so we catch + revert the local
    /// state on failure (most common cause: app is running outside
    /// /Applications, where login items can't reach it).
    private func applyLaunchAtLogin(_ enable: Bool) {
        do {
            if enable {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
        } catch {
            NSLog("[SettingsView] launchAtLogin \(enable) failed: \(error)")
            // Revert UI to actual SMAppService state on the next
            // runloop tick — gives the user immediate visual
            // feedback that the toggle didn't take.
            DispatchQueue.main.async {
                launchAtLogin = (SMAppService.mainApp.status == .enabled)
            }
        }
    }
}
