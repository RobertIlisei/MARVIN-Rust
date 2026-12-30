// ContentView — main window.
//
// Three states wired to HealthMonitor.state:
//   • connecting — soft "starting up" message + spinner
//   • online     — native SwiftUI chat/file-tree/terminal/source-control
//                  shell, talking to the sidecar's `/api/**` routes over
//                  `http://127.0.0.1:3030`. No browser or WKWebView is
//                  involved — the sidecar's own UI was removed (ADR-0075);
//                  it's an API-only backend now.
//   • offline    — the failure reason, plus a copyable command for
//                  starting the sidecar.

import MARVINLogic
import SwiftUI


@MainActor struct ContentView: View {
    /// ADR-0086 — update prompt, presented from the root so it shows
    /// whatever pane arrangement the user is in.
    @State private var updateService = UpdateService.shared

    @Environment(HealthMonitor.self) private var health
    @Environment(MarvinBridge.self) private var bridge

    /// Phase 1d.35 — gate the auto-start-sidecar attempt so it
    /// fires at most once per launch. Without this flag, every
    /// health probe that returns offline would spawn another
    /// `bin/marvin start` process — which is harmless because the
    /// shell script idempotents itself, but generates spurious
    /// processes and confuses tail-the-launchd-log workflows.
    @State private var autoStartAttempted = false

    /// Phase 5d — toolbar popover open state. Each popover is bound
    /// to a discrete bool so opening one auto-dismisses the other
    /// (SwiftUI `.popover(isPresented:)` only allows one at a time
    /// per anchor). Phase 5e dropped the Setup popover (its controls
    /// moved under the chat input as a Cursor-style agents footer);
    /// modelsDialogOpen now opens from the ChatAgentsFooter scope,
    /// not the toolbar.
    @State private var layoutPopoverOpen = false
    @State private var quickOpenOpen = false
    @State private var symbolSearchOpen = false
    @State private var buildTaskOpen = false
    @State private var commandPaletteOpen = false
    @State private var goToLineOpen = false
    /// Latched once the preview has been opened, so the `WKWebView` is created
    /// lazily but never destroyed by a tab switch.
    /// Brief §13.2 — the Supervisor workspace mounts on its first open.
    @State private var supervisorWorkspaceMounted = false
    @State private var previewEverOpened = false
    @State private var shortcutsOpen = false
    /// F-03 — when this window started waiting for the sidecar.
    @State private var connectingSince = Date()

    /// Height of the brain pane above the chat, in points.
    ///
    /// `@AppStorage` rather than `@State` because this split used to be a
    /// `VSplitView` whose position `SplitViewAutosave` persisted across
    /// launches; dropping the split view must not drop that. See
    /// `brainDivider` for why the split view is gone.
    @AppStorage("marvin.brainHeight") private var brainHeight: Double = 280

