// AppStatusBar — Phase 5f. Global app-wide bottom strip, Cursor /
// VS Code style. Spans the full window width below all panes so the
// transition from app content to window bottom is one continuous
// chrome surface (instead of the abrupt cut where each pane ended on
// its own background).
//
// Reads everything off MarvinBridge so individual panes don't need to
// know about it — the editor's Coordinator pushes cursor row:col via
// `bridge.setCursor(...)`, the Files API pushes branch state via
// `branch-changed`, etc. One observer pattern, one source of truth.
//
// Layout mirrors Cursor's bottom bar:
//
//   ⏺ online · main● · my-project · ⊗0 ⚠0   …   Ln 1, Col 1 · Spaces: 4 · UTF-8 · LF · Swift · 🔔
//
// Sections:
//   • LEFT  — connection pip, branch (with dirty pip), project name,
//             diagnostic counters (placeholders for now — wired when
//             diagnostics land).
//   • RIGHT — cursor row:col (when a file is open), indent style,
//             encoding, line ending, file type, notification bell.
//
// Segments that drive a workflow open a menu / popover on click —
// project name opens the project switcher, connection pip refreshes
// the health probe, cost opens the daily history popover. Status-only
// segments (cursor pos, encoding, line ending, file type) stay
// passive. Cursor's bottom bar uses the same split — most segments
// are clickable shortcuts to settings, a few are read-only labels.

import SwiftUI
import MARVINLogic

/// Which edge these popovers emerge from.
///
/// `AppStatusBar` is the GLOBAL BOTTOM STRIP, so `.bottom` — the SwiftUI
/// default direction for "below the anchor" — pushes a popover off the bottom
/// of the screen and behind the Dock. Four of the five were `.bottom` and
/// opened into the Dock, clipped and unreachable: the context-window panel
/// lost its lower half, which is exactly where its per-section numbers live
/// (user, 2026-08-30). The bell was already `.top` and was the one nobody
/// reported. A bar pinned to the bottom opens UPWARD; there is no case here
/// where `.bottom` is right, so it is a constant rather than a per-call
/// choice.
private let statusBarPopoverEdge: Edge = .top



@MainActor struct AppStatusBar: View {
    @Environment(MarvinBridge.self) private var bridge
    @Environment(HealthMonitor.self) private var health

    @State private var costPopoverOpen = false
    @State private var bellPopoverOpen = false
    @State private var contextPopoverOpen = false
    @State private var contextEstimate: ContextEstimate? = nil
    @State private var activityPopoverOpen = false
    @State private var subagentPopoverOpen = false
    /// Branch quick-pick. Hosted here as well as in the SCM panel
    /// because the status bar is where the reference puts it — and
    /// where the user went looking for it first.
    @State private var branchPickerOpen = false
    /// Sync runs from the bar too, so it needs its own confirm plumbing
    /// rather than reaching into the panel's model (the panel may not
    /// even be the visible tab).
    @State private var statusBarRunner = GitOpRunner()

    /// How much each segment says. The bar picks the richest level whose
    /// natural width fits, so the numbers that matter (who needs you, context,
    /// cost, branch) are never cut mid-word: detail falls away first, values
    /// last (U2 — at 700 and 1200 pt every label past the project name was
    /// truncated).
    enum Detail: Int, Comparable {
        case bare, tight, minimal, compact, full

        static func < (a: Detail, b: Detail) -> Bool { a.rawValue < b.rawValue }

        /// The longest branch name this level spells out.
        var branchLength: Int {
            switch self {
            case .full: return 40
            case .compact: return 32
            case .minimal: return 24
            case .tight: return 20
            case .bare: return 18
            }
        }
    }

    var body: some View {
        // W-06 — the fleet summary gives way BEFORE any other segment: for each
        // level of the old bar, the richest summary that fits, then none, and
        // only then the next level down. A tab that needs the person (or has
        // waited long) is the exception: its count is never dropped for width.
        let urgent = SessionFleet.tone(SessionRegistry.shared.fleet) != .quiet
        ViewThatFits(in: .horizontal) {
            bar(.full, fleet: .full)
            bar(.full, fleet: .compact)
            bar(.full, fleet: .minimal)
            bar(.full, fleet: urgent ? .minimal : nil)
            bar(.compact, fleet: .compact)
            bar(.compact, fleet: .minimal)
            bar(.compact, fleet: urgent ? .minimal : nil)
            bar(.minimal, fleet: .minimal)
            bar(.minimal, fleet: urgent ? .minimal : nil)
            bar(.tight, fleet: urgent ? .minimal : nil)
            bar(.bare, fleet: urgent ? .minimal : nil)
        }
        .padding(.horizontal, 10)
        .frame(height: 22)
        .background(MarvinTheme.background)
        .overlay(alignment: .top) {
            // Hairline divider above the bar so it reads as chrome,
            // not part of the pane that sits above it.
            MarvinDivider()
        }
        .font(MarvinFont.codeSmall)
        .foregroundStyle(MarvinTheme.textMuted)
        .sheet(isPresented: $branchPickerOpen) {
            GitRefPickerSheet(cwd: bridge.projectWorkDir ?? "")
        }
        .sheet(item: Bindable(statusBarRunner).pendingConfirm) { pending in
            GitConfirmSheet(
                actionVerb: pending.actionVerb,
                reason: pending.reason,
                severity: pending.severity,
                paths: pending.paths,
                onConfirm: pending.confirm,
                onCancel: pending.cancel
            )
        }
    }

