// SurfaceSnapshotOverhaul — the surfaces the first harness did not mount:
// startup screens, sheets, popovers, palettes, chat strips and row variants,
// and the small chrome. Added for the 2026-12 UI overhaul so every surface in
// docs/design/screen-inventory.md can be looked at.
//
// Sheets and popovers are mounted as their content view: the offscreen window
// has no presenter, so the chrome AppKit puts around them is not in the PNG.
// All data is invented (Golden Rule 6).

import AppKit
import MARVINLogic
import SwiftUI

@MainActor
enum OverhaulFixtures {
    private typealias S = SurfaceSnapshot.Surface

    private static func decode<T: Decodable>(_ type: T.Type, _ raw: String) -> T? {
        do { return try JSONDecoder().decode(T.self, from: Data(raw.utf8)) }
        catch {
            print("overhaul fixture \(T.self) did not decode: \(error)")
            return nil
        }
    }

    private static func fixed<V: View>(_ id: String, _ title: String, _ widths: [CGFloat], height: CGFloat? = nil,
                                       _ view: @escaping @MainActor () -> V) -> SurfaceSnapshot.Surface {
        S(id, title, .fixture, widths: widths, height: height) { AnyView(view()) }
    }

    private static func live<V: View>(_ id: String, _ title: String, _ widths: [CGFloat], height: CGFloat? = nil,
                                      configure: (@MainActor (MarvinBridge) -> Void)? = nil,
                                      _ view: @escaping @MainActor () -> V) -> SurfaceSnapshot.Surface {
        S(id, title, .populated, widths: widths, height: height, configure: configure) { AnyView(view()) }
    }

    // MARK: - Data

    private static let rewindPreview = RewindPreview.decode(Data("""
    {"turnId":"t1","message":"Add a capped retry delay to the HTTP client",
     "conversation":{"available":true,"hiddenMessages":3,"fresh":false},
     "files":{"available":true,"token":"demo",
       "changes":[{"path":"Sources/App/Services/ApiClient.swift","action":"restore"},
                  {"path":"Sources/App/Services/RetryPolicy.swift","action":"delete"},
                  {"path":"docs/quickstart.md","action":"recreate"}],
       "skipped":[{"path":"Sources/App/Models/UsageLedger.swift","reason":"changed by you since"}],
       "notCaptured":[".env"]}}
    """.utf8))

    private static let commits: [GitCommit] = [
        GitCommit(id: "a1b2c3d", sha: "a1b2c3d4e5", message: "Add a capped retry delay to the HTTP client and cover it with a flaky transport",
                  author: "Alex Kim", date: "2 hours ago", dateISO: "2026-11-02"),
        GitCommit(id: "9f8e7d6", sha: "9f8e7d6c5b", message: "Split the usage ledger out of the sync service",
                  author: "Sam Ortiz", date: "3 days ago", dateISO: "2026-10-30"),
        GitCommit(id: "1234abc", sha: "1234abcdef", message: "First import", author: "Alex Kim",
                  date: "3 weeks ago", dateISO: "2026-10-08"),
    ]

    private static func worktree(_ slug: String, _ state: String, commits: Int, task: String) -> WorktreeEntry {
        WorktreeEntry(slug: slug, path: "\(SurfaceFixtures.project)/.marvin/worktrees/\(slug)", branch: "marvin/\(slug)",
                      base: "main", task: task, state: state, commits: commits, filesChanged: commits * 3, dirty: false,
                      checkoutPresent: true, mergedInto: state == "merged" ? "main" : nil,
                      mergeNote: slug == "usage-ledger" ? "This project merges CHANGELOG.md with its own program. MARVIN does not run it to look ahead, so the real merge may go differently." : nil,
                      lastCommitAt: "2026-11-02T10:00:00Z", added: commits * 41, removed: commits * 7)
    }

    private static let worktrees: [WorktreeEntry] = [
        worktree("retry-policy", "ready", commits: 3, task: "Add a retry policy to the HTTP client"),
        worktree("usage-ledger", "ready", commits: 1, task: "Split the usage ledger out of the sync service"),
        worktree("tab-docs", "session", commits: 2, task: "Docs tab"),
    ]

    private static let slashCommands: [SlashCommand] = [
        SlashCommand(name: "review", description: "Review the pending changes on this branch", argumentHint: ""),
        SlashCommand(name: "refine", description: "Propose durable lessons from this session", argumentHint: ""),
        SlashCommand(name: "rebuild-app", description: "Bundle the app and install it, then report what changed since the last build", argumentHint: "[--release]"),
    ]

