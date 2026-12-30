// SurfaceSnapshotSupervisorWork — the pages behind Work: queue and places, merge, backlog, commands, notes, first messages.
// Every name is invented. `SupervisorPageFixtures.inspector` and `.sheet` make a surface.
//
//     MARVIN_PORT=39471 MARVIN_SNAPSHOT_VIEW=sup-queue,sup-backlog,sup-commands,sup-merge MARVIN_SNAPSHOT_OUT=<dir> .build/debug/MARVIN

import MARVINLogic
import SwiftUI

@MainActor enum SupervisorWorkFixtures {
    private typealias P = SupervisorPageFixtures
    private typealias F = SurfaceSupervisorFixtures

    static var surfaces: [SurfaceSnapshot.Surface] { queues + backlogs + commandPages + merges }

    // MARK: Queue

    private static func entry(_ id: String, _ title: String, _ brief: String, status: String = "queued", position: Int? = nil, after: String? = nil, more: String = "") -> String {
        #"{"id":"\#(id)","title":"\#(title)","briefHead":"\#(brief)","status":"\#(status)","position":\#(position.map(String.init) ?? "null"),"after":[\#(after.map { "\"\($0)\"" } ?? "")],"wider":[],"approvedAt":"\#(F.iso(90))","expiresAt":"\#(F.iso(-9_000))"\#(more)}"#
    }

