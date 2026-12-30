// SurfaceSnapshotSupervisorPages — the supervisor's stop, Today and Rights, as
// the inspector shows them, and the two sheets that ask for a right
// (docs/design/supervisor-screens.md). Every name and act is invented.
//
//     MARVIN_PORT=39467 MARVIN_SNAPSHOT_VIEW=sup-today,sup-rights MARVIN_SNAPSHOT_OUT=<dir> .build/debug/MARVIN
//
// The pages of Work and of Settings have fixtures of their own:
// SurfaceSnapshotSupervisorWork.swift and SurfaceSnapshotSupervisorCare.swift.

import MARVINLogic
import SwiftUI

@MainActor enum SupervisorPageFixtures {
    private typealias F = SurfaceSupervisorFixtures

    /// 260 is the narrowest the right column gets, 420 a wide one.
    static let widths: [CGFloat] = [260, 320, 420]

    /// One part or page of the inspector, alone, with the fixture data in the model.
    static func inspector(_ id: String, _ title: String, segment: SupervisorInspectorSegment = .work, page: SupervisorPage? = nil,
                          height: CGFloat = 760, status: SupervisorStatus? = nil, configure: @escaping (SupervisorModel) -> Void = { _ in }) -> SurfaceSnapshot.Surface {
        SurfaceSnapshot.Surface(id, title, .populated, widths: widths, height: height, prepare: SurfaceSnapshot.seedSessions) {
            AnyView(SupervisorInspector(model: F.model(status ?? F.status(open: 2)) { m in
                m.workspaceOpen = true
                m.inspectorSegment = page?.segment ?? segment
                m.openPage = page
                fill(m)
                configure(m)
            }, showsStateLine: false))
        }
    }

    /// What a project that uses the supervisor every day looks like.
    static func fill(_ m: SupervisorModel) {
        m.mandates = .init(rights)
        m.grants = .init(SupervisorGrants(grants: [
            SupervisorGrant(id: "g-1", sessionId: F.ids[1], act: SupervisorAct(summary: "cd /work/atlas && make demo-data", toolName: "Bash",
                                                                               input: .object(["command": .string("cd /work/atlas && make demo-data")])),
                            expiresAt: iso(ahead: 180), tabTitle: "Draft the quickstart section"),
        ]))
        m.decided = .init(decided)
        m.queue = SupervisorQueueView(cap: 4, effectiveCap: 4)
        m.merge = SupervisorMergeView()
    }

    static func iso(ahead minutes: Double) -> String { F.iso(-minutes) }

    static let what = [
        "questions": "It answers a tab's question from the plan, the files or what you said before.",
        "plans": "It approves a tab's plan when the plan stays inside what you asked for.",
        "confirms": "It answers ordinary permission cards: plain commands and edits inside the tab's own folder.",
        "accept": "It accepts finished work after it has read the change and the tests have passed.",
        "close": "It closes a tab whose branch is merged and clean.",
        "open": "It opens tabs, and puts briefs in the queue.",
    ]

    private static func category(_ id: String, would: Int = 0, paired: Int = 0, agreed: Int = 0) -> SupervisorMandateCategory {
        SupervisorMandateCategory(id: id, what: what[id] ?? "", needs: id == "confirms" ? "answer-confirms" : "answer-questions",
                                  would: would, paired: paired, agreed: agreed)
    }

    static var rights: SupervisorMandates {
        SupervisorMandates(
            mandates: [
                SupervisorMandate(id: "m-1", category: "questions", on: true, perDay: 12, expiresAt: iso(ahead: 30 * 1440)),
                SupervisorMandate(id: "m-2", category: "confirms", on: false, perDay: 40, expiresAt: iso(ahead: 21 * 1440)),
                SupervisorMandate(id: "m-3", category: "close", on: true, tabs: "opened", perDay: 10, expiresAt: iso(ahead: 9 * 1440), state: "refused",
                                  why: "it is wider than what you last approved"),
                SupervisorMandate(id: "m-4", category: "confirms", on: true, tabs: "all", perDay: 60, expiresAt: iso(ahead: 5 * 1440), program: "night watch"),
            ],
            categories: [category("questions", would: 31, paired: 28, agreed: 27), category("plans"), category("confirms", would: 34, paired: 26, agreed: 25),
                         category("accept"), category("close"), category("open")],
            forPrograms: ["confirms", "migrations"])
    }

