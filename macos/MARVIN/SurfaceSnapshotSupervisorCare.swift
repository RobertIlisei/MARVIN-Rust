// SurfaceSnapshotSupervisorCare — the cards that ask for a right, the report,
// and the pages of limits, reminders, web sites, notes and first messages.
// Every name is invented. `SupervisorPageFixtures.inspector` and `.sheet` make a surface.

import MARVINLogic
import SwiftUI

@MainActor enum SupervisorCareFixtures {
    private typealias F = SurfaceSupervisorFixtures
    private typealias P = SupervisorPageFixtures

    // MARK: - Cards, as the engine sends them

    private static func approve(_ label: String) -> [SupervisorInboxItem.Action] {
        [.init(id: "approve", label: label, role: "consent", recommended: true, requiresExpanded: true), dismiss]
    }
    private static let dismiss = SupervisorInboxItem.Action(id: "dismiss", label: "Dismiss", role: "dismiss")

    private static func json(_ text: String) -> SupervisorJSON { SupervisorJSON.parse(Data(text.utf8)) ?? .null }

    private static func card(_ id: String, tab: String? = nil, act: SupervisorInboxItem.RawAct? = nil, says: String? = nil,
                             actions: [SupervisorInboxItem.Action], queue: SupervisorQueueCard?) -> SupervisorInboxItem {
        SupervisorInboxItem(id: "inbox-\(id)", createdAt: F.iso(3), sessionId: tab, tabTitle: tab == F.ids[1] ? "Draft the quickstart section" : nil, kind: queue == nil ? "scope" : "queue",
                            escalatedBecause: .init(code: "human-only", label: "What the supervisor may do without you is yours to give"),
                            rawAct: act, recommendation: says.map { .init(actionId: "approve", text: $0) }, actions: actions, queue: queue)
    }

    private static func mandateText(shadow: Bool) -> [String] {
        ["It may answer a question a tab asks, also one it ends its turn with, when the question names nothing that stays yours.",
         shadow ? "Shadow: it only records what it would have done, so that you can compare. It does nothing." : "On: it does this without asking you.",
         "In every tab it watches, where you set the tab to \"answer-questions\" or higher.", "At most 20 times a day.",
         "Until \(P.iso(ahead: 30 * 1440)). You can take it back at any time; the emergency stop ends it at once.",
         "Never: production, deploys, the main line, release tags, deleting data, throwing work away, money, contracts, credentials, switching a check off, or its own rights and limits."]
    }