    private func bar(_ detail: Detail, fleet: SessionFleet.Detail?) -> some View {
        HStack(spacing: 0) {
            leftCluster(detail, fleet: fleet).fixedSize()
            Spacer(minLength: 12)
            rightCluster(detail).fixedSize()
        }
        .frame(maxWidth: .infinity)
    }

    /// The line between two groups of segments. Segments of one group are
    /// told apart by spacing alone.
    private var groupDivider: some View {
        MarvinDivider().frame(width: 1, height: 10)
    }

    // MARK: - Left cluster: the engine, where you are, what needs you

    private func leftCluster(_ detail: Detail, fleet: SessionFleet.Detail?) -> some View {
        HStack(spacing: 10) {
            connectionPip
            groupDivider
            projectSegment(detail)
            if let branch = bridge.branch, !branch.isEmpty {
                branchSegment(branch: branch, detail: detail)
                if detail >= .minimal { syncSegment }
            }
            if bridge.errorCount > 0 || bridge.warningCount > 0 {
                groupDivider
                diagnosticCounters
            }
            if let fleet, let segment = fleetSegment(fleet) {
                groupDivider
                segment
            }
        }
    }

    /// W-06 — "11 tabs · 2 working · 5 waiting (2 long) · 3 finished", from the
    /// same ledger the Sessions pane reads. Click opens that pane. Orange while
    /// a person is wanted or a wait has run long (R2-03: a tab that had waited
    /// 50 minutes read as grey text); waiting and finished alone are not alarms.
    private func fleetSegment(_ detail: SessionFleet.Detail) -> AnyView? {
        let counts = SessionRegistry.shared.fleet
        let text = SessionFleet.summary(counts, detail: detail)
        guard !text.isEmpty else { return nil }
        let full = SessionFleet.summary(counts, detail: .full)
        return AnyView(
            Button {
                MarvinBridge.shared.revealLeftTab("sessions")
            } label: {
                Text(text)
                    .lineLimit(1)
                    .fixedSize()
                    .fontWeight(SessionFleet.tone(counts) == .quiet ? .regular : .semibold)
                    .foregroundStyle(SessionFleet.tone(counts) == .quiet ? MarvinTheme.textMuted : MarvinTheme.warning)
                    .statusSegmentHitArea()
            }
            .buttonStyle(.plain)
            .overlay(StatusTip(text: SessionFleet.help(counts)))
            .accessibilityLabel(full)
            .accessibilityHint("Opens the Sessions pane")
        )
    }