    var body: some View {
        // Phase 5f — outermost VStack so the global bottom status bar
        // (AppStatusBar) spans the full window width below every pane.
        // Cursor / VS Code / IntelliJ all do this — the bottom strip is
        // app-scoped chrome, not a per-pane affordance. Sits flush
        // against the window's bottom edge so the transition from
        // content to chrome is one visual surface.
        VStack(spacing: 0) {
            mainContent
                // Hairline under the title bar — the toolbar and the
                // content are the same fill now (flat theme), so without
                // this the top edge has no definition (user, 2026-08-29).
                .overlay(alignment: .top) {
                    Rectangle().fill(MarvinTheme.border).frame(height: 1)
                }
            AppStatusBar()
                .environment(bridge)
                .environment(health)
                .modifier(WorkingRulesQuestion(projectId: bridge.activeProjectId))
        }
        .frame(minWidth: 480, minHeight: 320)
        .preferredColorScheme(bridge.preferredColorScheme)
        // ADR-0086 — a newer release is out. Sheet rather than a banner: it
        // is a decision, and it appears at most once per released version.
        .sheet(isPresented: Binding(
            get: { updateService.pending != nil },
            set: { if !$0 { updateService.dismiss() } }
        )) {
            if let d = updateService.pending {
                UpdatePromptView(
                    decision: d,
                    onSkip: { updateService.skip(d.latest) },
                    onLater: { updateService.dismiss() },
                    onRelease: { updateService.openReleasePage(d.latest) }
                )
            }
        }
        .task { updateService.start() }
        .background(WindowAccessor { window in
            window.setFrameAutosaveName("MARVINMainWindow")
            // Match the window's own fill to the theme so the split
            // views' live-resize gaps and the title bar blend instead of
            // flashing the system window color.
            window.backgroundColor = MarvinTheme.backgroundNSColor
        })
        .toolbar { toolbarContent }
        // Flat solid title bar instead of the system's translucent
        // material — matches the rest of the Antigravity-redesign
        // pass. Traffic lights / drag region are untouched; only the
        // fill color changes. Bundled into one ViewModifier (rather
        // than two chained `.toolbarBackground` calls) because the
        // outer body is already a very long modifier chain and two
        // more generic calls pushed the type-checker over its time
        // budget ("unable to type-check in reasonable time").
        .modifier(FlatToolbarBackground())
        .sheet(isPresented: $quickOpenOpen) {
            QuickOpenSheet()
                .environment(bridge)
        }
        .sheet(isPresented: $symbolSearchOpen) {
            SymbolSearchSheet()
                .environment(bridge)
        }
        .sheet(isPresented: $buildTaskOpen) {
            BuildTaskSheet()
                .environment(bridge)
        }
        .sheet(isPresented: $shortcutsOpen) {
            ShortcutsHelpSheet()
        }
        .modifier(
            CommandSurfaces(
                bridge: bridge,
                paletteOpen: $commandPaletteOpen,
                goToLineOpen: $goToLineOpen
            )
        )
        .onChange(of: bridge.shortcutsTriggerCount) { _, _ in
            shortcutsOpen = true
        }
        .onChange(of: bridge.quickOpenTriggerCount) { _, _ in
            if bridge.projectWorkDir != nil {
                quickOpenOpen = true
            }
        }
        .onChange(of: bridge.symbolSearchTriggerCount) { _, _ in
            if bridge.projectWorkDir != nil {
                symbolSearchOpen = true
            }
        }
        .onChange(of: bridge.buildTaskTriggerCount) { _, _ in
            if bridge.projectWorkDir != nil {
                buildTaskOpen = true
            }
        }
#if MARVIN_RUST
        .navigationTitle(bridge.webTitle.map { "\($0) — MARVIN Rust" } ?? RustApp.name)
#else
        .navigationTitle(bridge.webTitle ?? "MARVIN")
#endif
        .navigationSubtitle(composeSubtitle())
        // ADR-0107 — the dock badge counts confirms and questions waiting
        // across EVERY session of the project, from the session registry.
        // (It used to parse `bridge.webTitle`, which nothing has written since
        // the WebView was removed — so it was permanently zero.)
        .onChange(of: SessionRegistry.shared.needsYouCount) { _, count in
            updateDockBadge(count: count)
        }
        .onChange(of: bridge.projectWorkDir ?? "") { _, newWorkDir in
            updateRepresentedURL(workDir: newWorkDir.isEmpty ? nil : newWorkDir)
            if !newWorkDir.isEmpty {
                Task { await DiagnosticsService.shared.refresh(workDir: newWorkDir) }
                // Language servers are per-project: the old project's
                // servers are shut down and its diagnostics dropped, or
                // they would keep publishing about a tree nobody has open.
                LSPService.shared.activate(root: newWorkDir)
            }
        }
        .onChange(of: health.state.isOffline) { _, isOffline in
            maybeAutoStartSidecar(isOffline: isOffline)
        }
        .task {
            maybeAutoStartSidecar(isOffline: health.state.isOffline)
        }
    }