    private static let attachments: [ChatAttachment] = [
        ChatAttachment(kind: .file(absPath: "\(SurfaceFixtures.project)/Sources/App/Services/SyncService.swift")),
        ChatAttachment(kind: .snippet(label: "client.ts:40-58", body: "export async function send() {}")),
        ChatAttachment(kind: .image(absPath: "\(SurfaceFixtures.project)/docs/a-rather-long-screenshot-name-of-the-failure.png")),
    ]

    private static let changedFiles: [AgentChangedFile] = [
        AgentChangedFile(path: "Sources/App/Services/SyncService.swift", status: "modified", additions: 41, deletions: 7,
                         firstTurnId: nil, lastTouchedAt: nil),
        AgentChangedFile(path: "Sources/App/Models/UsageLedger.swift", status: "added", additions: 88, deletions: 0,
                         firstTurnId: nil, lastTouchedAt: nil),
    ]

    private static var subagents: SubagentSummary {
        var s = SubagentSummary()
        s.dispatchedByType = ["scout": 3, "implementer": 1, "advisor": 2]
        s.background = 2
        s.running = 1
        s.completed = 4
        s.failed = 1
        return s
    }

    private static var notifications: [MarvinBridge.NotificationEntry] {
        let t = Date(timeIntervalSince1970: 1_700_000_000)
        return [
            MarvinBridge.NotificationEntry(message: "Backlog item claimed by a tab", timestamp: t),
            MarvinBridge.NotificationEntry(message: "Tab “retry policy” finished: 6 tests passed", timestamp: t.addingTimeInterval(-400), isRead: true, kind: .success),
            MarvinBridge.NotificationEntry(message: "Update 1.2.0 available", timestamp: t.addingTimeInterval(-900), isRead: true, kind: .warning),
            MarvinBridge.NotificationEntry(message: "A background job stopped with exit code 1 — open the log to see the failing step", timestamp: t.addingTimeInterval(-4000), isRead: true, kind: .failure),
        ]
    }

    private static let manyPaths = ["packages/client/src/transport/a-very-long-folder-name/and-another-one-inside-it/retry-policy-with-a-long-name.ts", "docs/notes\u{202E}dm.txt"]
        + (1...12).map { "src/screens/part-\($0).tsx" }