    private var diagnosticCounters: some View {
        Button {
            NativePrefs.shared.revealPane(.problems)
        } label: {
            HStack(spacing: 8) {
                HStack(spacing: 3) {
                    Image(systemName: "xmark.circle")
                        .font(.system(size: 10))
                        .foregroundStyle(bridge.errorCount > 0 ? MarvinTheme.danger : MarvinTheme.textMuted)
                    Text("\(bridge.errorCount)")
                        .foregroundStyle(bridge.errorCount > 0 ? MarvinTheme.danger : MarvinTheme.textMuted)
                }
                HStack(spacing: 3) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: 10))
                        .foregroundStyle(bridge.warningCount > 0 ? MarvinTheme.warning : MarvinTheme.textMuted)
                    Text("\(bridge.warningCount)")
                        .foregroundStyle(bridge.warningCount > 0 ? MarvinTheme.warning : MarvinTheme.textMuted)
                }
            }
            .statusSegmentHitArea()
        }
        .buttonStyle(.plain)
        .help("\(bridge.errorCount) error\(bridge.errorCount == 1 ? "" : "s"), \(bridge.warningCount) warning\(bridge.warningCount == 1 ? "" : "s") · click to toggle Problems panel")
    }

    /// Connection status — clicking re-probes /api/health (replaces
    /// the toolbar's old refresh-on-click button). Online is the normal state
    /// and says nothing; any other state adds its word to the dot.
    private var connectionPip: some View {
        Button {
            Task { await health.refreshNow() }
        } label: {
            HStack(spacing: 4) {
                Circle()
                    .fill(connectionColor)
                    .frame(width: 7, height: 7)
                if connectionLabel != "online" { Text(connectionLabel) }
            }
            .frame(minWidth: 12)
            .statusSegmentHitArea()
        }
        .buttonStyle(.plain)
        .help("MARVIN engine \(connectionLabel) at \(ServerConfig.baseURLString) · click to check again")
        .accessibilityLabel("Engine \(connectionLabel)")
        .accessibilityHint("Checks the connection again")
    }

    /// Project switcher — clicking opens a Menu with project list,
    /// "Open Project…", and "Reveal in Finder" (mirrors the old
    /// ProjectPickerToolbarItem the toolbar used to host).
    private func projectSegment(_ detail: Detail) -> some View {
        Menu {
            Section("Switch project") {
                if bridge.projects.isEmpty {
                    Text(ProjectsService.shared.problem == nil ? "(no projects yet)" : "The project list cannot be read")
                        .foregroundStyle(MarvinTheme.textMuted)
                } else {
                    ForEach(bridge.projects) { project in
                        Button {
                            // ADR-0021 M2: ProjectsService owns project switching.
                            Task { await ProjectOpening.known(project) }
                        } label: {
                            HStack {
                                if project.workDir == bridge.projectWorkDir {
                                    Image(systemName: "checkmark")
                                }
                                Text(project.name)
                            }
                        }
                    }
                }
            }
            Divider()
            Button("Open Project…") {
                openProjectWithPanel()
            }
            if let workDir = bridge.projectWorkDir {
                Divider()
                Button("Reveal in Finder") {
                    let url = URL(fileURLWithPath: workDir)
                    NSWorkspace.shared.activateFileViewerSelecting([url])
                }
            }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "folder")
                    .font(.system(size: 10))
                // Squeezed, the folder alone keeps the switcher; the window
                // title still names the project.
                if detail > .bare || bridge.projectName == nil {
                    Text(bridge.projectName ?? "no project")
                        .font(MarvinFont.codeSmall)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .frame(maxWidth: detail == .full ? 160 : detail >= .minimal ? 100 : 72, alignment: .leading)
                }
                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 9))
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .controlSize(.small)
        .fixedSize()
        .help("\(bridge.projectName ?? "No project") · switch project, or ⌘O to open another")
        .accessibilityLabel("Project \(bridge.projectName ?? "none")")
    }

    private var connectionColor: Color {
        // ADR-0142 — a restart shorter than the health monitor's three misses
        // never reaches the offline screen; the pip still says it happened.
        if case .restarting = SidecarManager.shared.engineState { return MarvinTheme.warning }
        switch health.state {
        case .connecting: return MarvinTheme.textMuted
        case .online:     return MarvinTheme.success
        case .offline:    return MarvinTheme.warning
        }
    }

    private var connectionLabel: String {
        if case .restarting(let attempt) = SidecarManager.shared.engineState {
            return "restarting (\(attempt))"
        }
        switch health.state {
        case .connecting: return "connecting"
        case .online:     return "online"
        case .offline:    return "offline"
        }
    }

    /// Branch name — a BUTTON, opening the ref quick-pick.
    ///
    /// It rendered as a label until now, which is why clicking it did
    /// nothing: `/api/git/branch`, `/branch/create`, `/branch/switch`
    /// and `/branch/delete` had all shipped with ADR-0012 M2 and no
    /// Swift caller ever reached them.
    private func branchSegment(branch: String, detail: Detail) -> some View {
        Button {
            branchPickerOpen = true
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "arrow.triangle.branch")
                    .font(.system(size: 10))
                Text(StatusBarText.branchLabel(branch, maxLength: detail.branchLength))
                    .lineLimit(1)
                // `*` for a dirty tree, matching the reference's
                // "chore/backlog-audit-and-easy-wins*". The old dot
                // sat in the same place and meant the same thing.
                if bridge.branchDirtyCount > 0 {
                    Text("*").foregroundStyle(GitDecorationColor.modified)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(branchHelp)
        .accessibilityLabel("Branch \(branch)")
        .accessibilityHint("Checkout or create a branch")
    }

    private var branchHelp: String {
        var parts = [bridge.branch ?? "", "Checkout / create a branch"]
        if bridge.branchDirtyCount > 0 {
            parts.append(
                "\(bridge.branchDirtyCount) uncommitted change\(bridge.branchDirtyCount == 1 ? "" : "s")"
            )
        }
        if let upstream = bridge.branchUpstream {
            parts.append("tracking \(upstream)")
        }
        return parts.joined(separator: " · ")
    }

    /// Sync control — the counts plus a one-click pull-then-push. The
    /// reference shows this immediately right of the branch name and it
    /// is the single most-used git affordance in the whole bar.
    @ViewBuilder
    private var syncSegment: some View {
        if bridge.branchUpstream != nil {
            Button {
                runSync()
            } label: {
                HStack(spacing: 3) {
                    if statusBarRunner.isBusy {
                        ProgressView().controlSize(.small).scaleEffect(0.5)
                    } else {
                        Image(systemName: "arrow.triangle.2.circlepath")
                            .font(.system(size: 10))
                    }
                    // `verbatim`: an Int in a `Text` is localised, and "2.171↑" read as a decimal (R2-14).
                    if bridge.branchBehind > 0 {
                        Text(verbatim: "\(bridge.branchBehind)↓").font(MarvinFont.codeSmall)
                    }
                    if bridge.branchAhead > 0 {
                        Text(verbatim: "\(bridge.branchAhead)↑").font(MarvinFont.codeSmall)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(statusBarRunner.isBusy)
            .overlay(StatusTip(text: syncHelp))
            .accessibilityLabel("Sync")
            .accessibilityValue(syncHelp)
        }
    }

    private var syncHelp: String {
        StatusBarText.syncHelp(ahead: bridge.branchAhead, behind: bridge.branchBehind, upstream: bridge.branchUpstream)
    }

    /// Pull then push, sequenced. Same reasoning as the panel's Sync:
    /// firing both at once pushes a branch the pull is still rewriting.
    private func runSync() {
        guard let cwd = bridge.projectWorkDir, !cwd.isEmpty else { return }
        Task { @MainActor in
            let pulled = await statusBarRunner.runRemoteAwaiting(
                verb: "pull", cwd: cwd
            ) { token in
                try await FilesService.shared.pull(
                    cwd: cwd, strategy: "ff-only", confirmToken: token
                )
            }
            guard pulled else { return }
            _ = await statusBarRunner.runRemoteAwaiting(
                verb: "push", cwd: cwd
            ) { token in
                try await FilesService.shared.push(cwd: cwd, confirmToken: token)
            }
        }
    }

    // MARK: - Right cluster

    private func rightCluster(_ detail: Detail) -> some View {
        HStack(spacing: 10) {
            // File facts come first to go: they describe the file, not the
            // session, and the editor already shows it.
            if bridge.selectedFilePath != nil, detail >= .compact {
                cursorSegment(detail)
                indentSegment(detail)
                if detail == .full { fileTypeSegment }
                groupDivider
            }
            contextSegment(detail)
            if detail >= .compact {
                toolUseSegment(detail)
            }
            // A running subagent stays visible on a squeezed bar.
            if detail >= .compact || (detail == .minimal && bridge.subagents.summary.running > 0) {
                subagentSegment(detail)
            }
            costSegment(detail)
            groupDivider
            activitySegment(detail)
            bellSegment
        }
    }

    /// Background activity — scheduled wakeups + running jobs + the
    /// auto-audit tail, with cancel affordances (routes added 2026-07-03;
    /// previously model-only state the UI couldn't see).
    private func activitySegment(_ detail: Detail) -> some View {
        Button {
            activityPopoverOpen.toggle()
        } label: {
            HStack(spacing: 3) {
                Image(systemName: "clock.arrow.2.circlepath")
                    .font(.system(size: 10))
                if detail == .full { Text("activity") }
            }
            .statusSegmentHitArea()
        }
        .buttonStyle(.plain)
        .help("Background jobs, scheduled wakeups, and recent auto-allowed mutations")
        .popover(isPresented: $activityPopoverOpen, arrowEdge: statusBarPopoverEdge) {
            ActivityPopover(
                projectId: bridge.activeProjectId,
                sessionId: bridge.activeMarvinSessionId,
                workDir: bridge.projectWorkDir
            )
        }
        .onReceive(
            NotificationCenter.default.publisher(for: .marvinRequestActivityPopover)
        ) { _ in
            activityPopoverOpen = true
        }
    }

    /// ADR-0022 §2 — context-pressure segment. Shows the current
    /// resident-context-token count with a 4-band colour ramp tuned
    /// for Sonnet 4.x's 200K window. The number is informational —
    /// the user reads the colour to decide whether to start a fresh
    /// session for the next logical task. Clicking the segment opens
    /// a menu with the reset affordance (§3 follow-up). Hidden until
    /// at least one assistant turn has reported usage.
    /// The resolved running model id, preferring what the sidecar actually
    /// reports (carries the `[1m]` marker) over the user's picker selection.
    private var currentModelId: String? {
        if case .online(let h) = health.state, let m = h.model { return m }
        return bridge.executorModel
    }

    @ViewBuilder
    private func contextSegment(_ detail: Detail) -> some View {
        if let resident = bridge.residentContextTokens {
            // One figure here, in the panel and in the tab's row in Sessions (ADR-0087).
            let window = ContextUsageReader.resolveWindow(
                engine: bridge.activeMarvinSessionId.flatMap(SessionRegistry.shared.entry)?.context?.window,
                reported: bridge.reportedContextWindow, server: contextEstimate?.contextWindow, modelId: currentModelId)
            let band = ContextUsageReader.band(forTokens: resident, window: window)
            let billable = bridge.billableThisTurn
            Button {
                contextPopoverOpen.toggle()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: band.needsWarningGlyph
                          ? "exclamationmark.triangle.fill"
                          : "gauge.with.dots.needle.50percent")
                        .font(MarvinFont.detail)
                    // R2-14 — "ctx 196K" did not say of what: the window is the limit.
                    Text(StatusBarText.context(residentTokens: resident, window: window, full: detail == .full))
                }
                .foregroundStyle(colour(for: band))
                .statusSegmentHitArea()
            }
            .buttonStyle(.plain)
            .help(hoverText(resident: resident, window: window, billable: billable, band: band))
            .popover(isPresented: $contextPopoverOpen, arrowEdge: statusBarPopoverEdge) {
                ContextDetailPopover(
                    resident: resident,
                    billable: billable,
                    workDir: bridge.projectWorkDir,
                    model: currentModelId,
                    window: window,
                    personality: bridge.personality,
                    graphCalls: bridge.sessionGraphCalls,
                    fileReadCalls: bridge.sessionFileReadCalls,
                    estimate: $contextEstimate
                )
            }
            .task(id: [bridge.projectWorkDir, currentModelId, bridge.personality]) {
                contextEstimate = nil
                guard let workDir = bridge.projectWorkDir, !workDir.isEmpty else { return }
                let read = try? await ContextService.shared.fetch(workDir: workDir, model: currentModelId, personality: bridge.personality)
                if !Task.isCancelled { contextEstimate = read }
            }
        }
    }

    /// Map a context band to a foreground SwiftUI colour role. Healthy
    /// and climbing stay in the secondary/tertiary palette so the
    /// segment fades into the bar; high and critical break out into
    /// orange / red so the user notices.
    private func colour(for band: ContextBand) -> AnyShapeStyle {
        switch band {
        case .healthy:  return AnyShapeStyle(MarvinTheme.textMuted)
        case .climbing: return AnyShapeStyle(MarvinTheme.textMuted)
        case .high:     return AnyShapeStyle(MarvinTheme.warning)
        case .critical: return AnyShapeStyle(MarvinTheme.danger)
        }
    }

    /// How often the code graph was asked in this session, and how often a
    /// file was read. The colour says when files are read without asking first.
    /// Hidden until at least 5 total tool calls have landed so we don't
    /// distract on idle / trivial turns.
    @ViewBuilder
    private func toolUseSegment(_ detail: Detail) -> some View {
        let counts = ToolUseCounts(
            graphCalls: bridge.sessionGraphCalls,
            fileReadCalls: bridge.sessionFileReadCalls
        )
        let band = ToolUseCounter.band(counts)
        if band != .idle {
            HStack(spacing: 4) {
                Image(systemName: "point.3.connected.trianglepath.dotted")
                    .font(.system(size: 10))
                Text(detail == .full
                     ? "graph \(bridge.sessionGraphCalls) · reads \(bridge.sessionFileReadCalls)"
                     : "\(bridge.sessionGraphCalls)·\(bridge.sessionFileReadCalls)")
            }
            .foregroundStyle(toolUseColour(for: band))
            .overlay(StatusTip(text: toolUseHover(band: band, counts: counts)))
        }
    }

    /// ADR-0080/0081 — live subagent activity: how many were dispatched this
    /// session (by type), how many are running right now. Hidden until the
    /// first dispatch. The user asked to SEE how subagents are used; before
    /// this the only trace was a telemetry line in the sidecar log.
    @ViewBuilder
    private func subagentSegment(_ detail: Detail) -> some View {
        let s = bridge.subagents.summary
        if s.dispatched > 0 {
            Button {
                subagentPopoverOpen.toggle()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "person.2.wave.2")
                        .font(.system(size: 10))
                    Text(detail == .full
                         ? (s.running > 0 ? "agents \(s.dispatched) · \(s.running) running" : "agents \(s.dispatched)")
                         : (s.running > 0 ? "\(s.dispatched)·\(s.running)" : "\(s.dispatched)"))
                }
                .foregroundStyle(s.running > 0 ? AnyShapeStyle(MarvinTheme.accentText) : AnyShapeStyle(MarvinTheme.textMuted))
                .statusSegmentHitArea()
            }
            .buttonStyle(.plain)
            .help("Subagents dispatched this session · click for the breakdown")
            .popover(isPresented: $subagentPopoverOpen, arrowEdge: statusBarPopoverEdge) {
                SubagentStatsPopover(summary: s)
            }
        }
    }

    /// R2-14 — never orange or red. Red means "error" everywhere else on this
    /// bar; this counter says how the model worked (it read files instead of
    /// asking the code graph), which the person watching cannot act on from
    /// here. The drift is still readable: the numbers, and the tooltip.
    private func toolUseColour(for band: ToolUseBand) -> AnyShapeStyle {
        band == .idle ? AnyShapeStyle(MarvinTheme.textMuted) : AnyShapeStyle(MarvinTheme.textMuted)
    }

    private func toolUseHover(band: ToolUseBand, counts: ToolUseCounts) -> String {
        StatusBarText.graphReadsHelp(graph: counts.graphCalls, reads: counts.fileReadCalls, hint: band.hint)
    }

    private func hoverText(resident: Int, window: Int, billable: Int?, band: ContextBand) -> String {
        var text = "\(band.hint)\n\(StatusBarText.context(residentTokens: resident, window: window, full: true)) (driving latency)"
        if let b = billable {
            let kB = Int((Double(b) / 1000.0).rounded())
            text += " · \(kB)K new this turn (billable)"
        }
        text += "\nmemory.md auto-loaded · click chat ⌘⇧N to start fresh"
        return text
    }

    /// Indent picker — clicking cycles through 2 / 4 / 8 spaces / Tab.
    /// Persisted via NativePrefs → UserDefaults.
    private func indentSegment(_ detail: Detail) -> some View {
        Menu {
            Button("2 Spaces")  { NativePrefs.shared.setIndentSize(2) }
            Button("4 Spaces")  { NativePrefs.shared.setIndentSize(4) }
            Button("8 Spaces")  { NativePrefs.shared.setIndentSize(8) }
            Divider()
            Button("Tab")       { NativePrefs.shared.setIndentSize(0) }
        } label: {
            HStack(spacing: 4) {
                Image(systemName: "arrow.right.to.line")
                    .font(.system(size: 10))
                Text(bridge.indentSize == 0 ? "Tab"
                     : detail == .full ? "Spaces: \(bridge.indentSize)" : "\(bridge.indentSize)")
                    // A borderless Menu label ignores the bar's font and drew
                    // "Spaces: 4" visibly larger than its neighbours.
                    .font(MarvinFont.codeSmall)
            }
        }
        .menuStyle(.borderlessButton)
        .controlSize(.small)
        .fixedSize()
        .help("Indent style — click to change")
    }

    private func cursorSegment(_ detail: Detail) -> some View {
        let row = bridge.cursorRow
        let col = bridge.cursorCol
        let sel = bridge.cursorSelectionLength
        let lines = bridge.cursorTotalLines
        let cursorText = detail == .full
            ? (sel > 0 ? "Ln \(row), Col \(col) (\(sel) sel)" : "Ln \(row), Col \(col)")
            : (sel > 0 ? "\(row):\(col) (\(sel))" : "\(row):\(col)")
        return HStack(spacing: 4) {
            Image(systemName: "text.cursor")
                .font(.system(size: 10))
            Text(cursorText)
            if lines > 0, detail == .full {
                Text("· \(lines) line\(lines == 1 ? "" : "s")")
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        }
        .help("Cursor position")
    }

    private var fileTypeSegment: some View {
        let path = bridge.selectedFilePath ?? ""
        let kind = FileTypeIcon.kind(for: path)
        return HStack(spacing: 4) {
            Image(systemName: FileTypeIcon.symbol(for: kind))
                .font(.system(size: 10))
                .foregroundStyle(FileTypeIcon.color(for: kind))
            Text(fileKindLabel(kind))
        }
        .help("File type")
    }

    @ViewBuilder
    private func costSegment(_ detail: Detail) -> some View {
        if let cost = bridge.costSummary {
            Button {
                // Opening the panel asks for current numbers — the background
                // poll is paused whenever MARVIN is not frontmost, which is
                // most of the time for a terminal-driven session.
                if !costPopoverOpen { CostService.shared.refreshNow() }
                costPopoverOpen.toggle()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "dollarsign.circle")
                        .font(.system(size: 10))
                    // R2-14 — which spend this is: today's, for this project (not this tab, not lifetime).
                    Text(StatusBarText.costChip(costChipText(cost), full: detail == .full))
                }
                .statusSegmentHitArea()
            }
            .buttonStyle(.plain)
            .overlay(StatusTip(text: costChipHelp(cost)))
            .accessibilityLabel("Spend today, this project")
            .accessibilityValue(costChipText(cost))
            .popover(isPresented: $costPopoverOpen, arrowEdge: statusBarPopoverEdge) {
                CostHistoryPopover(summary: cost)
            }
        }
    }

    private var bellSegment: some View {
        Button {
            bridge.markAllNotificationsRead()
            bellPopoverOpen.toggle()
        } label: {
            ZStack(alignment: .topTrailing) {
                Image(systemName: bridge.unreadNotificationCount > 0 ? "bell.badge" : "bell")
                    .font(.system(size: MarvinIcon.regular))
                    .foregroundStyle(bridge.unreadNotificationCount > 0 ? MarvinTheme.info : MarvinTheme.textMuted)
            }
            .frame(minWidth: MarvinIcon.hitMinimum, minHeight: MarvinIcon.hitMinimum)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help("Notifications (\(bridge.unreadNotificationCount) unread)")
        // The unread state is otherwise a glyph swap and a tooltip (audit W7).
        .accessibilityLabel("Notifications")
        .accessibilityValue(bridge.unreadNotificationCount > 0 ? "\(bridge.unreadNotificationCount) unread" : "none unread")
        .popover(isPresented: $bellPopoverOpen, arrowEdge: statusBarPopoverEdge) {
            NotificationLogPopover(notifications: bridge.notifications)
        }
    }

    // MARK: - Formatting

    /// Today's figure for the mode that spent most, marked `≈` (a plan's
    /// API-equivalent) or `~` (an estimate); `+N` when other modes spent too.
    /// Never one sum across modes.
    private func costChipText(_ cost: CostSummary) -> String {
        let modes = cost.todayPeriod.modes
        guard let first = modes.first else { return fmtCost(cost.today) }
        let text = CostModeDisplay(key: first.key).chip(first.value.costUsd)
        return modes.count > 1 ? "\(text) +\(modes.count - 1)" : text
    }

    private func costChipHelp(_ cost: CostSummary) -> String {
        let plan = cost.account?.subscriptionType
        let parts = cost.todayPeriod.modes.map { "\(CostModeDisplay(key: $0.key, plan: plan).title): \(CostModeDisplay(key: $0.key).chip($0.value.costUsd))" }
        let today = parts.isEmpty ? "No turns today" : "Today (this project) — " + parts.joined(separator: "; ")
        return today + " · click for history"
    }

    private func fmtCost(_ v: Double) -> String {
        if v < 0.01 { return String(format: "$%.4f", v) }
        return String(format: "$%.2f", v)
    }

    private func fileKindLabel(_ k: FileTypeIcon.Kind) -> String {
        switch k {
        case .swiftCode:    return "Swift"
        case .typescript:   return "TypeScript"
        case .javascript:   return "JavaScript"
        case .go:           return "Go"
        case .rust:         return "Rust"
        case .python:       return "Python"
        case .ruby:         return "Ruby"
        case .java:         return "Java"
        case .kotlin:       return "Kotlin"
        case .csharp:       return "C#"
        case .cpp:          return "C++"
        case .c:            return "C"
        case .php:          return "PHP"
        case .shell:        return "Shell"
        case .sql:          return "SQL"
        case .markdown:     return "Markdown"
        case .readme:       return "Readme"
        case .json:         return "JSON"
        case .yaml:         return "YAML"
        case .toml:         return "TOML"
        case .xml:          return "XML"
        case .html:         return "HTML"
        case .css:          return "CSS"
        case .scss:         return "SCSS"
        case .dockerfile:   return "Dockerfile"
        case .makefile:     return "Makefile"
        case .envFile:      return "Env"
        case .gitFile:      return "Git"
        case .lockFile:     return "Lockfile"
        case .license:      return "License"
        case .image:        return "Image"
        case .font:         return "Font"
        case .archive:      return "Archive"
        case .binary:       return "Binary"
        case .pdf:          return "PDF"
        case .audio:        return "Audio"
        case .video:        return "Video"
        case .data:         return "Data"
        case .text:         return "Text"
        case .directory:    return "Folder"
        case .unknown:      return "Plain Text"
        }
    }
}