    /// A tab that was closed since: only the engine knows its title.
    private static let gone = "7d1e5a90-0000-4000-8000-0000000000aa"
    static let actIds = (1...4).map { "0b7c2f8e-0000-4000-8000-00000000000\($0)" }

    static var decided: [SupervisorDecision] {
        [
            SupervisorDecision(id: actIds[0], at: F.iso(12), sessionId: F.ids[0], verb: "confirm", label: "Ordinary permission cards", mandateId: "m-2",
                               reason: "The plan's step [3] runs the retry tests, and the command stays in the tab's folder.",
                               grounds: ["Step [3]: run the retry tests"],
                               act: SupervisorAct(summary: "cd /work/atlas-retry && npm test -- retry", toolName: "Bash",
                                                  input: .object(["command": .string("cd /work/atlas-retry && npm test -- retry")])),
                               undo: .impossible("The tab has run it already.")),
            SupervisorDecision(id: actIds[1], at: F.iso(38), sessionId: gone, tabTitle: "Import the old fixtures", verb: "close_session", label: "Merged tabs", mandateId: "m-3",
                               reason: "Its branch is merged and nothing is left in the folder.",
                               act: SupervisorAct(summary: "Close tab \(gone) and keep its branch", toolName: "close_session",
                                                  input: .object(["marvinSessionId": .string(gone), "worktree": .string("keep")])),
                               undo: .possible("opens the tab again, with its conversation")),
            SupervisorDecision(id: actIds[2], at: F.iso(64), by: "external (night watch)", sessionId: F.ids[1], verb: "confirm", label: "Ordinary permission cards", mandateId: "m-4",
                               act: SupervisorAct(summary: "git status --short", toolName: "Bash", input: .object(["command": .string("git status --short")])),
                               undo: .impossible("The tab has run it already.")),
            SupervisorDecision(id: actIds[3], at: F.iso(1_520), sessionId: F.ids[2], verb: "answer", label: "Tab questions", mandateId: "m-1",
                               reason: "You chose the same store two days ago.", act: SupervisorAct(summary: "Answer: Which store? → In-memory", toolName: "answer",
                                                                                              input: .object(["answers": .object(["Which store?": .array([.string("In-memory")])])])), outcome: "failed",
                               undo: .impossible("It did not happen.")),
        ]
    }

    static var audit: SupervisorAudit {
        SupervisorAudit(findings: [
            .init(title: "Closed a tab with a note still open", severity: "medium", claim: "The backlog item it followed is still open.",
                  evidence: "its line of the log", suggest: "Open the tab again, or close the item.", ledgerIds: [actIds[1]]),
            .init(title: "Two answers to the same question", severity: "low", claim: "The second one said the opposite.", evidence: "two lines of 28 December"),
        ], costUsd: 0.18, at: F.iso(26))
    }

    static let stopped = SupervisorStop(at: SurfaceSupervisorFixtures.iso(3), by: "user", ended: ["wake", "merge"], ending: ["merge"])