    /// The pre-status-bar app body. Three connection states (connecting
    /// / online / offline). Pre-Phase-5f this was the entire body;
    /// 5f wraps it under a VStack so AppStatusBar sits below.
    @ViewBuilder
    private var mainContent: some View {
        ZStack {
            MarvinTheme.background
                .ignoresSafeArea()
            switch health.state {
            case .connecting:
                StartupConnectingView(
                    since: connectingSince,
                    tabCount: savedTabCount,
                    onShowLog: revealSidecarLog,
                    onRetry: { Task { await health.refreshNow() } }
                )
            case .online:
                if bridge.projectWorkDir == nil {
                    // No active project. First-launch users hit
                    // OnboardingView — a brief welcome + credential
                    // check. Subsequent launches drop straight to
                    // WelcomeView (the existing project picker).
                    // hasCompletedOnboarding flips when the user
                    // dismisses OnboardingView's last step.
                    if !NativePrefs.shared.hasCompletedOnboarding {
                        OnboardingView()
                            .transition(.opacity)
                    } else {
                        WelcomeView()
                            .environment(bridge)
                            .transition(.opacity)
                    }
                } else {
                // IDE-style split: the left pane and the work area, one
                // draggable NSSplitView handle between them. The work area (editor
                // column + chat column) is plain SwiftUI — see `workArea` for why
                // the editor/chat divider is not a second split.
                HSplitView {
                    // `files` / `brain` pane toggles (⌘B, layout
                    // popover) gate their panes here — before
                    // 2026-07-03 the flags were written but never
                    // read (the stale-buttons audit finding).
                    // Conditional removal resets the divider on
                    // toggle (`sidebarWidth` puts it back), and hiding
                    // the brain actually stops its Metal render loop.
                    if bridge.panes.files {
                        LeftPane()
                            // minWidth is the RAIL's width, not the sidebar's:
                            // dragging the divider left past LeftPane's own
                            // collapse threshold hides the content and leaves
                            // the icon rail, the way VS Code / Antigravity do.
                            // Clamping at 200 was what made the pane "remain at
                            // an exact size" (user, 2026-08-29).
                            .frame(minWidth: 45, idealWidth: 260)
                            // "v2": the split had three children until W-11; saved
                            // frames for three do not apply to two (see the note on
                            // `SplitViewAutosave.name`).
                            .background(SplitViewAutosave(name: "marvin.main.v2", leadingWidth: sidebarWidth.value))
                            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { sidebarWidth.value = $0 }
                    }
                    workArea
                        .frame(minWidth: 320)
                        // The work area takes a window resize; the sidebar keeps
                        // its width. Without this the split shares it out by ratio
                        // (321 pt became 208 going from 1700 to 1100 wide). It also
                        // opens the sidebar at 100 pt when no divider is saved, so
                        // `SplitViewAutosave` sets the first width.
                        .layoutPriority(1)
                }
                } // end else (project active)
            case .offline(let reason):
#if MARVIN_RUST
                StartupOfflineView(
                    text: StartupScreenText.offline(
                        isBundled: SidecarManager.shared.isBundled,
                        logPath: "~/Library/Logs/MARVIN Rust/engine.log",
                        engine: SidecarManager.shared.engineState
                    ),
                    reason: reason,
                    canStartSidecar: SidecarDevLauncher.binaryPath != nil,
                    onRestartEngine: { SidecarManager.shared.restart() },
                    onShowLog: revealSidecarLog,
                    onStartSidecar: SidecarDevLauncher.start,
                    onRetry: { Task { await health.refreshNow() } }
                )
#else
                StartupOfflineView(
                    text: StartupScreenText.offline(
                        isBundled: SidecarManager.shared.isBundled,
                        logPath: "~/Library/Logs/MARVIN/sidecar.log",
                        engine: SidecarManager.shared.engineState
                    ),
                    reason: reason,
                    canStartSidecar: SidecarDevLauncher.binaryPath != nil,
                    onRestartEngine: { SidecarManager.shared.restart() },
                    onShowLog: revealSidecarLog,
                    onStartSidecar: SidecarDevLauncher.start,
                    onRetry: { Task { await health.refreshNow() } }
                )
#endif
            }
        }
    }

    /// The sidebar's width, to open it at again. A reference type: recording a
    /// width during layout must not be a state write (see `LeftPane.updateCollapsed`).
    private final class SidebarWidth { var value: CGFloat = 260 }
    @State private var sidebarWidth = SidebarWidth()

    /// Draggable split between the brain pane and the chat.
    ///
    /// A plain divider with a drag gesture, NOT a `VSplitView` — the same move
    /// `LeftPane.toolsDivider` made, for the same reason, one level up.
    ///
    /// This was a `VSplitView` nested inside the outer `HSplitView`, and each
    /// bridges to its own `NSSplitView`. MARVIN died to AppKit's runaway-pass
    /// breaker on 2026-09-01 (`MARVIN-2026-09-01-164458.ips`) with the storm
    /// monitor's first capture that named our own structure rather than
    /// "somewhere in SwiftUI". Five storms, one ring, split view inside split
    /// view in the ancestry each time:
    ///
    ///     SystemSplitView.updateNSViewController
    ///      → SplitViewCoordinator.formCurrentItems
    ///       → SplitViewContentProvider.updateRootViewForItem
    ///        → NSHostingView.setRootView          ← re-roots mid-pass
    ///         → NSHostingView.setNeedsUpdate
    ///          → NSView.setNeedsUpdateConstraints ← re-dirties the window
    ///
    /// The outer split's update pass re-roots the inner split's hosting view,
    /// which marks the window as needing another Update Constraints pass. The
    /// window held 78 views; AppKit raises once the passes outnumber them, and
    /// `+[NSApplication _crashOnException:]` makes that fatal (ADR-0062). One
    /// un-nested `HSplitView` cannot close that ring.
    private var brainDivider: some View {
        MarvinDivider()
            // A 1px hairline is not a drag target. The padding widens the hit
            // area without moving anything, which is what AppKit's own split
            // dividers do.
            .padding(.vertical, 2)
            .contentShape(Rectangle())
            .onHover { inside in
                if inside { NSCursor.resizeUpDown.push() } else { NSCursor.pop() }
            }
            .gesture(
                DragGesture(minimumDistance: 1)
                    .onChanged { value in
                        // The brain is ABOVE the divider, so dragging DOWN
                        // grows it — translation adds, the mirror image of
                        // `LeftPane.toolsDivider`. Clamped to a band rather
                        // than measured against the pane: measuring needs a
                        // `GeometryReader`, and inserting views into this
                        // hierarchy is what made the runaway-pass breaker
                        // fatal in v0.1.93.
                        let next = brainHeight + value.translation.height
                        brainHeight = min(max(next, 120), 720)
                    }
            )
    }