// MARK: - Notification log popover

@MainActor struct NotificationLogPopover: View {
    let notifications: [MarvinBridge.NotificationEntry]

    private static let timeFormatter: DateFormatter = {
        let f = DateFormatter()
        f.timeStyle = .short
        f.dateStyle = .none
        return f
    }()

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Notifications")
                .font(MarvinFont.headline)
                .accessibilityAddTraits(.isHeader)
                .padding(.horizontal, MarvinSpace.l)
                .padding(.vertical, MarvinSpace.m)

            MarvinDivider()

            if notifications.isEmpty {
                Text("Nothing to report yet. Finished turns and updates land here.")
                    .foregroundStyle(MarvinTheme.textMuted)
                    .font(MarvinFont.label)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(MarvinSpace.l)
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(notifications.reversed())) { entry in
                            row(entry)
                            MarvinDivider()
                        }
                    }
                }
                .frame(maxHeight: 300)
            }
        }
        .frame(width: 320)
    }

    private func row(_ entry: MarvinBridge.NotificationEntry) -> some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Image(systemName: entry.kind.symbol)
                .font(.system(size: MarvinIcon.regular))
                .foregroundStyle(tint(entry.kind))
                .padding(.top, 2)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                Text(entry.message)
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)
                    .help(entry.message)
                Text(Self.timeFormatter.string(from: entry.timestamp))
                    .font(MarvinFont.detail.monospacedDigit())
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, MarvinSpace.l)
        .padding(.vertical, MarvinSpace.m)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(entry.kind.spoken): \(entry.message), \(Self.timeFormatter.string(from: entry.timestamp))")
    }

    private func tint(_ kind: NotificationKind) -> Color {
        switch kind {
        case .info: return MarvinTheme.info
        case .success: return MarvinTheme.success
        case .warning: return MarvinTheme.warning
        case .failure: return MarvinTheme.danger
        }
    }
}