    static var surfaces: [SurfaceSnapshot.Surface] {
        [
            inspector("sup-today", "Today — decided for you: one act open with its reason and raw act, one that can be undone, an external one, yesterday", segment: .today) { m in
                m.expandedDecisions = [actIds[0], actIds[1]]
            },
            inspector("sup-today-checked", "Today — after the check: a finding beside its act, one about none of them", segment: .today) { $0.audit = audit },
            inspector("sup-today-empty", "Today — nothing decided yet", segment: .today, height: 420) { $0.decided = .init([]) },
            inspector("sup-today-refused", "Today — the engine refuses, the old list stays; too few words are not hidden", segment: .today, height: 420) { m in
                m.decided = .init([decided[3]], problem: .refused("The log could not be read: line 214 is damaged."))
            },
            inspector("sup-today-old-engine", "Today — an engine without this route", segment: .today, height: 420) { $0.decided = .init(nil, problem: .tooOld) },
            inspector("sup-rights", "Rights — mandates on, in shadow and proven, one that no longer counts; allowed once; another program; its switches; new tabs",
                      segment: .rights, height: 1500),
            inspector("sup-rights-first", "Rights — no mandate yet: one suggestion", segment: .rights, height: 1000) { m in
                m.mandates = .init(SupervisorMandates(categories: rights.categories, forPrograms: ["confirms"]))
                m.grants = .init(SupervisorGrants())
            },
            inspector("sup-rights-loading", "Rights — the first read", segment: .rights, height: 700) { $0.mandates = .init(); $0.grants = .init() },
            inspector("sup-rights-silent", "Rights — the engine did not answer", segment: .rights, height: 700) { $0.mandates = .init(nil, problem: .silent); $0.grants = .init() },
            inspector("sup-work", "Work — the tabs and the rows of its pages", height: 760),
            inspector("sup-log-page", "The Log page — verbs in words, what became of each", page: .log),
            sheet("sup-mandate-sheet", "Give a mandate — a first one, in shadow") { m in
                SupervisorMandateSheet(model: m, view: SupervisorMandates(categories: rights.categories),
                                       draft: SupervisorMandateDraft(category: "questions", view: rights), changing: nil, onClose: {})
            },
            sheet("sup-mandate-sheet-narrow", "Change a mandate — fewer a day: Narrow Now") { m in
                var d = SupervisorMandateDraft(rights.mandates[0])
                d.perDay = 5
                return SupervisorMandateSheet(model: m, view: rights, draft: d, changing: rights.mandates[0], onClose: {})
            },
            sheet("sup-mandate-sheet-program", "Let another program decide") { m in
                var d = SupervisorMandateDraft(category: "confirms", view: rights)
                d.on = true
                d.tabs = "all"
                d.program = "night watch"
                return SupervisorMandateSheet(model: m, view: rights, draft: d, changing: nil, forProgram: true, onClose: {})
            },
            sheet("sup-mandate-sheet-sent", "The card is up") { m in
                SupervisorMandateSheet(model: m, view: rights, draft: SupervisorMandateDraft(category: "questions", view: rights), changing: nil, raised: true, onClose: {})
            },
            sheet("sup-grant-sheet", "Allow one command once — the exact command with the folder it starts in") { m in
                SupervisorGrantSheet(model: m, tabs: [.init(id: "t-1", title: "Add retry with backoff to the HTTP client", folder: "/work/atlas/retry")],
                                     maxHours: 24, command: "make demo-data", onClose: {})
            },
        ] + ["shadow", "off"].map { mode in
            // The stop holds with the supervisor off too. Without the orb, as the app starts: a picture cannot show it.
            SurfaceSnapshot.Surface("sup-stopped-\(mode)", "Everything stopped, supervisor \(mode == "off" ? "off" : "in shadow"): the panel under the header, the pane line",
                                     .populated, widths: [960, 1440], height: 820, prepare: SurfaceSnapshot.seedSessions) {
                AnyView(SupervisorWorkspaceComposite(model: F.workspaceModel(F.status(mode: mode, stop: stopped), items: [], conversation: mode != "off"), brainShown: false))
            }
        } + [
            SurfaceSnapshot.Surface("sup-stopped-pane", "Sessions pane while everything is stopped", .populated, widths: widths, height: 300,
                                     prepare: SurfaceSnapshot.seedSessions) {
                AnyView(SessionsPane(supervisor: F.model(F.status(stop: stopped))))
            },
        ]
    }

    static func sheet(_ id: String, _ title: String, _ make: @escaping (SupervisorModel) -> some View) -> SurfaceSnapshot.Surface {
        SurfaceSnapshot.Surface(id, title, .fixture, widths: [460]) { AnyView(make(F.model(F.status()))) }
    }
}