    private static var fullQueue: SupervisorQueueView? {
        let at = F.iso(4)
        let entries = [
            entry("retry-docs", "Describe the retry settings", "Add a page on the three retry settings.\\nUse the words of the settings screen.", position: 1,
                  more: #","kind":"docs","blocked":{"code":"working","reason":"3 tabs work already, which is your limit","at":"\#(at)"}"#),
            entry("cache-tests", "Test the cache with two writers", "Write the test that shows the lost update.", position: 2, after: "retry-docs",
                  more: #","kind":"tests""#),
            entry("export-csv", "Export the usage table as CSV", "A button above the table, and the same columns.", position: 3,
                  more: #","hold":{"reason":"the plan for the table is not approved yet","at":"\#(at)"}"#),
            entry("old-logs", "Remove logs older than 30 days", "A task that runs once a day.", status: "failed", position: 4,
                  more: #","blocked":{"code":"interrupted","reason":"an earlier opening did not finish; check the tab list, then release or remove this entry","at":"\#(at)"}"#),
            entry("http-retry", "Add retry with backoff to the HTTP client", "Three attempts, then give up.", status: "opened",
                  more: #","openedAt":"\#(at)","openedSessionId":"\#(F.ids[0])""#),
        ].joined(separator: ",")
        let json = #"{"cap":6,"effectiveCap":4,"capLowered":{"from":6,"to":4,"reason":"the test machine is unreachable","at":"\#(at)"},"guard":{"command":"make disk-ok && make services-up","approvedAt":"\#(at)"},"guardLast":{"at":"\#(at)","ok":true,"exitCode":0,"timedOut":false},"entries":[\#(entries)],"places":{"limit":3,"kinds":{"tests":1,"docs":2},"working":3,"waiting":["\#(F.ids[1])","\#(F.ids[2])"],"waitingSince":[{"sessionId":"\#(F.ids[1])","since":"\#(F.iso(74))"},{"sessionId":"\#(F.ids[2])","since":"\#(F.iso(6))"}]}}"#
        return SupervisorQueueView.decode(Data(json.utf8))
    }

    private static var queues: [SurfaceSnapshot.Surface] {
        [
            P.inspector("sup-queue", "Queue — places full, two tabs in line, a lowered cap; entries that wait, are held, need the user; one opened", page: .queue, height: 1360) {
                $0.queue = fullQueue
            },
            P.inspector("sup-queue-empty", "Queue — nothing waits, no limits yet", page: .queue, height: 560) {
                $0.queue = SupervisorQueueView(cap: 4, places: SupervisorTabPlaces(working: 1))
            },
            P.inspector("sup-queue-refused", "Queue — the engine refuses a limit; the old state stays", page: .queue, height: 560) {
                $0.queue = SupervisorQueueView(cap: 4, places: SupervisorTabPlaces(limit: 3, working: 2))
                $0.queueError = "Only your own click raises a limit; open the app and try again."
            },
            P.inspector("sup-queue-old-engine", "Queue — an engine that knows open tabs only", page: .queue, height: 480) { $0.queue = SupervisorQueueView(cap: 4) },
            P.inspector("sup-queue-silent", "Queue — the first read failed", page: .queue, height: 300) { $0.queue = nil; $0.queueProblem = .silent },
            P.inspector("sup-queue-no-route", "Queue — an engine without this route", page: .queue, height: 300) { $0.queue = nil; $0.queueProblem = .tooOld },
            SurfaceSnapshot.Surface("sup-queue-kind", "Queue — a limit for a kind of work is added", .fixture, widths: [236, 396], prepare: SurfaceSnapshot.seedSessions) {
                AnyView(SupervisorQueueSection(model: F.model(F.status()) { $0.queue = SupervisorQueueView(cap: 4, places: SupervisorTabPlaces(limit: 3, working: 1)) }, addsKind: true))
            },
            P.sheet("sup-queue-guard-refused", "The check before a tab opens — refused") { _ in
                SupervisorGuardSheet(current: "make disk-ok", refusal: "The command carries something that looks like a secret.", onClose: {}, onReview: { _ in })
            },
            P.sheet("sup-queue-guard-sent", "The check before a tab opens — the card is up") { _ in
                SupervisorGuardSheet(current: "make disk-ok", raised: true, onClose: {}, onReview: { _ in })
            },
        ]
    }

    // MARK: Backlog

    private static func policy(_ stage: String) -> SupervisorJSON {
        .object(["enabled": .bool(true), "stage": .string(stage), "caps": .object(["perDay": .number(3), "workingTabs": .number(3)]),
                 "hours": .array([.object(["from": .string("21:00"), "to": .string("07:00")])]),
                 "excludeTags": .array([.string("design"), .string("risky")]), "posture": .object(["permissionStrategy": .string("gated")]),
                 "delegation": .string("observe"), "readyBy": .array([.string("owner")])])
    }

    private static var pull: SupervisorPull {
        SupervisorPull(stage: "on", policy: policy("on"), digest: "d", perDay: 3, opensInMinutes: 0, today: 2,
                       marks: [.init(slug: "sort-the-usage-table", by: "owner", at: F.iso(40)),
                               .init(slug: "name-the-timeout-in-the-error", by: "supervisor", at: F.iso(200), reason: "It says where, why and how to verify it.")],
                       waitingCode: "working", waitingReason: "3 tabs work already, which is your limit",
                       pulls: [.init(slug: "retry-only-safe-requests", sessionId: F.ids[0], stage: "open", at: F.iso(35)),
                               .init(slug: "close-the-idle-socket", sessionId: F.ids[3], stage: "merged", at: F.iso(300)),
                               .init(slug: "faster-start-of-the-tests", stage: "released", at: F.iso(1_500), why: "Its tab was closed and its work is not merged.")])
    }

    private static let openItems = [
        ("wrap-long-names", "Long file names are cut in the usage table"), ("log-the-attempt", "The log does not say which attempt failed"),
        ("empty-state", "The usage page is blank before the first day ends"),
    ].map { BacklogItem(id: $0.0, title: $0.1, body: "", status: "open", severity: "med", created: "2026-12-01") }

    private static var backlogs: [SurfaceSnapshot.Surface] {
        [
            P.inspector("sup-backlog", "Backlog — on: the count of today, why the next one waits, what is ready, what it took", page: .backlog, height: 900) { $0.pull = .init(pull) },
            P.inspector("sup-backlog-off", "Backlog — off, never set up", page: .backlog, height: 480) { $0.pull = .init(SupervisorPull()) },
            P.inspector("sup-backlog-changed", "Backlog — the policy's file was changed after the approval", page: .backlog, height: 560) {
                $0.pull = .init(SupervisorPull(error: "The file has changed since you approved it.", policy: policy("on")))
            },
            P.inspector("sup-backlog-held", "Backlog — the policy says On, the supervisor is in shadow", page: .backlog, height: 560) {
                $0.pull = .init(SupervisorPull(stage: "shadow", policy: policy("on"), perDay: 3, opensInMinutes: 95, today: 0))
            },
            P.inspector("sup-backlog-refused", "Backlog — the engine refuses, the old state stays", page: .backlog, height: 560) {
                $0.pull = .init(SupervisorPull(stage: "shadow", policy: policy("shadow"), perDay: 3, today: 1), problem: .refused("The list of started items could not be read."))
            },
            P.inspector("sup-backlog-old-engine", "Backlog — an engine without this route", page: .backlog, height: 300) { $0.pull = .init(nil, problem: .tooOld) },
            P.sheet("sup-backlog-policy-first", "Backlog — a first policy, in shadow") { m in SupervisorPullSheet(model: m, policy: SupervisorPull().proposed("shadow"), first: true, onClose: {}) },
            P.sheet("sup-backlog-policy-on", "Backlog — the user's policy, before it is turned on") { m in SupervisorPullSheet(model: m, policy: policy("on"), first: false, onClose: {}) },
            P.sheet("sup-backlog-ready", "Backlog — mark an item ready") { m in SupervisorReadySheet(model: m, items: openItems, onClose: {}, picked: "log-the-attempt") },
        ]
    }

    // MARK: Commands

    private static var commands: SupervisorCommands {
        SupervisorCommands(
            commands: [
                SupervisorCommand(id: "c-1", name: "docs", command: "make docs", limitSeconds: 600, bySupervisor: true, events: ["branch-merged"], perDay: 10,
                                  last: SupervisorCommandRun(id: "r-1", name: "docs", by: "event", at: F.iso(24), state: "ended", ok: true, exitCode: 0, seconds: 71)),
                SupervisorCommand(id: "c-2", name: "nightly-check", command: "make demo-data && make check SUITE=slow REPORT=out/nightly.txt", folder: "services/ledger",
                                  limitSeconds: 5_400, bySupervisor: false, times: [.at("21:30", days: [1, 2, 3, 4, 5])], lateOnce: true, perDay: 1,
                                  state: "changed", why: "services/ledger/Makefile has changed since you approved it.",
                                  last: SupervisorCommandRun(id: "r-0", name: "nightly-check", by: "time", at: F.iso(1_100), state: "ended", ok: false, exitCode: 2)),
                SupervisorCommand(id: "c-3", name: "clean-cache", command: "make clean-cache", limitSeconds: 60, perDay: 3, onlyYou: true),
            ],
            runs: [
                SupervisorCommandRun(id: "r-3", name: "docs", by: "user", at: SupervisorDates.iso(Date()), state: "running"),
                SupervisorCommandRun(id: "r-4", name: "docs", by: "supervisor", at: SupervisorDates.iso(Date()), state: "ended", ok: false, exitCode: 1, seconds: 12,
                                     detail: "It ended with an error.", tail: "building page 14 of 20\nerror: the heading “Retries” is there twice\nmake: *** [docs] Error 1"),
            ],
            missed: [SupervisorCommandStart(id: "d-1", name: "nightly-check", at: F.iso(1_440), cause: "Mon–Fri at 21:30", code: "changed", why: "A file it names has changed since you approved it.")],
            waiting: [SupervisorCommandStart(id: "d-2", name: "docs", at: F.iso(2), cause: "after a merge", code: "machine", why: "the Mac is at its limit: 38 % of the memory is free, the limit is 45 %")],
            suggestions: [.init(name: "lint", command: "make lint", why: "Before each merge")])
    }

    private static var draft: SupervisorCommandDraft {
        var d = SupervisorCommandDraft(commands.commands[0])
        d.addTime(.at("08:00", days: [1, 2, 3, 4, 5]))
        d.addTime(.every(minutes: 120))
        return d
    }

    private static var commandPages: [SurfaceSnapshot.Surface] {
        [
            P.inspector("sup-commands", "Commands — one that changed first; a run, a failed one, a start that waits, one that was missed, a suggestion", page: .commands, height: 1020) {
                $0.commands = .init(commands)
            },
            P.inspector("sup-commands-empty", "Commands — none approved", page: .commands, height: 360) { $0.commands = .init(SupervisorCommands()) },
            P.inspector("sup-commands-refused", "Commands — the engine refuses, the old list stays", page: .commands, height: 560) {
                $0.commands = .init(SupervisorCommands(commands: [commands.commands[2]]), problem: .refused("The record of the commands could not be read."))
            },
            P.inspector("sup-commands-old-engine", "Commands — an engine without this route", page: .commands, height: 300) { $0.commands = .init(nil, problem: .tooOld) },
            SurfaceSnapshot.Surface("sup-commands-open", "A command with every term, and a run with its output", .fixture, widths: [236, 396]) {
                AnyView(VStack(alignment: .leading, spacing: MarvinSpace.l) {
                    SupervisorCommandRow(command: commands.commands[0], blocked: nil, run: {}, change: {}, withdraw: {}, open: true)
                    SupervisorCommandRunRow(run: commands.runs[1], open: true)
                })
            },
            P.sheet("sup-commands-sheet", "New command — empty") { m in SupervisorCommandSheet(model: m, all: commands, draft: SupervisorCommandDraft(), onClose: {}) },
            P.sheet("sup-commands-sheet-full", "A command with times and events, which takes another's place") { m in SupervisorCommandSheet(model: m, all: commands, draft: draft, onClose: {}) },
            P.sheet("sup-commands-sheet-sent", "New command — the card is up") { m in SupervisorCommandSheet(model: m, all: commands, draft: draft, raised: true, onClose: {}) },
        ]
    }

    // MARK: Merge

    private static func branch(_ name: String, _ status: String, _ code: String, _ reason: String, target: String? = "integration", exit: Int? = nil,
                               commit: String? = nil, report: String? = nil, tab: String? = nil) -> SupervisorMergeView.Branch {
        .init(branch: "marvin/tab/\(name)", status: status, code: code, reason: reason, at: F.iso(10), prediction: "clean", gateExit: exit, commit: commit,
              report: report, reported: report == nil ? nil : "sent", tab: tab, target: target)
    }

    private static let holds = [SupervisorMergeHold(pathGlob: "scripts/release/**", window: .init(from: "21:00", to: "07:00"))]

    private static func authorisation(_ target: String) -> SupervisorMergeView.Authorisation {
        .init(target: target, gate: "make test-all", timeoutSeconds: 5_400, holds: holds, approvedAt: F.iso(1_000), expiresAt: P.iso(ahead: 5 * 1_440),
              timeZone: "Europe/Paris", expired: false)
    }

    private static func integration() -> SupervisorMergeTarget {
        SupervisorMergeTarget(target: "integration", gate: "make test-all", timeoutSeconds: 5_400, holds: holds, timeZone: "Europe/Paris", expiresAt: P.iso(ahead: 5 * 1_440),
                              group: 4, culprit: "make who-broke-it", carries: ["release/2.4"],
                              scripts: [.init(path: "tools/fix-changelog.sh", files: ["CHANGELOG.md"]),
                                        .init(path: "tools/fix-lock.sh", files: ["package-lock.json"], stopped: "it changed package.json, which it does not list")])
    }

    private static var fullMerge: SupervisorMergeView {
        SupervisorMergeView(
            authorisation: authorisation("integration"),
            holds: hold,
            branches: [
                branch("retry-backoff", "waiting", "checkout-busy", "Tested and ready; integration has changes that are not committed.", exit: 0),
                branch("usage-csv", "held", "supervisor-hold", "The supervisor holds it."),
                branch("lock-refresh", "waiting", "conflict-script", "the conflict script tools/fix-lock.sh was put aside: it changed package.json, which it does not list"),
                branch("cache-two-writers", "failed", "gate-failed", "The test failed twice with this branch alone.", exit: 2,
                       report: "cache: two writers\n  expected 2 rows, got 1\n1 of 412 tests failed"),
                branch("idle-socket", "merged", "merged", "Merged.", exit: 0, commit: "4be19c02aa71", tab: "no tab to close"),
                branch("error-names-timeout", "merged", "merged", "Merged.", exit: 0, commit: "91f0c1d5be02"),
                branch("fix-start-order", "waiting", "target-red", "release/2.4 fails its own test without this branch.", target: "release/2.4"),
            ],
            targets: [integration(),
                      SupervisorMergeTarget(target: "release/2.4", gate: "make test-release", timeoutSeconds: 1_800, expiresAt: P.iso(ahead: 2 * 1_440),
                                            red: .init(commit: "c0ffee1", reason: "3 of 80 tests failed on the branch as it stands.", report: "start order\n  the ledger starts before its store", at: F.iso(20)))],
            priority: ["marvin/tab/fix-start-order"], knowsTargets: true)
    }

    private static var hold: [SupervisorMergeView.BranchHold] {
        let json = #"[{"branch":"marvin/tab/usage-csv","reason":"the export page changes in another tab","at":"\#(F.iso(12))","by":"supervisor"}]"#
        return (try? JSONDecoder().decode([SupervisorMergeView.BranchHold].self, from: Data(json.utf8))) ?? []
    }

    private static var card: SupervisorInboxItem? {
        let json = ##"{"kind":"merge","proposal":{"target":"integration","gate":"make test-all","timeoutMs":5400000,"holds":[],"validForHours":168,"timeZone":"Europe/Paris","group":4,"culprit":"make who-broke-it","carries":["release/2.4"],"scripts":[{"path":"tools/fix-changelog.sh","files":["CHANGELOG.md"],"digest":"d","text":"#!/bin/sh\nsort -u CHANGELOG.md -o CHANGELOG.md"}]},"replaces":null}"##
        guard let c = try? JSONDecoder().decode(SupervisorQueueCard.self, from: Data(json.utf8)) else { return nil }
        return SupervisorInboxItem(id: "m", createdAt: F.iso(2), sessionId: nil, kind: "queue", escalatedBecause: .init(code: "human-only", label: "Merging is yours"),
                                   actions: [.init(id: "approve", label: "Start Merging", role: "consent"), .init(id: "dismiss", label: "Dismiss", role: "dismiss")], queue: c)
    }

    private static var merges: [SurfaceSnapshot.Surface] {
        [
            P.inspector("sup-merge-page", "Merge — two targets, one fails its own test; branches that wait, are held, failed, merged", page: .merge, height: 1180) { $0.merge = fullMerge },
            P.inspector("sup-merge-one", "Merge — an engine that knows one target", page: .merge, height: 760) {
                $0.merge = SupervisorMergeView(authorisation: authorisation("integration"),
                                               branches: [branch("usage-csv", "waiting", "machine", "the Mac is at its limit: 38 % of the memory is free, the limit is 45 %", target: nil),
                                                          branch("docs-search", "waiting", "moon-rose", "a reason of a newer engine, in its own words", target: nil),
                                                          branch("idle-socket", "merged", "merged", "Merged.", target: nil, exit: 0, commit: "4be19c02aa71")],
                                               targets: [SupervisorMergeTarget(target: "integration", gate: "make test-all", timeoutSeconds: 5_400, holds: holds,
                                                                               timeZone: "Europe/Paris", expiresAt: P.iso(ahead: 5 * 1_440))])
            },
            P.inspector("sup-merge-unapproved", "Merge — an approval that no longer counts", page: .merge, height: 520) {
                $0.merge = SupervisorMergeView(authorisation: authorisation("integration"),
                                               targets: [SupervisorMergeTarget(target: "integration", gate: "make test-all", timeoutSeconds: 5_400, holds: holds, timeZone: "Europe/Paris",
                                                                               expiresAt: P.iso(ahead: 5 * 1_440), refused: "the card you approved says something else")], knowsTargets: true)
            },
            P.inspector("sup-merge-empty", "Merge — off", page: .merge, height: 360) { $0.merge = SupervisorMergeView(knowsTargets: true) },
            P.inspector("sup-merge-silent", "Merge — the first read failed", page: .merge, height: 300) { $0.merge = nil; $0.mergeProblem = .silent },
            P.inspector("sup-merge-no-route", "Merge — an engine without this route", page: .merge, height: 300) { $0.merge = nil; $0.mergeProblem = .tooOld },
            P.inspector("sup-merge-refused", "Merge — the engine refuses; the old state stays", page: .merge, height: 640) {
                $0.merge = SupervisorMergeView(authorisation: authorisation("integration"), targets: [integration()], knowsTargets: true)
                $0.mergeError = "No hold on “marvin/tab/usage-csv”."
            },
            SurfaceSnapshot.Surface("sup-merge-card", "The card of a target with every option — the script's own text is on it", .fixture, widths: [236, 396]) {
                guard let item = card, let queue = item.queue else { return nil }
                return AnyView(SupervisorMergeCardView(model: F.model(F.status()), item: item, card: queue, enabled: true))
            },
            P.sheet("sup-merge-change", "Change a target — every option it has") { _ in
                SupervisorMergeSheet(replacing: true, changing: integration(), knowsTargets: true, onClose: {}, onReview: { _ in })
            },
            P.sheet("sup-merge-sent", "Merge — the card is up") { _ in SupervisorMergeSheet(replacing: false, raised: true, onClose: {}, onReview: { _ in }) },
        ]
    }
}