/// Breakdown of this session's subagent use (ADR-0080/0081).
@MainActor struct SubagentStatsPopover: View {
    let summary: SubagentSummary

    private static let order = ["scout", "advisor", "implementer", "graph-extractor", "Explore", "Plan", "general-purpose"]

    private var rows: [(String, Int)] {
        let known = Self.order.compactMap { k in summary.dispatchedByType[k].map { (k, $0) } }
        let other = summary.dispatchedByType.filter { !Self.order.contains($0.key) }.sorted { $0.key < $1.key }.map { ($0.key, $0.value) }
        return known + other
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Text("Subagents in this chat")
                .font(MarvinFont.headline)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: MarvinSpace.xs) {
                ForEach(rows, id: \.0) { name, n in
                    line(name, n)
                }
            }
            MarvinDivider()
            VStack(spacing: MarvinSpace.xs) {
                line("Running now", summary.running, tint: summary.running > 0 ? MarvinTheme.accentText : nil)
                line("In the background", summary.background)
                line("Completed", summary.completed)
                if summary.failed > 0 {
                    line("Failed or stopped", summary.failed, tint: MarvinTheme.warning)
                }
            }
            Text("Scouts, advisors and graph extractors only read. An implementer writes only in its own worktree.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .marvinPopover(width: 300)
    }