    private static func mandateTerms(_ mode: String, _ perDay: Int, days: Double) -> SupervisorJSON {
        json(#"{"category":"questions","mode":"\#(mode)","tabs":"watched","perDay":\#(perDay),"expiresAt":"\#(P.iso(ahead: days * 1440))"}"#)
    }

    static let mandate = card("mandate", says: "You asked for this; approve it here to give it.", actions: approve("Allow this"),
                              queue: .init(kind: "mandate", text: mandateText(shadow: true), label: "Tab questions", terms: mandateTerms("shadow", 20, days: 30)))
    static let mandateChanged = card("mandate-changed", says: "In shadow it said the same as you 27 of 28 times, and three tabs waited overnight for an answer.", actions: approve("Allow this"),
                                     queue: .init(kind: "mandate", text: mandateText(shadow: false), label: "Tab questions", askedBy: "supervisor",
                                                  terms: mandateTerms("on", 20, days: 30), replacedTerms: mandateTerms("shadow", 12, days: 9)))
    static let mandateRefused = card("mandate-refused", act: .init(toolName: "mandate", summary: "Mandate"), actions: [dismiss],
                                     queue: .init(kind: "mandate-refused", text: ["Your mandate for \"Merged tabs\" no longer counts: it is wider than what you last approved.",
                                                                                  "These acts are yours again. Give a new one if you still want it."], label: "Merged tabs"))

    private static func grantText(_ file: String?) -> [String] {
        ["Once, in this tab only, and only for exactly the act shown above.",
         "Until \(P.iso(ahead: 180)). It is used up before the act starts, also when the act then fails."]
            + (file.map { ["Only while these files are as they are now: \($0)."] } ?? [])
            + ["Not checked: what other files, the branch, a server or another place hold by then.", "Not in a turn that another program started or wrote into.",
               "The tab may ask for it at any moment until then, also while you are away."]
    }
    static let grant = card("grant", tab: F.ids[1], act: .init(toolName: "Bash", input: .object(["command": .string("cd /work/atlas && make demo-data")]), summary: "cd /work/atlas && make demo-data"),
                            actions: approve("Allow once"), queue: .init(kind: "grant", text: grantText("/work/atlas/Makefile")))
    static let grantLong = card("grant-long", tab: F.ids[1],
                                act: .init(toolName: "Write", input: .object([
                                    "file_path": .string("/work/atlas/scripts/seed.sh"),
                                    "content": .string((["#!/bin/sh", "set -eu", ""] + (1...14).map { "atlas import --table table_\($0) --from fixtures/table_\($0).csv" }).joined(separator: "\n")),
                                ]), summary: "Write /work/atlas/scripts/seed.sh"),
                                actions: approve("Allow once"), queue: .init(kind: "grant", text: grantText(nil)))

    private static func commandText(_ pins: Bool) -> [String] {
        ["It runs exactly the text above, as you, in the project's main checkout. A merge may change files there while it runs.",
         "It is ended after 900 seconds if it still runs. What it leaves in the background when it ends is ended too.",
         "The supervisor may start it whenever it finds a reason, by its name, and can add nothing to it. So can your own click.",
         "At most 6 times a day. Never while an earlier run of it still goes on."]
            + (pins ? ["MARVIN starts it by itself, without asking: Mon–Fri at 08:00; after a merge.",
                       "Only while these files are as they are now: /work/atlas/scripts/nightly.sh.",
                       "Not checked: what these files do, and what else they load. Read them before you approve.",
                       "Look at /work/atlas/scripts/nightly.sh: it names a release."]
                    : ["Not checked: which files it runs or reads. A change to one of them changes what it does."])
            + ["It gets no key and no variable of MARVIN. The emergency stop ends it with everything it started; you can take it back at any time."]
    }
    private static let commandTerms = json(#"{"name":"check","command":"npm run check","folder":".","limitSeconds":900,"startedBy":["supervisor"],"perDay":6,"times":[],"events":[],"overlap":false,"afterCommit":false,"onlyYou":false,"pins":{}}"#)
    private static func nightly(_ limit: Int, _ command: String) -> SupervisorJSON {
        json(#"{"name":"nightly","command":"\#(command)","folder":"scripts","limitSeconds":\#(limit),"startedBy":["supervisor"],"perDay":6,"times":[{"at":"08:00","days":[1,2,3,4,5]}],"events":["branch-merged"],"late":"once","overlap":false,"afterCommit":false,"onlyYou":false,"pins":{"/work/atlas/scripts/nightly.sh":"d"}}"#)
    }
    static let command = card("command", act: .init(toolName: "named_command", input: commandTerms, summary: "check"), actions: approve("Approve command"),
                              queue: .init(kind: "command", text: commandText(false), terms: commandTerms))
    static let commandLong: SupervisorInboxItem = {
        let steps = (1...9).map { "npm run check:part-\($0) -- --reporter dot" }.joined(separator: " && \\\\\\n  ")
        return card("command-long", act: .init(toolName: "named_command", input: .null, summary: "nightly"), actions: approve("Approve command"),
                    queue: .init(kind: "command", text: commandText(true),
                                 extra: "This one touches what stays yours: a release. You approve it knowing that; nothing but your own click will ever start it.",
                                 terms: nightly(900, steps), replacedTerms: nightly(600, "./nightly.sh")))
    }()
    static let commandEnded = card("command-ended", act: .init(toolName: "named_command", input: commandTerms, summary: "check"), actions: [dismiss],
                                   queue: .init(kind: "command-refused", text: ["Your command \"check\" no longer counts: scripts/check.sh changed after you approved it.",
                                                                                "It does not run any more. Approve it again if you still want it."]))
    static let commandMissed = card("command-missed", actions: [dismiss],
                                    queue: .init(kind: "command-refused", text: ["\"nightly\" was due at 08:00 and did not start: it reached its limit of 6 starts a day.",
                                                                                 "It starts again at its next time."]))
    static let mergeEnded = card("merge-ended", act: .init(toolName: "propose_merge", input: .object(["target": .string("release/2.4"), "gate": .string("make test-release")]), summary: "merge"), actions: [dismiss],
                                 queue: .init(kind: "merge-refused", text: ["Your standing merge into release/2.4 no longer counts: the card you approved says something else.",
                                                                            "Nothing merges into release/2.4 by itself. Give the authorisation again if you still want it."]))
    static let guardEnded = card("guard-ended", act: .init(toolName: "propose_guard", input: .object(["command": .string("make check")]), summary: "guard"), actions: [dismiss],
                                 queue: .init(kind: "guard-refused", text: ["The guard command of your queue no longer counts: the ledger does not say that you approved it.",
                                                                            "The queue and the standing merge wait. Approve a guard command again to go on."]))
    static let program = card("program", tab: F.ids[2], actions: [dismiss],
                              queue: .init(kind: "program", text: ["The program node (process 48213) of a tab takes 9.4 GB with all it started; your limit is 8 GB.",
                                                                   "It still runs. Stop it in the tab, or let MARVIN end such programs."]))
    static let programEnded = card("program-ended", tab: F.ids[2], actions: [dismiss],
                                   queue: .init(kind: "program", text: ["The program node (process 48213) of a tab takes 9.4 GB with all it started; your limit is 8 GB.",
                                                                        "MARVIN ended it, with all it started, because you switched that on."]))
    static let unknown = card("unknown", act: .init(toolName: "share_window", input: .object(["marvinSessionId": .string(F.ids[0]), "forMinutes": .number(30)]), summary: "Share the window of tab \(F.ids[0])"),
                              actions: approve("Allow sharing"), queue: .init(kind: "share-window", text: ["It may see the window of one tab for 30 minutes."], label: "Shared window"))

    private static func plan(_ steps: Int, shortened: Bool = false) -> SupervisorInboxItem.RawAct {
        let text = (["## Retry with backoff", ""] + (1...steps).map { "\($0). Step \($0): change only the client, then run the retry tests." }).joined(separator: "\n")
        return .init(toolName: "approve_plan", input: .object(["marvinSessionId": .string(F.ids[0]), "plan": .string(text)]), digest: "d", summary: "Approve the plan of tab \(F.ids[0])",
                     shortened: shortened ? .init(field: "plan", shown: 4_000, of: 9_120) : nil)
    }
    private static func planCard(_ act: SupervisorInboxItem.RawAct) -> SupervisorInboxItem {
        SupervisorInboxItem(id: "inbox-plan", createdAt: F.iso(5), sessionId: F.ids[0], tabTitle: "Add retry with backoff to the HTTP client", kind: "scope",
                            escalatedBecause: .init(code: "human-only", label: "Only you can approve a plan"), rawAct: act,
                            recommendation: .init(actionId: "approve", text: "Each step stays inside what you asked for."),
                            grounds: [F.ground("dod", "dod", "Retries are covered by tests", strong: true)],
                            actions: [.init(id: "approve", label: "Approve plan", role: "consent", recommended: true, requiresExpanded: true),
                                      .init(id: "deny", label: "Not yet", role: "refuse")])
    }

    private static func tabCard(_ id: String, tool: String, title: String, _ tab: SupervisorInboxItem.NewTab, says: String? = nil) -> SupervisorInboxItem {
        SupervisorInboxItem(id: "inbox-\(id)", createdAt: F.iso(2), sessionId: nil, kind: "new-tab", escalatedBecause: .init(code: "shadow", label: "The pull would start this tab"),
                            rawAct: .init(toolName: tool, input: .object(["title": .string(title)]), summary: title),
                            recommendation: says.map { .init(actionId: "open", text: $0) },
                            actions: [.init(id: "open", label: "Open tab", role: "consent", recommended: true), .init(id: "edit", label: "Edit…", role: "edit"), dismiss], newTab: tab)
    }
    static let investigation = tabCard("investigate", tool: "investigate", title: "Investigate: why the cache test fails at night",
                                       .init(firstMessage: "Find out why the cache test fails only at night. Change nothing. Answer with the cause, the file and the line.",
                                             title: "Investigate: why the cache test fails at night",
                                             tree: .init(baseRef: "main", baseSha: "85a0492e1c"), posture: .init(modelLabel: "Sonnet 5.5", effort: "medium", strategy: "gated", mode: "ask"),
                                             wider: [], requestedBy: .init(kind: "supervisor", at: F.iso(2)), delegation: "answer-questions", follow: "scope-met"),
                                       says: "It failed on four nights and never by day.")
    static let pulled = tabCard("pulled", tool: "new_session", title: "Retry backoff",
                                .init(firstMessage: F.longBriefNewTabItem.newTab?.firstMessage ?? "", title: "Retry backoff", tree: .init(baseRef: "main", baseSha: "85a0492e1c"),
                                      posture: .init(model: "claude-opus-5-5", modelLabel: "Opus 5.5", effort: "high", strategy: "full", mode: "agent"), wider: ["model"],
                                      requestedBy: .init(kind: "backlog", ref: "retry-backoff"), delegation: "observe"),
                                says: "`retry-backoff` is the next ready item under your policy.")

    // MARK: - Pages

    private static let report: SupervisorReport = {
        let text = "# Atlas\n\nThe supervisor watches and proposes; it does nothing on its own.\n\n## Waits for you\n\nNothing.\n\n## Merged\n\n- retry-backoff into main\n\n## Cost\n\n- 3.20 of 10 USD\n"
        return SupervisorReport(
            schedule: .at("18:30", days: [1, 2, 3, 4, 5]), title: "Atlas", state: "The supervisor watches and proposes; it does nothing on its own.", since: F.iso(1_440),
            sections: [
                .init(id: "waiting", title: "Waits for you", lines: ["Allow push, for 12 minutes", "Which store should the test cache use?, for 3 hours"]),
                .init(id: "wrong", title: "Went wrong", lines: ["nightly failed with exit 1"]),
                .init(id: "merged", title: "Merged", lines: ["retry-backoff into main", "cache-test into main"]),
                .init(id: "tabs", title: "Tabs", lines: ["Add retry with backoff to the HTTP client: working, plan 5 of 8", "Publish the release branch: waits for you"]),
                .init(id: "commands", title: "Commands", lines: ["nightly, started by its time: exit 1 after 40 s", "docs, started by the user: exit 0 after 71 s", "12 older ones are left out"]),
                .init(id: "decided", title: "Decided for you", lines: ["4 permission cards, 1 merged tab closed"]),
                .init(id: "cost", title: "Cost", lines: ["3.20 of 10 USD today"]),
            ],
            text: text, reports: (1...3).map { .init(id: "report-\($0)", day: "2026-12-2\(9 - $0)", at: F.iso(Double($0) * 1_440 - 300), text: text) })
    }()

    private static let now: [String: Double] = ["freeMemoryPct": 52.4, "swapGb": 1.2, "freeDiskGb": 212, "loadPerCore": 0.6]
    private static let machine = SupervisorMachine(limits: ["minFreeMemoryPct": 40, "maxSwapGb": 4, "minFreeDiskGb": 20, "maxProgramGb": 8], stopPrograms: true, now: now)
    private static let web = SupervisorWeb(domains: ["docs.example.com", "example.org", "a-very-long-name-of-a-reference-site.example.net"], perDay: 20, usedToday: 3)
    private static let notes = SupervisorNotes(notes: [
        .init(name: "release-window", text: "Merges wait until the release branch is cut. You said so on Monday; it ends with the tag.", updatedAt: F.iso(40), by: "user"),
        .init(name: "retry-work", text: "The retry work needs two more tabs after the client is merged: the queue worker and the import job.\nThe import job waits for the new fixture files.", updatedAt: F.iso(1_500)),
        .init(name: "watch-flaky-cache-test", text: "Seen red on four nights, never by day.", updatedAt: F.iso(6_000), by: "external (night watch)"),
    ], used: 268)
    private static let frame = "# How we work here\n\nRead the plan first. Change only the files it names.\n\n{{task}}\n\nRun the suite before you say that it is done.\n"
    private static let texts = SupervisorTemplates(files: [
        .init(name: "brief", path: "docs/first-message.md", approvedAt: F.iso(9_000)),
        .init(name: "closing-words", path: "docs/closing-words.md", kind: "standing", approvedAt: F.iso(9_000),
              problem: "docs/closing-words.md (\"closing-words\") changed after the user approved it; it is used again when they approve it again"),
    ], shown: .init(path: "docs/first-message.md", digest: "d", text: frame))

    // MARK: - Surfaces

    private static func cardSurface(_ id: String, _ title: String, _ item: SupervisorInboxItem, open: Bool = false, enabled: Bool = true,
                                    configure: @escaping (SupervisorModel) -> Void = { _ in }) -> SurfaceSnapshot.Surface {
        SurfaceSnapshot.Surface("sup-card-\(id)", title, .fixture, widths: [260, 420], prepare: SurfaceSnapshot.seedSessions) {
            AnyView(SupervisorInboxRow(model: F.model(F.status(open: 1), items: [item]) { m in
                if open { m.expandedCards = [item.shownKey] }
                configure(m)
            }, item: item, enabled: enabled, compact: true).padding(.vertical, MarvinSpace.m))
        }
    }

    /// Normal with much in it, nothing in it, refused with the old answer, and an engine without the route.
    private static func page<V: Equatable & Sendable>(_ id: String, _ page: SupervisorPage, _ path: ReferenceWritableKeyPath<SupervisorModel, SupervisorAnswer<V>>,
                                                      full: V, empty: V, height: CGFloat) -> [SurfaceSnapshot.Surface] {
        [
            P.inspector("sup-\(id)", "\(page.title) — much in it", page: page, height: height) { $0[keyPath: path] = .init(full) },
            P.inspector("sup-\(id)-empty", "\(page.title) — nothing set or kept yet", page: page, height: height) { $0[keyPath: path] = .init(empty) },
            P.inspector("sup-\(id)-refused", "\(page.title) — the engine refuses, the old answer stays", page: page, height: height) {
                $0[keyPath: path] = .init(full, problem: .refused("The file is damaged: line 14 cannot be read."))
            },
            P.inspector("sup-\(id)-old-engine", "\(page.title) — an engine without this route", page: page, height: 160) { $0[keyPath: path] = .init(nil, problem: .tooOld) },
        ]
    }

    /// A form with something typed into it, as wide as the inspector's content.
    private static func form(_ id: String, _ title: String, height: CGFloat, _ make: @escaping (SupervisorModel) -> some View) -> SurfaceSnapshot.Surface {
        SurfaceSnapshot.Surface(id, title, .fixture, widths: [260, 420], height: height) {
            AnyView(make(F.model(F.status())).padding(.horizontal, 12).padding(.vertical, 10).frame(maxHeight: .infinity, alignment: .top))
        }
    }

    static var surfaces: [SurfaceSnapshot.Surface] {
        [
            cardSurface("mandate", "A mandate the user asked for: what it gives, sentence by sentence", mandate),
            cardSurface("mandate-changed", "A mandate the supervisor asks for: its reason, what stands now and what would", mandateChanged),
            cardSurface("mandate-refused", "A mandate that no longer counts: what, why, one thing to do", mandateRefused),
            cardSurface("grant", "One command once, in one tab: the exact command", grant),
            cardSurface("grant-long", "A long file text once: consent waits until all of it was opened", grantLong),
            cardSurface("grant-long-open", "The same, opened: Allow is there", grantLong, open: true),
            cardSurface("command", "A named command: the exact text and its terms", command),
            cardSurface("command-long", "A long command in the place of another one: closed", commandLong),
            cardSurface("command-long-open", "The same, opened, with what changes", commandLong, open: true),
            cardSurface("command-ended", "An approval that ended because a file changed", commandEnded),
            cardSurface("command-missed", "A start that did not happen", commandMissed),
            cardSurface("merge-ended", "A standing merge that no longer counts", mergeEnded),
            cardSurface("guard-ended", "The check before a tab no longer counts", guardEnded),
            cardSurface("program", "A program over the limit that still runs", program),
            cardSurface("program-ended", "A program MARVIN ended", programEnded),
            cardSurface("plan", "A short plan", planCard(plan(4))),
            cardSurface("plan-long", "A long plan, of which the list has only the start", planCard(plan(24, shortened: true))),
            cardSurface("tab", "A new tab the user asked for", F.newTabItem),
            cardSurface("tab-pulled", "A tab from the backlog with a long first message and a wider model", pulled),
            cardSurface("investigate", "An investigation the supervisor asks for", investigation),
            cardSurface("unknown", "A kind this version does not know: label, text, the act, the engine's buttons", unknown),
            cardSurface("refused-click", "The engine refused the click", mandate) { $0.itemErrors[mandate.id] = PaneNotice(kind: .error, headline: "Refused", detail: "The mandate would end in the past.") },
            cardSurface("changed-click", "The card changed before the click: nothing was done", mandate) { $0.show(changed: mandate) },
            cardSurface("reconnecting", "While the engine is away", command, enabled: false),
            SurfaceSnapshot.Surface("sup-cards-pane", "The cards where they are answered: Needs you in the Sessions pane", .populated, widths: [260, 420], height: 1500, prepare: SurfaceSnapshot.seedSessions) {
                AnyView(SessionsPane(supervisor: F.model(F.status(open: 4), items: [mandateChanged, command, grant, program])))
            },
        ]
        + page("report", .report, \.report, full: report, empty: SupervisorReport(state: "The supervisor is off.", since: F.iso(1_440), text: "x"), height: 900)
        + [P.inspector("sup-report-open", "Report — one of the kept reports open", page: .report, height: 1000) { m in
            m.report = .init(report)
            m.expandedDecisions = ["report-1"]
        }]
        + page("machine", .machine, \.machine, full: machine, empty: SupervisorMachine(now: now), height: 640)
        + [
            P.inspector("sup-machine-held", "Machine Limits — the Mac is at its limit: what waits", page: .machine, height: 700) {
                $0.machine = .init(SupervisorMachine(limits: machine.limits, now: now.merging(["freeMemoryPct": 31]) { $1 }, held: "the Mac is at its limit: 31 % of the memory is free, the limit is 40 %"))
            },
            P.inspector("sup-machine-programs", "Machine Limits — the sizes of the programs could not be read", page: .machine, height: 700) {
                $0.machine = .init(SupervisorMachine(limits: machine.limits, stopPrograms: true, now: now,
                                                     programsError: "What the tabs' programs take could not be read, so your limit holds none of them: ps did not answer"))
            },
            form("sup-machine-typed", "Machine Limits — changed, one number out of range", height: 620) { m in
                SupervisorMachineForm(model: m, machine: machine, typed: ["minFreeMemoryPct": "95", "minFreeDiskGb": "20"])
            },
        ]
        + page("reminders", .reminders, \.reminders, full: SupervisorReminders(afterMinutes: 60, quietFrom: "22:00", quietTo: "07:00"), empty: SupervisorReminders(afterMinutes: nil), height: 420)
        + page("web", .web, \.web, full: web, empty: SupervisorWeb(), height: 460)
        + [form("sup-web-typed", "Web Sites — a new site on the list, a typed one that is there already", height: 460) { m in
            SupervisorWebForm(model: m, web: web, edited: web.domains + ["reference.example.net"], typed: "https://example.org/start")
        }]
        + page("notes", .notes, \.notes, full: notes, empty: SupervisorNotes(), height: 520)
        + [
            P.sheet("sup-notes-sheet", "Change a note") { SupervisorNoteSheet(model: $0, all: notes, changing: notes.notes[1], onClose: {}) },
            P.sheet("sup-notes-sheet-problem", "Add a note — a name the engine does not take") {
                SupervisorNoteSheet(model: $0, all: notes, changing: nil, name: "release window", text: "Merges wait until Friday.", onClose: {})
            },
        ]
        + page("texts", .texts, \.templates, full: texts, empty: SupervisorTemplates(), height: 420)
        + [
            SurfaceSnapshot.Surface("sup-texts-sheet", "Approve a file — the exact text", .fixture, widths: [520]) {
                AnyView(SupervisorTextSheet(model: F.model(F.status()) { $0.templates = .init(texts) }, start: .init(path: "docs/first-message.md", name: "brief"), onClose: {}))
            },
            SurfaceSnapshot.Surface("sup-texts-sheet-first", "Approve a file — no file yet", .fixture, widths: [520]) {
                AnyView(SupervisorTextSheet(model: F.model(F.status()) { $0.templates = .init(SupervisorTemplates()) }, start: .init(), onClose: {}))
            },
            SurfaceSnapshot.Surface("sup-texts-sheet-refused", "Approve a file — the engine cannot use it", .fixture, widths: [520]) {
                AnyView(SupervisorTextSheet(model: F.model(F.status()) {
                    $0.templates = .init(SupervisorTemplates(shown: .init(path: "docs/draft.md", error: "docs/draft.md cannot be used: it is not committed")))
                }, start: .init(path: "docs/draft.md"), onClose: {}))
            },
        ]
    }
}