    /// Native NSToolbar contents — extracted so the outer body can
    /// stay focused on the VStack composition (mainContent +
    /// AppStatusBar).
    ///
    /// Phase 5f de-duplicated chrome: project picker, connection
    /// status, and the cost pill all moved to the `AppStatusBar`
    /// at the bottom of the window so they only render once. The
    /// toolbar keeps only ACTIONS — Layout, Quick Open. Cursor /
    /// VS Code use the same split (status at the bottom, actions at
    /// the top) so the user's eye learns one rule.
    @ToolbarContentBuilder
    private var toolbarContent: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            Button {
                layoutPopoverOpen.toggle()
            } label: {
                Label("Layout", systemImage: "rectangle.3.group")
            }
            .help("Toggle panes — files, graph, brain, preview, terminal")
            .popover(
                isPresented: $layoutPopoverOpen,
                arrowEdge: .bottom
            ) {
                LayoutPopoverContent()
                    .environment(bridge)
            }
        }
        ToolbarItem(placement: .navigation) {
            Button {
                quickOpenOpen = true
            } label: {
                Label("Quick Open", systemImage: "magnifyingglass")
            }
            // ⌘P is owned by Window ▸ Quick Open File….
            .disabled(bridge.projectWorkDir == nil)
            .help(bridge.projectWorkDir == nil
                  ? "Open a project to use Quick Open (⌘P)"
                  : "Quick Open file (⌘P)")
        }
    }

    /// Auto-start gate. Reads UserDefaults for the user opt-out,
    /// resolves a marvin binary, and at most once per session
    /// fires `startSidecar()`. The attempt is fire-and-forget —
    /// success is visible via the next health probe, failure shows
    /// up as the offline view continuing to render with manual
    /// affordances.
    private func maybeAutoStartSidecar(isOffline: Bool) {
        // A bundled app runs and respawns its own sidecar (ADR-0142); a second
        // one from a repo clone would fight it for the port.
        guard isOffline,
              !SidecarManager.shared.isBundled,
              !autoStartAttempted,
              autoStartEnabled,
              SidecarDevLauncher.binaryPath != nil
        else { return }
        autoStartAttempted = true
        SidecarDevLauncher.start()
    }

    /// User pref — defaults to true (silently auto-start), set
    /// to false via Settings → "Auto-start sidecar at launch".
    /// UserDefaults is read on every offline transition so a flip
    /// in Settings takes effect on the next probe without needing
    /// a relaunch.
    private var autoStartEnabled: Bool {
        let defaults = UserDefaults.standard
        if defaults.object(forKey: "marvin.autoStartSidecar") == nil {
            // First read — populate the default explicitly so the
            // Settings toggle has a known starting state to render.
            defaults.set(true, forKey: "marvin.autoStartSidecar")
            return true
        }
        return defaults.bool(forKey: "marvin.autoStartSidecar")
    }

    /// Set the macOS Dock badge to a non-empty count, or clear it.
    private func updateDockBadge(count: Int) {
        NSApp.dockTile.badgeLabel = count > 0 ? String(count) : ""
    }

    /// ADR-0021 M5: WebView removed. The middle pane is now purely native —
    /// workPaneSplit directly, with folder-drop forwarded to ProjectsService.
    /// Tabs that have been activated at least once — see `bottomPanesArea`.
    @State private var mountedBottomTabs: Set<BottomPanelTab> = []

    private var webIsland: some View {
        workPaneSplit
            .onDrop(of: [.fileURL], isTargeted: nil) { providers in
                handleFolderDrop(providers: providers)
            }
    }

    /// Vertical split between the editor (top) and the bottom panes
    /// (preview / terminal). The VSplitView stays in the hierarchy at
    /// all times so the divider position survives pane toggles — a
    /// conditional if/else would recreate the NSSplitView each time,
    /// resetting the saved position. When no bottom pane is active the
    /// bottom child collapses to zero height; the system hides the
    /// divider automatically when a subview is collapsed.
    private var workPaneSplit: some View {
        let hasBottomPane = bridge.panes.bottom.isOpen
        return VSplitView {
            editorArea
                .frame(minHeight: 120)
                .background(SplitViewAutosave(name: "marvin.work"))
            bottomPanesArea
                .frame(
                    minHeight: hasBottomPane ? 120 : 0,
                    idealHeight: hasBottomPane ? 280 : 0,
                    maxHeight: hasBottomPane ? .infinity : 0
                )
        }
    }

    /// Editor surface — file viewer when there's an active tab,
    /// native empty-state hint otherwise.
    /// Editor surface — browser preview, file viewer, or the empty hint.
    ///
    /// The preview takes precedence when open, and is deliberately NOT a file
    /// tab: it is not a document, so it never enters `bridge.openFiles` and
    /// never appears in the open-files bar. Every IDE the user compares MARVIN
    /// to opens a browser here rather than in the drawer beside the terminal
    /// (user, 2026-08-31) — it was a bottom-panel tab until then.
    ///
    /// Mounted only once opened, and kept mounted after: a `WKWebView` is
    /// expensive to create, and losing the page (and its scroll position)
    /// every time the user glances at a file would make the preview useless
    /// for watching a running app.
    @ViewBuilder
    private var editorArea: some View {
        let supervisor = SupervisorModel.shared
        ZStack {
            if bridge.selectedFilePath?.isEmpty == false {
                FileViewerView().transition(.opacity)
            } else {
                WorkPaneEmptyHint().transition(.opacity)
            }
            if previewEverOpened {
                PreviewPaneView()
                    .environment(bridge)
                    .keptMounted(active: bridge.panes.previewOpen)
            }
            // Brief §13.2 — the Supervisor workspace ranks above the preview.
            // Mounted on its first open and kept at full size afterwards, hidden
            // by opacity, so its scroll position and composer draft survive a
            // close without the zero-frame `keptMounted` gives a slot.
            if supervisorWorkspaceMounted {
                let open = supervisor.workspaceOpen
                SupervisorWorkspaceCentre(model: supervisor)
                    .opacity(open ? 1 : 0)
                    .allowsHitTesting(open)
                    .disabled(!open)
                    .accessibilityHidden(!open)
            }
        }
        // The cross-fade between the empty hint and the file viewer. It sits on the
        // content, INSIDE the split views: on `webIsland` it also animated the
        // editor column's width when W-11 made that change with the file (an
        // animated NSSplitView layout is the ADR-0062 loop; 10-24 split resizes per
        // toggle measured, 0-4 without).
        .animation(.easeOut(duration: 0.18), value: bridge.selectedFilePath)
        .onChange(of: bridge.panes.previewOpen, initial: true) { _, open in
            if open { previewEverOpened = true }
        }
        .onChange(of: supervisor.workspaceOpen, initial: true) { _, open in
            if open { supervisorWorkspaceMounted = true }
        }
        // §13.8 — an open from OUTSIDE the workspace (Files, Search, Source
        // Control, Quick Open) dismisses it; one from inside (a ground, a log
        // link) is marked `innerOpenPath` and opens under it.
        .onChange(of: bridge.selectedFilePath) { _, path in
            guard supervisor.workspaceOpen, let path, !path.isEmpty, path != supervisor.innerOpenPath else { return }
            supervisor.closeWorkspace()
        }
    }

    /// W-11 — what the editor column has to show decides the layout, nothing
    /// measured (see `WorkAreaLayout`).
    private var workAreaMode: WorkAreaLayout.Mode {
        WorkAreaLayout.mode(.init(
            hasOpenFile: bridge.selectedFilePath?.isEmpty == false,
            previewOpen: bridge.panes.previewOpen,
            supervisorWorkspaceOpen: SupervisorModel.shared.workspaceOpen,
            bottomPanelOpen: bridge.panes.bottom.isOpen
        ))
    }

    /// The widest the editor/chat divider lets the chat be, in points.
    private static let chatWidthRange: ClosedRange<Double> = 320...1600
    private static let editorMinWidth: Double = 320

    /// The editor column and the chat column.
    ///
    /// W-11. This used to be the second and third children of one `HSplitView`.
    /// Collapsing the middle child there (measured: `window-work-area`) did not
    /// give its width to the chat — AppKit gave it to the LEFT pane, so the file
    /// tree grew to 1700 pt and the chat stayed 854. SwiftUI has no handle on
    /// which neighbour a split view feeds, and the nearest AppKit one
    /// (`setHoldingPriority`) means reaching into the view SwiftUI owns, which
    /// ADR-0062 says not to. So the left pane is the split's only other child, and
    /// this is an `HStack` whose layout rule is `WorkAreaLayout`: a change here
    /// never resizes the split, so the left pane and its autosaved width do not
    /// move at all when a file opens or closes.
    ///
    /// The editor/chat divider is a hand-drawn drag handle like `brainDivider`
    /// (and `LeftPane.toolsDivider`), for the same reason they are not split views:
    /// a second `NSSplitView` is what the 2026-09-01 runaway-pass crash was made of.
    /// The chat's width is `marvin.chatWidth`; the editor takes the rest.
    ///
    /// The editor column is collapsed, not removed, when the chat fills the window:
    /// the preview page, the Supervisor workspace's draft and the terminal's
    /// scrollback stay mounted. Its content keeps a 320 pt minimum INSIDE the
    /// zero-width frame, so nothing is laid out at width 0 (the text-measurement
    /// oscillation of 2026-09-12 needed exactly that).
    private var workArea: some View {
        let mode = workAreaMode
        let fills = mode == .chatFills
        return HStack(spacing: 0) {
            webIsland
                // NOT `.clipped()` / `.clipShape` / `.mask`. A clip here strips the safe
                // area from the column's AppKit split view (measured 25.11.2026,
                // `window-editor`): the editor's tab bar and file header, 61 pt, were
                // laid out under the 52 pt title bar, and the editor read as having lost
                // its tabs and its Markdown toggle. The collapsed column is hidden with
                // opacity instead, which keeps the safe area; `EditorSourceGuard` fails
                // the build on a clip here.
                .frame(minWidth: Self.editorMinWidth)
                .frame(minWidth: fills ? 0 : Self.editorMinWidth, maxWidth: fills ? 0 : .infinity)
                .opacity(fills ? 0 : 1)
                .allowsHitTesting(!fills)
                .accessibilityHidden(fills)
            chatDivider
                .frame(width: fills ? 0 : 5)
                .opacity(fills ? 0 : 1)
                .allowsHitTesting(!fills)
            chatColumn(fills: fills)
                // Split: the chat is `chatWidth` wide (less if the window cannot
                // give the editor its minimum). Fills: it takes the window, held to
                // a reading measure by `chatColumn` and centred here.
                .frame(minWidth: fills ? 320 : Self.editorMinWidth,
                       maxWidth: fills ? .infinity : splitChatWidth)
        }
        // The one measurement, and it cannot feed back: this view's width is the
        // split's (a fixed child of `HSplitView`), not a function of its content.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { w in
            LayoutOscillationProbe.record("workArea", size: CGSize(width: w, height: 0))
            workAreaWidth = Double(w)
        }
        // NB: no `.animation` here either — see the note on the split above.
    }

    /// Measured width of `workArea`; 0 until the first pass, read as "unknown".
    @State private var workAreaWidth: Double = 0
    /// The chat's width while the editor column is showing.
    @AppStorage("marvin.chatWidth") private var chatWidth: Double = 640
    @State private var chatWidthAtDragStart: Double?

    private var splitChatWidth: Double {
        let room = workAreaWidth > 0 ? workAreaWidth - Self.editorMinWidth - 5 : .infinity
        return max(Self.chatWidthRange.lowerBound, min(chatWidth, room, Self.chatWidthRange.upperBound))
    }

    private func chatColumn(fills: Bool) -> some View {
        // Right pane mirrors the web `side` aside —
        // brain on top of chat, split by a plain draggable
        // divider. NOT a `VSplitView`: see `brainDivider`.
        VStack(spacing: 0) {
            if bridge.panes.brain {
                BrainPaneView()
                    .frame(height: brainHeight)
                brainDivider
            }
            // Brief §13.2 — while the Supervisor workspace is open and
            // the supervisor enabled, its inspector covers the chat.
            // An opaque overlay on a still-mounted, full-width chat
            // (the pinned tab's mechanism): nothing reflows, and no
            // transcript is zero-framed.
            ChatPreviewView()
                .frame(minHeight: 200, maxHeight: .infinity)
                // R2-13 — the inspector covers the chat BELOW its tab
                // strip, so the strip's states stay visible and a tab is
                // one click away. (It used to cover the strip too, and the
                // whole view was `.disabled`, which the strip then could
                // not escape.) A click in the strip's band also closes
                // the workspace: the tab the user picks is the tab shown.
                .overlay {
                    if supervisorCovers {
                        SupervisorInspector(model: SupervisorModel.shared,
                                            showsStateLine: !bridge.panes.brain)
                            .padding(.top, WorkAreaLayout.chatTabStripInset)
                            .transition(.opacity)
                    }
                }
                .simultaneousGesture(
                    SpatialTapGesture().onEnded { tap in
                        guard supervisorCovers, WorkAreaLayout.isInTabStrip(y: tap.location.y) else { return }
                        SupervisorModel.shared.closeWorkspace()
                    }
                )
        }
        // W-11 — held to a reading measure while the chat fills the window,
        // centred by the caller; unbounded in the split.
        .frame(maxWidth: WorkAreaLayout.chatMaxWidth(fills ? .chatFills : .split) ?? .infinity)
    }

    /// Draggable edge between the editor and the chat: dragging LEFT widens the chat.
    private var chatDivider: some View {
        MarvinDivider()
            .padding(.horizontal, 2)
            .contentShape(Rectangle())
            .onHover { inside in
                if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
            }
            .gesture(
                // Global coordinates: the handle moves while it is dragged, so a
                // local translation would chase itself.
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { value in
                        let start = chatWidthAtDragStart ?? splitChatWidth
                        chatWidthAtDragStart = start
                        let next = start - value.translation.width
                        chatWidth = max(Self.chatWidthRange.lowerBound, min(next, Self.chatWidthRange.upperBound))
                    }
                    .onEnded { _ in chatWidthAtDragStart = nil }
            )
    }

    /// §13.2 — the right column is the supervisor's only while it is enabled.
    private var supervisorCovers: Bool {
        let s = SupervisorModel.shared
        return SupervisorWorkspace.coversRightColumn(open: s.workspaceOpen, mode: s.status?.mode)
    }

    /// The bottom panel: a tab strip and one visible pane (plan §D).
    ///
    /// Was four independent panes in an `HSplitView` when 2+ were on and a
    /// bare `if/else` chain when 1 was — so toggling 1→2 swapped view
    /// identity and destroyed each pane's `@State`, and Problems was
    /// unreachable unless its status-bar pill happened to be rendering.
    /// Now every tab stays mounted (`keptMounted`), so terminal scrollback
    /// and scroll offsets survive a switch.
    @ViewBuilder
    private var bottomPanesArea: some View {
        let panel = bridge.panes.bottom
        VStack(spacing: 0) {
            BottomPanelTabStrip(
                panel: panel,
                errorCount: bridge.errorCount,
                warningCount: bridge.warningCount
            )
            MarvinDivider()
            ZStack {
                // Gated on first activation so an unopened Graph tab never
                // pays for a WKWebView it may never show.
                if mountedBottomTabs.contains(.problems) {
                    DiagnosticsPanelView().environment(bridge)
                        .keptMounted(active: panel.activeTab == .problems)
                }
                if mountedBottomTabs.contains(.terminal) {
                    TerminalPaneView().environment(bridge)
                        .keptMounted(active: panel.activeTab == .terminal)
                }
                if mountedBottomTabs.contains(.graph) {
                    GraphPaneView().environment(bridge)
                        .keptMounted(active: panel.activeTab == .graph)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        // Both transitions mount, via the one pure rule (BottomPanelMounting).
        // Watching `activeTab` alone was the bug: this area stays in the
        // hierarchy while the panel is shut (see `workPaneSplit`), so that
        // observer fired once at launch with the panel closed and mounted
        // nothing, and OPENING the panel does not change `activeTab` — so the
        // Terminal tab rendered an empty ZStack with no shell behind it.
        // Each observer builds the state from the NEW value it was handed,
        // rather than trusting what `panel` captured — the two must not
        // disagree about which transition just happened.
        .onChange(of: panel.activeTab, initial: true) { _, tab in
            mountedBottomTabs = BottomPanelMounting.mounted(
                mountedBottomTabs, after: BottomPanelState(isOpen: panel.isOpen, activeTab: tab))
        }
        .onChange(of: panel.isOpen, initial: true) { _, open in
            mountedBottomTabs = BottomPanelMounting.mounted(
                mountedBottomTabs, after: BottomPanelState(isOpen: open, activeTab: panel.activeTab))
        }
    }

    /// Resolve dropped NSItemProviders to file URLs, take the first
    /// directory, and forward it to the web side as a `marvin:
    /// dropped-folder` CustomEvent. Skips files (not directories) so
    /// the user can't accidentally add a stray .txt as a "project".
    /// Returns true to tell SwiftUI we've consumed the drop —
    /// otherwise the WebView's default file-drop handler kicks in
    /// and would try to navigate to file:// (which navigationDelegate
    /// already blocks but the visual feedback would be wrong).
    // ADR-0021 M2 — ProjectsService.addProject replaces the web-side
    // `dropped-folder` dispatch. No confirmation dialog: the drop is
    // intentional, immediate project switch is the feedback.
    private func handleFolderDrop(providers: [NSItemProvider]) -> Bool {
        guard let provider = providers.first else { return false }
        provider.loadObject(ofClass: URL.self) { url, _ in
            guard let url else { return }
            var isDir: ObjCBool = false
            let exists = FileManager.default.fileExists(
                atPath: url.path,
                isDirectory: &isDir
            )
            guard exists, isDir.boolValue else { return }
            Task { @MainActor in
                try? await ProjectsService.shared.addProject(
                    workDir: url.path,
                    name: url.lastPathComponent
                )
            }
        }
        return true
    }

    /// Set NSWindow.representedURL on the main window so the title
    /// bar shows the project folder's Finder icon. Looking up the
    /// window via NSApp.windows is fine for our single-main-window
    /// app; if the migration ever goes multi-window, this needs to
    /// take a window reference instead.
    private func updateRepresentedURL(workDir: String?) {
        let aboutTitle = "About MARVIN"
        guard let mainWindow = NSApp.windows.first(where: { $0.title != aboutTitle }) else {
            return
        }
        if let workDir, !workDir.isEmpty {
            mainWindow.representedURL = URL(fileURLWithPath: workDir)
        } else {
            mainWindow.representedURL = nil
        }
    }

    /// Compose the NSWindow subtitle from the bridge state. Three
    /// shapes: empty (no project), "$project" (no git), or
    /// "$project · $branch" with an optional dirty pip suffix.
    private func composeSubtitle() -> String {
        guard let project = bridge.projectName else { return "" }
        guard let branch = bridge.branch else { return project }
        let dirty = bridge.branchDirtyCount > 0 ? " ●" : ""
        return "\(project) · \(branch)\(dirty)"
    }

    // MARK: - States (the screens themselves: StartupViews.swift)

    /// Tabs a relaunch restores, read from what the registry persisted. The
    /// registry itself starts only once the sidecar answers.
    private var savedTabCount: Int? {
        let prefix = "marvin.chatTabs."
        var saved: [String: [String]] = [:]
        for (key, value) in UserDefaults.standard.dictionaryRepresentation() where key.hasPrefix(prefix) {
            if let tabs = value as? [String] { saved[String(key.dropFirst(prefix.count))] = tabs }
        }
        return StartupScreenText.savedTabCount(saved: saved, activeProjectId: bridge.activeProjectId)
    }

    /// F-02 — the sidecar log in Finder, or its folder when nothing was written yet.
    private func revealSidecarLog() {
        guard let url = SidecarManager.shared.logPath else { return }
        if FileManager.default.fileExists(atPath: url.path) {
            NSWorkspace.shared.activateFileViewerSelecting([url])
        } else {
            NSWorkspace.shared.open(url.deletingLastPathComponent())
        }
    }
}

@MainActor private struct FlatToolbarBackground: ViewModifier {
    func body(content: Content) -> some View {
        content
            .toolbarBackground(MarvinTheme.background, for: .windowToolbar)
            .toolbarBackground(.visible, for: .windowToolbar)
    }
}

@MainActor private struct WindowAccessor: NSViewRepresentable {
    let onWindow: (NSWindow) -> Void

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        // The view isn't attached to a window during makeNSView —
        // defer until the next runloop tick when the window hierarchy
        // has resolved.
        DispatchQueue.main.async {
            if let window = view.window {
                onWindow(window)
            }
        }
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {}
}

/// Tiny inline code block — selectable, monospaced, subtly framed.
/// Avoids pulling in SwiftUI Text styling tricks the user might
/// override globally later.
/// Not a style choice: that body already sits near SwiftUI's type-checking
/// budget (it blew it once before, recorded in the roadmap), and six more
/// chained modifiers tipped it over with "unable to type-check this
/// expression in reasonable time". A `ViewModifier` is a separate
/// type-checking context, so its cost is paid separately.
@MainActor private struct CommandSurfaces: ViewModifier {
    let bridge: MarvinBridge
    @Binding var paletteOpen: Bool
    @Binding var goToLineOpen: Bool

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $paletteOpen) {
                CommandPaletteSheet().environment(bridge)
            }
            .sheet(isPresented: $goToLineOpen) {
                GoToLineSheet().environment(bridge)
            }
            .onChange(of: bridge.commandPaletteTriggerCount) { _, _ in
                paletteOpen = true
            }
            .onChange(of: bridge.goToLineTriggerCount) { _, _ in
                if bridge.selectedFilePath != nil { goToLineOpen = true }
            }
            .onChange(of: bridge.openProjectTriggerCount) { _, _ in
                openProjectWithPanel()
            }
    }
}