    private func line(_ name: String, _ value: Int, tint: Color? = nil) -> some View {
        HStack {
            Text(name).foregroundStyle(MarvinTheme.textMuted)
            Spacer()
            Text(value.formatted())
                .monospacedDigit()
                .foregroundStyle(tint ?? MarvinTheme.textPrimary)
        }
        .font(MarvinFont.label)
        .accessibilityElement(children: .combine)
    }
}

/// A tooltip drawn by `HoverTooltip` above the segment, which lets every click
/// through to the segment under it (R2-03).
///
/// The fleet chip's `.help` gave no tooltip in 2.5 s of hovering on 2026-11-24,
/// while the rail's (drawn by `HoverTooltip` since 2026-08-29, when `.help` on
/// the rail also never showed) appeared at once. The cause of `.help` failing
/// here was not reproduced; the segments this review changed use the mechanism
/// known to work. The tracking area belongs to a view that is never the hit
/// target, so the Button beneath still gets the click.
private struct StatusTip: NSViewRepresentable {
    let text: String

    func makeNSView(context: Context) -> TipView {
        let v = TipView()
        v.text = text
        return v
    }

    func updateNSView(_ v: TipView, context: Context) { v.text = text }

    final class TipView: NSView {
        var text = ""
        private var tracking: NSTrackingArea?

        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func isAccessibilityElement() -> Bool { false }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            if let tracking { removeTrackingArea(tracking) }
            let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeInActiveApp, .inVisibleRect],
                                      owner: self, userInfo: nil)
            addTrackingArea(area)
            tracking = area
        }

        override func mouseEntered(with event: NSEvent) { HoverTooltip.shared.show(text, for: self, above: true) }
        override func mouseExited(with event: NSEvent) { HoverTooltip.shared.cancel() }
        override func mouseDown(with event: NSEvent) { HoverTooltip.shared.cancel(); super.mouseDown(with: event) }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil { HoverTooltip.shared.cancel() }
        }
    }
}

private extension View {
    /// Status-bar segments hit-test on their 10–11 pt glyph and text. A pointer
    /// needs a target nearer 20 pt, and the bar is a fixed 22 pt tall, so the
    /// padding goes inside the label where it adds area to the click, not height
    /// to the bar (audit W7).
    func statusSegmentHitArea() -> some View {
        padding(.horizontal, 2)
            .padding(.vertical, 4)
            .contentShape(Rectangle())
    }
}