    private static let practiceFinding = #"""
    {"id":"ship.unreviewed","kind":"ship.unreviewed","polarity":"failure","state":"proposed","firstSeen":"2026-10-12T09:00:00Z",
     "lastSeen":"2026-10-27T17:00:00Z","sessions":{"s1":{"count":2,"cost":0.4,"lastAt":"2026-10-27T17:00:00Z","detail":"Committed CI changes with no review"}},
     "distinctSessions":4,"costTotal":1.62,"rate":0.31,"value":0.74,"dismissReason":null,"fixNote":null,"ruleId":null,
     "sessionsAfter":null,"recurrenceAfter":null,"unit":"session","template":true,
     "say":"Changes to sensitive files, such as CI, credentials or migrations, were committed without a review.","places":["prompt","nudge","deny","file"],"recommended":"deny"}
    """#

    private static let practiceRule = #"""
    {"id":"rule-thin-slice","builtin":false,"fingerprint":"plan.horizontal","title":"Thin slice before widening the plan",
     "tier":"nudge","message":"Re-present the plan with milestone 1 as a thin slice through every layer.","status":"active",
     "scope":{"projectId":"prj_atlas"},"metrics":{"fired":7,"lastFiredAt":"2026-10-26T12:00:00Z","bypasses":1},
     "acceptedAt":"2026-10-14T09:00:00Z","updatedAt":"2026-10-20T09:00:00Z","suggestGlobal":false,"confirmedIn":2}
    """#

    private static let practiceWorking = #"""
    {"id":"builtin:ship-review","say":"Large changes, and changes to sensitive files, are reviewed before a commit.","on":true,"tier":"deny",
     "builtTier":"deny","passes":"twice","canAlways":true,"brake":"always","message":null,"fired":12,"bypasses":0}
    """#

    private static let practiceFit = #"""
    {"weights":{"recurrence":0.31,"cost":0.22,"rate":0.16,"reliability":0.14,"actionability":0.11,"decay":0.06},
     "method":"rank-correlation","samples":14,"labelled":9,"rhoBefore":0.41,"rhoAfter":0.62,
     "current":{"recurrence":0.25,"cost":0.25,"rate":0.2,"reliability":0.1,"actionability":0.1,"decay":0.1}}
    """#

    private static let practiceDraft = #"""
    {"message":"Before committing a change under CI or auth paths, run the review and the security audit on the staged diff.",
     "rationale":"Four sessions committed boundary paths with no review; two needed a follow-up fix.","costUsd":0.021}
    """#

    private static let suggestion = #"""
    {"name":"write-migrations","description":"How this project writes and verifies database migrations",
     "rationale":"Seen in 5 sessions: the same three steps, in the same order, after every schema change.",
     "suggestedBody":"1. Add the migration file.\n2. Run it against a scratch database.\n3. Regenerate the types."}
    """#

    // MARK: - Surfaces

    static var surfaces: [SurfaceSnapshot.Surface] {
        startup + sheets + popovers + paneSheets + chatStrips + chrome + supervisorSheets
    }

    private static let claudeMissing = "MARVIN works with Claude Code, and it was not found on this Mac. Install it as Anthropic describes: https://code.claude.com/docs/en/setup"
    private static let claudeOld = "Claude Code 2.1.300 is too old for MARVIN, which needs 2.1.354 or newer. Update it in Terminal with `claude update`, or with `brew upgrade claude-code` if it came from Homebrew. (/Users/demo/.local/bin/claude)"

    private static var startup: [SurfaceSnapshot.Surface] {
        let offlineText = StartupScreenText.offline(isBundled: false, logPath: "~/Library/Logs/MARVIN/sidecar.log")
        let bundledText = StartupScreenText.offline(isBundled: true, logPath: "~/Library/Logs/MARVIN/sidecar.log")
        return [
            fixed("startup-connecting", "Startup: connecting, after a long wait", [900], height: 480) {
                StartupConnectingView(since: Date().addingTimeInterval(-45), tabCount: 7, onShowLog: {}, onRetry: {})
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            },
            fixed("startup-offline-dev", "Startup: offline, developer checkout", [600, 900], height: 640) {
                StartupOfflineView(text: offlineText, reason: "Could not connect to the server.", canStartSidecar: true,
                                   onRestartEngine: {}, onShowLog: {}, onStartSidecar: {}, onRetry: {})
            },
            fixed("startup-offline-app", "Startup: offline, installed app", [600], height: 480) {
                StartupOfflineView(text: bundledText, reason: "Could not connect to the server.", canStartSidecar: false,
                                   onRestartEngine: {}, onShowLog: {}, onStartSidecar: {}, onRetry: {})
            },
            fixed("work-empty", "Editor column with no file open", [600], height: 480) { WorkPaneEmptyHint() },
            live("onboarding", "Onboarding: first launch", [900], height: 720) { OnboardingView() },
            fixed("onboarding-claude-missing", "Onboarding: Claude Code is not installed", [900], height: 640) {
                OnboardingView(startAtKey: true, claudeNeeded: claudeMissing)
            },
            fixed("onboarding-claude-old", "Onboarding: the installed Claude Code is too old", [900], height: 640) {
                OnboardingView(startAtKey: true, claudeNeeded: claudeOld)
            },
            fixed("settings-claude-old", "Settings: the installed Claude Code is too old", [520], height: 240) {
                Form {
                    ClaudeCodeSection(engine: SidecarHealth(
                        ok: true, auth: nil, claudeBinary: nil, claudeVersion: nil, claudeNeeded: true,
                        binaryNote: claudeOld, model: nil, modelIsLive: nil, dataDir: nil))
                }
                .formStyle(.grouped)
            },
            live("onboarding-key", "Onboarding: the API key, found", [900], height: 640) { OnboardingView(startAtKey: true) },
            fixed("onboarding-key-missing", "Onboarding: the API key, none yet", [900], height: 640) { OnboardingView(startAtKey: true) },
            live("welcome", "Welcome: project picker", [900], height: 640) { WelcomeView() },
            fixed("welcome-empty", "Welcome: no projects yet", [900], height: 640) { WelcomeView() },
            fixed("welcome-problem", "Welcome: the list of projects is damaged", [900], height: 640) {
                WelcomeView(shownProblem: "The list of projects is damaged (/Users/demo/.marvin/projects.json). Open a project to begin a new list; the damaged file is kept beside it.")
            },
            live("about", "About window", [420]) { AboutView() },
            fixed("update-prompt", "Update available sheet", [460, 560]) {
                UpdatePromptView(decision: UpdateDecision(updateAvailable: true, current: "1.1.7", latest: "1.2.0"),
                                 onSkip: {}, onLater: {}, onRelease: {})
            },
        ]
    }

    private static var sheets: [SurfaceSnapshot.Surface] {
        [
            fixed("shortcuts-sheet", "Keyboard shortcuts sheet", [640], height: 640) { ShortcutsHelpSheet() },
            live("command-palette", "Command palette (⇧⌘P)", [640]) { CommandPaletteSheet() },
            live("goto-line", "Go to line (⌃G)", [480]) { GoToLineSheet() },
            live("quick-open", "Quick Open (⌘P)", [640]) { QuickOpenSheet() },
            live("symbol-search", "Symbol search", [640]) { SymbolSearchSheet() },
            live("build-task", "Run task palette", [560]) { BuildTaskSheet() },
            fixed("confirm-sheet-tool", "Confirm sheet: a shell command", [520, 700], height: 460) {
                ConfirmSheet(request: SurfaceFixtures.bashConfirm!, askedBy: nil, onAllow: {}, onDeny: { _ in })
            },
            fixed("confirm-sheet-plan", "Confirm sheet: plan approval", [620, 700], height: 520) {
                ConfirmSheet(request: SurfaceFixtures.planConfirm!, askedBy: "Scout", onAllow: {}, onDeny: { _ in })
            },
            fixed("git-confirm-warn", "Git confirm sheet: discard", [520]) {
                GitConfirmSheet(actionVerb: "Discard", reason: "Overwrites uncommitted edits in 2 files.",
                                severity: "warn", paths: ["Sources/App/Services/SyncService.swift", "docs/architecture.md"],
                                context: GitConfirmContext(target: "in tab “retry policy” (marvin/retry-policy)"),
                                onConfirm: {}, onCancel: {})
            },
            fixed("git-confirm-danger", "Git confirm sheet: force push", [520]) {
                GitConfirmSheet(actionVerb: "Force-push", reason: "Rewrites the remote branch; other clones will diverge.",
                                severity: "danger", paths: [], onConfirm: {}, onCancel: {})
            },
            fixed("git-confirm-many", "Git confirm sheet: a long list, how much is missing, and no Discard yet", [520]) {
                GitConfirmSheet(actionVerb: "Discard", reason: "Overwrites uncommitted edits in 14 files.", severity: "danger", paths: manyPaths, onConfirm: {}, onCancel: {})
            },
            fixed("git-confirm-many-open", "The same, opened: every path whole", [520]) {
                GitConfirmSheet(actionVerb: "Discard", reason: "Overwrites uncommitted edits in 14 files.", severity: "danger", paths: manyPaths, onConfirm: {}, onCancel: {}, isOpen: true)
            },
            live("git-ref-picker", "Branch / ref picker", [620]) { GitRefPickerSheet(cwd: SurfaceFixtures.project) },
            fixed("rewind-sheet", "Rewind to here sheet", [520]) {
                RewindSheet(target: RewindTarget(turnId: "t1", projectId: "atlas", sessionId: "s1"),
                            preview: rewindPreview, onDone: { _ in })
            },
            fixed("lane-sheet", "Lane sheet", [460]) { LaneSheet(initial: ["Sources/App/Services", "docs"], onSave: { _ in }) },
            fixed("prepare-mr", "Prepare merge request sheet", [640]) {
                PrepareMRSheet(worktrees: worktrees, onPrepare: { _, _, _, _, _ in })
            },
            fixed("notice-sheet", "Tell every tab (project notice) sheet", [460]) {
                ProjectNoticeSheet(onClose: {}, onPost: { _, _ in })
            },
            live("file-mention", "Attach a project file picker", [560], height: 420) { FileMentionPicker(onPick: { _ in }) },
            fixed("file-new-entry", "New file sheet", [420]) {
                NewEntrySheet(context: NewEntryContext(parentDir: "\(SurfaceFixtures.project)/Sources/App", kind: .file),
                              onCreate: { _ in }, onCancel: {})
            },
            fixed("file-rename", "Rename sheet", [420]) {
                RenameSheet(context: RenameContext(node: FileNode(
                    name: "SyncService.swift", path: "Sources/App/Services/SyncService.swift", type: "file", children: nil)),
                    onRename: { _ in }, onCancel: {})
            },
            fixed("audit-report", "Session audit report sheet", [640], height: 560) {
                ChatPreviewView().auditReportSheet(.init(
                    text: "Two findings. The retry helper swallows the final error, and no test covers the give-up path.",
                    path: ".marvin/audits/audit.md", findingCount: 2, findings: []))
            },
        ]
    }

    private static var popovers: [SurfaceSnapshot.Surface] {
        [
            live("popover-activity", "Status bar: activity popover", [380]) {
                ActivityPopover(projectId: "prj_atlas", sessionId: "fixture-session", workDir: SurfaceFixtures.project)
            },
            fixed("popover-notifications", "Status bar: notifications", [340]) { NotificationLogPopover(notifications: notifications) },
            fixed("popover-notifications-empty", "Status bar: notifications — empty", [340]) { NotificationLogPopover(notifications: []) },
            fixed("popover-subagents", "Status bar: subagents", [300]) { SubagentStatsPopover(summary: subagents) },
            live("popover-context", "Status bar: context detail", [340]) {
                ContextDetailPopover(resident: 118_000, billable: 9_400, workDir: SurfaceFixtures.project,
                                     model: "claude-opus-5", window: 200_000, personality: "marvin",
                                     graphCalls: 31, fileReadCalls: 74, estimate: .constant(nil))
            },
            fixed("popover-file-history", "Editor: file history popover", [360]) {
                FileHistoryPopover(commits: commits, isLoading: false)
            },
            fixed("popover-file-history-empty", "Editor: file history — empty", [360]) {
                FileHistoryPopover(commits: [], isLoading: false)
            },
            fixed("popover-slash", "Composer: slash command popup", [520]) {
                SlashCommandPopup(matches: slashCommands, selected: 0, maxListHeight: 220, query: "re", onPick: { _ in })
                    .padding(8)
            },
            fixed("popover-slash-empty", "Composer: slash command popup — no match", [520]) {
                SlashCommandPopup(matches: [], selected: 0, maxListHeight: 220, query: "zzz", onPick: { _ in })
                    .padding(8)
            },
        ]
    }

    private static var paneSheets: [SurfaceSnapshot.Surface] {
        var out: [SurfaceSnapshot.Surface] = [
            live("plugins-install-sheet", "Plugins: install sheet", [520]) { PluginsPane().installSheet },
            live("skills-add-sheet", "Skills: add from GitHub sheet", [520]) { SkillsPane().addFromGitSheet },
            live("skills-view-sheet", "Skills: view a skill", [700], height: 520) {
                SkillsPane().skillViewerSheet(.init(name: "pr-review", path: ".claude/skills/pr-review/SKILL.md",
                    content: "---\nname: pr-review\n---\n\n# Pre-landing review\n\n- Read the diff.\n- Name every boundary path.\n"))
            },
            live("skills-source-sheet", "Skills: set source sheet", [520]) {
                LibraryAddressSheet(
                    desk: LibraryUpdateDesk(one: "skill", model: LibraryUpdatesModel(seed: LibraryState(), project: nil)),
                    row: LibraryRow(id: "skill:pr-review", name: "pr-review", state: .yours), project: nil)
            },
        ]
        if let s = decode(SkillsIndexResponse.DiscoveredSuggestion.self, suggestion) {
            out.append(live("skills-suggestion-sheet", "Skills: discovered suggestion", [600], height: 520) {
                SkillsPane().discoveredDetailSheet(s)
            })
        }
        if let f = decode(PracticeFinding.self, practiceFinding) {
            out.append(live("practice-fixed-sheet", "Practice: mark fixed sheet", [460]) { PracticePane().fixedSheet(f) })
            if let d = decode(PracticeDraft.self, practiceDraft) {
                out.append(live("practice-draft-approve-sheet", "Practice: a drafted message that becomes a rule", [520]) {
                    PracticePane(seedDraft: d).draftSheet(findingId: f.id, rule: nil, finding: f)
                })
            }
            out.append(live("practice-dismiss-sheet", "Practice: dismiss sheet", [460]) { PracticePane().dismissSheet(f) })
        }
        if let r = decode(PracticeRule.self, practiceRule) {
            out.append(live("practice-rule-sheet", "Practice: edit rule message sheet", [520]) { PracticePane().ruleMessageSheet(r) })
            if let d = decode(PracticeDraft.self, practiceDraft) {
                out.append(live("practice-draft-sheet", "Practice: model-drafted message sheet", [520]) {
                    PracticePane(seedDraft: d).draftSheet(findingId: r.fingerprint, rule: r)
                })
            }
        }
        out += practiceRuleSheets
        if let fit = decode(PracticeFit.self, practiceFit) {
            out.append(live("practice-fit-sheet", "Practice: fit weights sheet", [460]) { PracticePane(seedFit: fit).fitSheet })
        }
        return out
    }

    /// The sheets of the user's own rules and of the rule set (PracticeRuleSheets.swift).
    private static var practiceRuleSheets: [SurfaceSnapshot.Surface] {
        func own(_ change: (inout PracticeRuleForm) -> Void) -> PracticeOwnRuleSheet {
            var form = PracticeRuleForm()
            change(&form)
            return PracticeOwnRuleSheet(projectId: "prj_atlas", workDir: "/tmp/demo/Atlas", seed: form) { _ in }
        }
        func set(_ id: String, _ title: String, _ set: String, first: Bool = false, endsReview: Bool = false) -> SurfaceSnapshot.Surface {
            SurfaceSnapshot.Surface(id, title, .populated, widths: [500], settleMs: 1200, prepareEachAppearance: true,
                                    prepare: { PaneKitFixtures.practiceEndsReview = endsReview }) {
                AnyView(PracticeSetSheet(projectId: "prj_atlas", set: set, first: first, ownRules: first ? 0 : 4) { _ in })
            }
        }
        let text = "Never edit generated files; change the template in tools/templates instead."
        var out = [
            live("practice-own-rule-sheet", "Practice: new rule, empty", [480]) { own { _ in } },
            live("practice-own-rule-filled", "Practice: new rule, a stop that a skill lifts", [480]) {
                own { $0.text = text; $0.paths = "src/generated/**"; $0.skills = "pr-review" }
            },
            live("practice-own-rule-gives-way", "Practice: new rule, a stop that gives way", [480]) {
                own { $0.text = "Ask before a release is tagged."; $0.moment = .command; $0.command = "git tag" }
            },
            live("practice-own-rule-advice", "Practice: new rule, only advice", [480]) {
                own { $0.text = "Answer in short sentences."; $0.moment = .always }
            },
            set("practice-set-sheet", "Practice: change the working rules", "template"),
            set("practice-set-ends-review", "Practice: a choice that ends the review before a commit", "blank", endsReview: true),
            set("practice-set-first", "Practice: the question at the first project", "template", first: true),
            live("practice-try-result", "Practice: try a rule, the result", [460]) {
                PracticeTryView(seed: .init(days: 30, watched: true, fired: 14, sessions: 6, read: 38, inWindow: 41, complete: false, estimate: true, examples: [
                    .init(sessionId: "s1", at: "2026-10-27T17:00:00Z", tool: "Edit", what: "src/generated/client/RetryPolicy.swift"),
                    .init(sessionId: "s2", at: "2026-10-26T09:00:00Z", tool: "Edit", what: "src/generated/models/Order.swift"),
                ])) { throw CancellationError() }.marvinSheet(width: 460)
            },
        ]
        let before = "# Atlas\n\nRun the tests with make test.\n"
        let after = before + "\n<!-- marvin:practice:start -->\n## Working rules\n\n- \(text)\n<!-- marvin:practice:end -->\n"
        func line(_ before: String, _ after: String, exists: Bool = true) -> PracticeLine {
            .init(file: "AGENTS.md", path: "/tmp/demo/Atlas/AGENTS.md", exists: exists, mtime: 1, line: text, already: before == after, before: before, after: after)
        }
        for (id, title, remove, l) in [
            ("practice-line-sheet", "Practice: write a line into the project's file", false, line(before, after)),
            ("practice-line-new-file", "Practice: the project has no such file yet", false, line("", String(after.dropFirst(before.count + 1)), exists: false)),
            ("practice-line-remove", "Practice: take the line out", true, line(after, before)),
            ("practice-line-nothing", "Practice: the file already says it", false, line(after, after)),
        ] {
            out.append(live(id, title, [520]) {
                PracticeLineSheet(projectId: "prj_atlas", workDir: "/tmp/demo/Atlas", text: text, remove: remove, line: l) {}
            })
        }
        if let w = decode(PracticeWorkingRule.self, practiceWorking) {
            out.append(live("practice-working-sheet", "Practice: edit the message of one of MARVIN's rules", [460]) { PracticePane().workingMessageSheet(w) })
        }
        return out
    }

    private static func chatStrip(_ id: String, _ title: String,
                                  _ setUp: @escaping @MainActor (ChatPreviewModel, MarvinBridge) -> Void) -> SurfaceSnapshot.Surface {
        S(id, title, .populated, widths: [520, 900], height: 720, configure: { b in
            SurfaceFixtures.populateBridge(b)
            let m = ChatPreviewModel.shared
            m.messages = SurfaceFixtures.transcript
            m.queuedMessages = []
            m.lastError = nil
            m.lastSentMessage = nil
            m.transientNotice = nil
            m.pendingConfirms = []
            setUp(m, b)
        }) { AnyView(ChatPreviewView()) }
    }

    private static var chatStrips: [SurfaceSnapshot.Surface] {
        [
            chatStrip("chat-pane-empty", "Chat pane: a new tab, nothing said") { m, _ in m.messages = [] },
            chatStrip("chat-pane-error", "Chat pane: the last turn failed, seen in a tab opened again") { m, _ in
                m.show(TurnFailure(error: "The connection to the model was lost after 40 s. Your message was kept."))
            },
            chatStrip("chat-pane-account", "Chat pane: the tab belongs to another account, and the button that sends anyway") { m, _ in
                m.show(TurnFailure(error: "This session was started with another account or key than the one you use now.", code: AccountSwitch.code))
                m.lastSentMessage = "Now add the retry test."
            },
            chatStrip("chat-pane-error-runtime", "Chat pane: a wakeup's turn failed — whose it was, and no Retry") { m, _ in
                m.show(TurnFailure(error: "The connection to the model was lost after 40 s.", author: "runtime"))
                m.lastSentMessage = "Now add the retry test."
            },
            chatStrip("chat-pane-account-supervisor", "Chat pane: the supervisor's turn was refused for another account — no button that sends") { m, _ in
                m.show(TurnFailure(error: "x", code: AccountSwitch.code, author: "supervisor"))
                m.lastSentMessage = "Now add the retry test."
            },
            chatStrip("chat-pane-claude-missing", "Chat pane: Claude Code is not installed") { m, _ in
                m.show(TurnFailure(error: claudeMissing, code: ClaudeCode.code))
                m.lastSentMessage = "Now add the retry test."
            },
            chatStrip("chat-pane-claude-old-runtime", "Chat pane: a wakeup's turn met a Claude Code that is too old") { m, _ in
                m.show(TurnFailure(error: claudeOld, code: ClaudeCode.code, author: "runtime"))
            },
            chatStrip("chat-pane-notice", "Chat pane: notice banner (failure)") { m, _ in
                m.transientNotice = "Could not merge: the branch has a conflict in SyncService.swift."
                m.transientNoticeIsFailure = true
            },
            chatStrip("chat-pane-compacting", "Chat pane: the program summarises the conversation so far") { m, _ in
                m.isSending = true
                m.isCompacting = true
            },
            chatStrip("chat-pane-confirm", "Chat pane: a confirm waiting in the tray") { m, _ in
                if let c = SurfaceFixtures.bashConfirm { m.pendingConfirms = [c] }
            },
            fixed("chat-rows-variants", "Chat rows: machine message, attachment, orphan result, unknown block, redacted thinking", [520, 900]) {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(rowVariants) { ChatMessageRow(message: $0) }
                }.padding(16)
            },
            fixed("chat-attachments", "Composer: attachment chips", [520, 900]) {
                ChatAttachmentsBar(attachments: .constant(attachments)).padding(12)
            },
            fixed("chat-closed-session", "Chat tray: the session on screen was closed elsewhere", [320, 520]) { ClosedSessionStrip {} },
            live("chat-mode-toolbar", "Composer: mode toolbar", [520]) { ChatModeToolbar().padding(12) },
            live("chat-agents-footer", "Composer: agents footer", [520, 900]) { ChatAgentsFooter().padding(12) },
            fixed("chat-changes-strip", "Chat: agent changes strip", [520, 900]) {
                AgentChangesStrip(files: changedFiles, unsentComments: 2, onReview: {}).padding(12)
            },
        ]
    }

    private static var rowVariants: [ChatMessage] {
        let at = Date(timeIntervalSince1970: 1_700_000_000)
        func msg(_ id: String, _ role: ChatRole, _ blocks: [ChatBlock]) -> ChatMessage {
            ChatMessage(id: id, role: role, blocks: blocks, isStreaming: false, createdAt: at)
        }
        var resumed = msg("v3", .user, [.text(id: "v3t", text: "Go on where the restart cut you off. Look at the last step first.")])
        resumed.author = "runtime"
        var program = msg("v4", .user, [.text(id: "v4t", text: "The nightly run is done. Please look at the two failures.")])
        program.author = "external"
        return [
            resumed, program,
            msg("v1", .user, [.text(id: "v1t", text: "[scheduled wakeup — background job done: gated docs commit]\nexit code 0")]),
            msg("v2", .assistant, [.orphanToolResult(id: "v2o", toolUseId: "use-9", output: "3 files changed", isError: false),
                                   .thinking(id: "v2k", text: "", redacted: true),
                                   .unknown(id: "v2u", kind: "server_tool_use", raw: #"{"type":"server_tool_use","name":"web_search"}"#),
                                   .text(id: "v2t", text: "| Check | Result |\n| --- | --- |\n| Unit tests | 6 passed |\n| Typecheck | 1 error |\n\n```ts\nexport const policy = { attempts: 4 }\n```")]),
        ]
    }

    private static var chrome: [SurfaceSnapshot.Surface] {
        [
            fixed("bottom-tab-strip", "Bottom panel: tab strip", [520, 900]) {
                BottomPanelTabStrip(panel: BottomPanelState(isOpen: true, activeTab: .problems), errorCount: 2, warningCount: 7)
            },
            live("problems-pane", "Bottom panel: Problems", [760], height: 300, configure: { b in
                SurfaceFixtures.populateBridge(b)
                b.applyDiagnostics([
                    DiagnosticItem(severity: .error, message: "Argument of type 'number' is not assignable to parameter of type 'string'.",
                                   filePath: "\(SurfaceFixtures.project)/src/client.ts", line: 58, col: 12, source: "tsc"),
                    DiagnosticItem(severity: .warning, message: "'policy' is assigned a value but never used.",
                                   filePath: "\(SurfaceFixtures.project)/src/client.ts", line: 12, col: 7, source: "eslint"),
                    DiagnosticItem(severity: .info, message: "File can be converted to an ES module.",
                                   filePath: "\(SurfaceFixtures.project)/scripts/seed.js", line: 1, col: 1, source: "tsc"),
                ])
            }) { DiagnosticsPanelView() },
            fixed("problems-pane-empty", "Bottom panel: Problems — empty", [760], height: 300) { DiagnosticsPanelView() },
            fixed("preview-pane-empty", "Preview pane — no page", [760], height: 420) { PreviewPaneView() },
            live("project-tools", "Files: Outline / Timeline / Tasks sections", [260, 420], height: 480) {
                ProjectToolsPanel(openSections: .constant(3))
            },
            live("left-pane", "Left pane with the activity rail", [320], height: 720) { LeftPane() },
            live("brain-pane", "Brain pane (Metal content does not rasterise offscreen)", [520], height: 280) { BrainPaneView() },
        ]
    }

    private static var supervisorSheets: [SurfaceSnapshot.Surface] {
        [
            fixed("sup-raise-cap-sheet", "Supervisor: raise the daily cap", [460]) {
                SupervisorRaiseCapSheet(
                    model: SurfaceSupervisorFixtures.model(SurfaceSupervisorFixtures.status()),
                    item: SurfaceSupervisorFixtures.guardrail(code: "budget", label: "Daily cap reached",
                                                              detail: "$5.00 of $5.00 spent today.", verb: "raise_cap"),
                    onClose: {})
            },
            fixed("sup-guard-sheet", "Supervisor: set the guard command", [460]) {
                SupervisorGuardSheet(current: "make disk-ok", onClose: {}, onReview: { _ in })
            },
            fixed("sup-merge-sheet", "Supervisor: allow merging when a gate passes", [460]) {
                SupervisorMergeSheet(replacing: false, onClose: {}, onReview: { _ in })
            },
            fixed("sup-charter-sheet", "Supervisor: charter", [600], height: 560) {
                SupervisorCharterSheet(model: SurfaceSupervisorFixtures.model(SurfaceSupervisorFixtures.status()), onClose: {})
            },
        ]
    }
}
