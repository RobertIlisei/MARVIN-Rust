// SupervisorLabels — every code of the engine in plain words, in one table.
//
// A code never reaches the user. The engine sends its reasons in words nearly
// everywhere, and those are shown as they come; these labels are the short name
// beside them. An engine a version ahead sends codes this table does not have:
// then its own reason stands alone, and `readable` is the last resort for a code
// without one. A test reads the codes from the engine's source, so that a new
// one without words here fails.
// The tables follow the engine's source (rust/supervisor, rust/followups);
// docs/design/supervisor-screens.md explains the choice of words.

import Foundation

public enum SupervisorLabels {
    /// "merge.new-thing" → "Merge: new thing"; "wakeNow" → "Wake now".
    public static func readable(_ code: String) -> String {
        func words(_ s: Substring) -> String {
            var out = ""
            for ch in s {
                if ch == "-" || ch == "_" { out += " " }
                else if ch.isUppercase, let last = out.last, last.isLowercase { out += " " + ch.lowercased() }
                else { out.append(ch) }
            }
            return out.trimmingCharacters(in: .whitespaces)
        }
        let parts = code.split(separator: ".").map(words).filter { !$0.isEmpty }
        guard let first = parts.first else { return "Unknown" }
        let head = first.prefix(1).uppercased() + first.dropFirst()
        return parts.count == 1 ? head : "\(head): \(parts.dropFirst().joined(separator: ", "))"
    }

    // MARK: Who

    /// Who did something, inside a sentence: "you", "the supervisor", "another program".
    public static func person(_ by: String?) -> String {
        switch by ?? "" {
        case "user", "owner", "": return "you"
        case "supervisor": return "the supervisor"
        case "runtime": return "MARVIN"
        case "external": return "another program"
        default:
            // "external (name)": what the program calls itself.
            if let by, by.hasPrefix("external ("), by.hasSuffix(")") { return "another program (\(by.dropFirst(10).dropLast()))" }
            return by ?? "you"
        }
    }

    // MARK: Why it woke

    public static let wakes: [String: String] = [
        "question": "A tab asked a question", "confirm": "A tab waits for a permission",
        "attention": "A tab waits for an answer", "scope-met": "A tab says it is done",
        "turn-ended": "A turn ended", "message": "You wrote to it",
        "silent": "A tab went quiet with unsaved work", "unqueued": "Finished work is in no merge",
        "merge-failed": "A merge failed", "job-ended": "A background job ended",
        "command-ended": "A command ended", "question-lost": "A restart ended a tab's question", "limit-over": "A limit on its acts is over",
        "idle": "A tab stopped before its plan was finished",
    ]
    public static func wake(_ code: String) -> String { wakes[code] ?? readable(code) }
    /// All of them in one sentence, in the order they came; nil when none is known.
    public static func wakes(_ codes: [String]) -> String? {
        guard let first = codes.first else { return nil }
        return ([wake(first)] + codes.dropFirst().map { wake($0).lowercasedStart }).joined(separator: ", ")
    }

    // MARK: What the log says

    /// What the supervisor does through its verbs. Named as things, not as
    /// deeds: the same line may say that it was proposed or refused.
    public static let verbs: [String: String] = [
        "answer": "Answer to a tab", "confirm": "Answer to a permission card", "send": "Message to a tab",
        "cancel": "Stop of a turn", "set_posture": "Change of a tab's settings", "approve_plan": "Approval of a plan",
        "review_scope": "Check of finished work", "close_session": "Closing a tab", "new_session": "New tab",
        "investigate": "Investigation", "propose_queue": "Suggested queue",
        "propose_guard": "Suggested check before a tab opens", "lower_cap": "Lower limit of open tabs",
        "restore_cap": "Former limit of open tabs", "hold_queue_entry": "Hold on a queue entry",
        "hold_merge": "Hold on a merge", "release_merge": "End of a merge hold", "mark_ready": "Backlog item marked ready",
        "resolve_item": "Closing a backlog item", "run_command": "Run of a command", "look_up": "Look-up on the web",
        "notes": "Its notes", "mandate": "Request for a mandate", "reply": "Answer to you",
        "sessions": "Look at the tabs", "read": "Reading a tab", "worktrees": "Look at the worktrees",
        "post_notice": "Project notice", "follow": "Following a tab", "unfollow": "End of following a tab",
    ]

    /// What happened: the user's and MARVIN's own lines.
    public static let events: [String: String] = [
        "start": "Started", "end": "Finished", "stop": "Turned off", "disable": "Turned off", "pause": "Paused",
        "kill": "Stopped mid-work", "resume": "Resumed", "wakeNow": "Woken by you", "auto-pause": "Paused itself",
        "stop-all": "Everything stopped", "release": "Stop released", "cap": "Daily cap changed",
        "autonomy": "What it does on its own changed", "mode": "Mode changed", "delegate": "Level of a tab changed",
        "new-tabs": "Level of new tabs changed", "charter": "Charter changed", "personality": "Personality changed",
        "boot": "MARVIN started", "reveal": "Proposal shown to you", "rotate": "Started a fresh conversation",
        "message": "You wrote to it", "left-to-you": "Told you what is left to you", "look": "Looked for work", "unanswered": "Did not answer you",
        "propose-close": "Suggested closing a tab", "follow.stop": "You ended following a tab",
        "notes.write": "You changed a note", "notes.delete": "You deleted a note",
        "place-limit": "Limit of working tabs changed", "queue.cap": "Limit of open tabs changed", "templates": "First-message texts changed",
        "web": "Web sites changed", "machine.program": "A program takes too much memory",
        "start.continued": "Interrupted start continued", "start.abandoned": "Interrupted start given up",
        "mandate.given": "Mandate given", "mandate.narrowed": "Mandate narrowed", "mandate.withdrawn": "Mandate withdrawn",
        "mandate.refused": "Mandate no longer counts", "grant.given": "Allowed once", "grant.withdrawn": "Allow-once withdrawn",
        "decided.undone": "Decision undone",
        "command.given": "Command approved", "command.withdrawn": "Command withdrawn", "command.refused": "Command refused",
        "queue.opened": "Queue: tab opened", "queue.refused": "Queue: not opened", "queue.expired": "Queue: approval ended",
        "queue.error": "Queue: error", "queue.guard": "Queue: check ran", "queue.scope": "Queue: waits for finished work",
        "pull.policy": "Backlog policy changed", "pull.ready": "Backlog item marked ready",
        "pull.unready": "Backlog item marked not ready", "pull.proposed": "Backlog tab suggested",
        "pull.opened": "Backlog tab opened", "pull.refused": "Backlog tab not opened",
        "pull.released": "Backlog item free again", "pull.merged": "Backlog work merged",
        "merge.merged": "Merged", "merge.expired": "Merge permission ended", "merge.revoked": "Merge permission taken back", "merge.refused": "Merge refused",
        "merge.stopped": "Merge stopped", "merge.error": "Merge error", "merge.cleanup": "Merge cleaned up",
        "merge.held": "Merge on hold", "merge.skipped": "Merge skipped", "merge.predicted": "Merge checked",
        "merge.waiting": "Merge waits", "merge.failed": "Merge failed", "merge.gate": "Merge test ran",
        "merge.retry": "Merge tried again", "merge.culprit": "Search for the branch at fault",
        "merge.script": "Conflict script ran", "merge.script-failed": "Conflict script failed",
        "merge.script-refused": "Conflict script refused", "merge.target-red": "Merge target fails its test",
        "merge.unsteady": "Merge test is unsteady",
    ]

    /// One line of the log. A wake starts and ends under the same two words as
    /// the supervisor itself, so the kind of the line decides.
    public static func verb(_ code: String, actor: String = "supervisor", kind: String? = nil) -> String {
        if kind == "wake" {
            if code == "start" { return "Woke up" }
            if code == "end" { return "Went back to sleep" }
        }
        if code.isEmpty { return "Record" }
        if code.hasPrefix("inbox.") { return "Your click on a card" }
        let own = actor == "supervisor"
        return (own ? verbs[code] ?? events[code] : events[code] ?? verbs[code]) ?? readable(code)
    }

    /// What became of a line, or nil when it simply happened.
    public static func decision(_ code: String?) -> String? {
        switch code {
        case nil, "", "act": return nil
        case "propose": return "Proposed"
        case "escalate": return "Asked you"
        case "refuse": return "Refused"
        case "drop": return "Left out"
        case .some(let other): return readable(other)
        }
    }

    // MARK: Cards

    public static let cards: [String: String] = [
        "mandate": "Give a mandate?", "mandate-refused": "A mandate no longer counts", "grant": "Allow this once?",
        "command": "Approve this command?",
        "program": "A program takes too much memory", "entries": "Approve this queue?",
        "merge-refused": "A standing merge no longer counts", "guard-refused": "The check before a tab no longer counts",
        "guard": "Approve this check?", "hold": "A queue entry is on hold", "merge": "Approve this standing merge?",
        "new-tab": "Open a tab?", "guardrail": "The supervisor paused itself",
    ]
    /// The title of a card, from its `queue.kind` or else the item's own kind; nil leaves the engine's title,
    /// which is also how a kind of a newer engine is told.
    /// Two kinds mean more than one thing: `act` and `text`, what the card carries, say which.
    public static func card(kind: String, queueKind: String? = nil, act: String? = nil, text: [String] = []) -> String? {
        switch (queueKind, kind) {
        // An approval that ended, or one start that did not happen.
        case ("command-refused"?, _): return text.first?.contains("no longer counts") == true ? "A command no longer counts" : "A command did not start"
        case (let queueKind?, _): return cards[queueKind]
        case (nil, "scope"): return act == "approve_plan" ? "Approve this plan?" : act == "close_session" ? "Close this tab?" : nil
        case (nil, _): return cards[kind]
        }
    }

    // MARK: Why not

    public static let refusals: [String: String] = [
        // The user's own.
        "human-only": "Yours to decide", "user-only": "Yours to decide", "owner-only": "Yours to decide",
        "not-yours": "Not its own", "raise-refused": "Yours to raise", "posture-widen": "Yours to widen",
        "metered-ci": "Costs CI minutes", "external-mcp": "Another service", "containment": "Outside the tab's folder",
        "boundary-path": "A protected file", "integration": "Merging is yours", "discard": "Throws work away",
        // Off, stopped, paused.
        "hours": "Outside its hours", "window": "Outside its hours", "held": "Held by the supervisor", "stopped": "Tab is stopped",
        "closed": "Tab is closed", "in-flight": "Being done now",
        "emergency-stop": "Stopped", "off": "Supervisor off", "paused": "Paused", "supervisor": "Supervisor off or paused",
        "expired": "Ended", "withdrawn": "Withdrawn", "authorisation-ended": "Permission ended", "interrupted": "Interrupted",
        "cut-off": "Cut off", "engine": "MARVIN was not running", "message-hold": "Waits for your message", "copied-passage": "Told what it copied",
        // Limits.
        "refusals": "Refused too often", "chain": "Too many in a row", "ttl": "Time not valid",
        "cap": "Limit of open tabs", "working": "Limit of working tabs", "limit": "Limit reached", "per-day": "Daily limit",
        "budget": "Daily cap reached", "rate-limit": "Too often", "nudge-cap": "Enough reminders", "chain-cap": "Too many in a row",
        "chain-cap-delegation": "Too many in a row", "chain-cap-repeat": "Too many in a row", "message-retry-cap": "Tried too often",
        "follow-cap": "Follows enough tabs", "machine": "Mac at its limit", "host": "Mac is busy", "disk": "Disk is low",
        "time-limit": "Took too long", "too-long": "Too long", "busy": "Busy", "running": "Runs already", "one-open": "One is open already",
        // Tabs.
        "open-tab": "Its tab is open", "posture": "Tab settings not valid", "tree": "Not a folder of its own", "follow": "Following a tab",
        "first-message-dropped": "First message did not arrive", "first-message-stopped": "First message stopped",
        "widening": "Would widen something",
        "delegation": "Tab is not watched", "delegation-observe": "May only watch this tab", "new-tab-default": "New tabs are yours",
        "no-tab": "No such tab", "no-session": "No such tab", "not-a-tab": "Not a tab's branch", "turn-live": "Tab is working",
        "human-turn": "You are in this tab", "mid-write": "Tab is writing", "no-live-turn": "Tab is not working",
        "no-pending": "Nothing is asked", "is-question": "A question, not a permission", "shared-busy": "Shared folder in use",
        "shared-tree": "Shared folder", "session-worktree": "A tab's own folder", "waiting-on-own": "Waits for its own work",
        "supervisor-session": "The supervisor itself", "no-worktree": "No folder of its own", "worktree-missing": "Folder is gone",
        "worktree-failed": "Folder could not be made", "no-mark": "Not marked", "scope-met-idle": "Done and quiet",
        // Its reasons and facts.
        "grounded": "It has a source", "ungrounded": "No source", "reason": "No reason given", "secret": "Looks like a secret",
        "heuristic": "Yours to decide", "only-the-user": "Yours to start", "ready-by": "Yours to mark", "waits": "Waits already",
        "unchanged": "Nothing would change", "allowed": "Allowed", "seen": "Seen", "web": "Look-up on the web",
        "unresolvable-citation": "Its source was not found", "weak-grounds-only": "Not enough to go on", "facts-contradict": "The facts say otherwise",
        "repeated-failures": "Failed again", "duplicate-queued": "Queued already", "give-back": "Handed back to you",
        "mandate-back": "Handed back to you", "mandate-refused": "Mandate no longer counts", "request-used": "Used already",
        "no-request": "You did not ask for it", "no-conversation": "No conversation", "no-sources": "No web sites allowed",
        "web-helper": "Web helper failed", "note-refused": "Note not kept", "no-follow": "Not followed", "follow-updated": "Following changed",
        // Plans and finished work.
        "no-plan": "No plan waits", "scope": "Waits for finished work", "scope-met": "Done", "scope-not-met": "Not finished",
        "no-scope-met": "Not finished", "unfinished": "Not finished", "ready": "Ready", "unready": "Not ready",
        "not-reviewed": "Review is missing",
        "not-ready": "Not marked ready", "no-slugs": "No backlog item named", "one-slug": "One backlog item at a time",
        // Queue and backlog.
        "after": "Waits for another entry", "proposal": "Suggestion not valid", "template": "First-message text not usable",
        "io": "Could not be saved", "pulls": "Could not be saved", "named": "Branch was named", "not-named": "No branch was named",
        "guard": "Check said no", "approved-queue": "Queue you approved", "no-entry": "No such entry", "no-hold": "No such hold",
        "not-lowered": "Limit was not lowered", "cap-lowered": "Limit lowered", "cap-restored": "Limit restored", "lock-held": "Another MARVIN has it",
        "opener-error": "Could not open", "first-message-refused": "First message refused", "meta-failed": "Could not be saved",
        "start-unrecorded": "Could not be saved", "pull-policy": "Backlog policy says no", "not-held": "Policy is not approved",
        "policy": "Backlog policy cannot be used", "templates": "First message could not be made",
        "claim": "Item could not be taken", "store": "Backlog could not be saved",
        "evidence": "Changed since", "text": "First-message text changed", "words": "Names something of yours", "no-item": "No such item",
        "not-pulled": "Not from the backlog", "none": "Nothing is ready",
        // Merge.
        "dirty": "Uncommitted changes", "empty": "Nothing in it", "safe-sweep": "Folders cleaned up",
        "no-base": "No base branch", "no-target": "No target", "target-missing": "Target is gone", "target-moved": "Target moved",
        "target-moving": "Target is moving", "target-red": "Target fails its test", "is-target": "Is the target", "branch-gone": "Branch is gone",
        "gate-failed": "Test failed", "gate-timeout": "Test took too long", "gate-aborted": "Test stopped", "gate-ok": "Test passed",
        "gate-unsteady": "Test is unsteady", "merge-failed": "Merge failed", "merged": "Merged", "conflict": "Conflict",
        "conflict-script": "Conflict script put aside", "script-failed": "Script failed", "script-overreach": "Script changed too much",
        "script-settled": "Script solved it", "checkout-busy": "Your files are in the way", "scratch-failed": "Copy could not be made",
        "scratch-leftover": "Old copy left over", "supervisor-hold": "Held by the supervisor", "pass-error": "Error",
        "predict-unknown": "Could not be checked", "git-failed": "Git failed",
        // Commands.
        "not-approved": "Not approved", "revoked": "You took it back", "git": "Git did not say how it stands", "changed": "Changed since you approved it", "late": "Too late", "ledger": "The log could not be read", "not-started": "Did not start",
        "ended": "Ended", "perform-failed": "Did not work", "failed": "Did not work", "unavailable": "Not possible now", "sources": "The web sites could not be read",
        // Who or what it was under.
        "grant": "Allowed once by you", "mandate": "Under a mandate", "program": "Another program", "command": "A command",
        "shadow": "In shadow", "note": "Its own note", "user": "You", "user-message": "You wrote", "follow-stop": "You ended it", "left-to-you": "Left to you",
        "unfollow": "It ended it", "unspecified": "No reason given",
    ]
    /// The short name beside the engine's reason; nil for a code this app does not know, whose reason stands alone.
    public static func refusal(_ code: String) -> String? { refusals[code] }

    /// The engine's reason as a sentence, and what follows from it where the user would ask. Without a reason, the code in words.
    /// `over` is for what was left out: nothing follows there.
    public static func why(_ code: String?, _ said: String?, over: Bool = false) -> String? {
        let code = code.flatMap { $0.isEmpty ? nil : $0 }
        guard let said = said?.trimmingCharacters(in: .whitespacesAndNewlines), !said.isEmpty else { return code.map { refusals[$0] ?? readable($0) } }
        let sentence = said.capitalizedStart
        guard !over, let next = code.flatMap({ next[$0] }) else { return sentence }
        return sentence + (sentence.hasSuffix(".") ? " " : ". ") + next
    }

    private static let next: [String: String] = [
        "machine": "It goes on by itself as soon as your limits allow it.",
        "conflict-script": "It is not run again until you approve it again.",
    ]

    // MARK: Mandates

    public static let categories: [String: String] = [
        "questions": "Tab questions", "plans": "Plans", "confirms": "Ordinary permission cards", "accept": "Finished work",
        "close": "Merged tabs", "open": "New tabs and queue entries", "migrations": "Additive database changes",
        "model": "Model and effort",
        // The four switches from before mandates.
        "nudges": "Reminders to tabs", "posture": "Tab settings",
    ]
    public static func category(_ id: String) -> String { categories[id] ?? readable(id) }

    public static func tabs(_ reach: String) -> String {
        switch reach {
        case "opened": return "tabs it opened"
        case "watched": return "tabs it watches"
        case "all": return "every tab"
        default: return readable(reach).lowercased()
        }
    }

    /// Why a mandate did not cover an act; the engine's `what` follows in words.
    public static let misses: [String: String] = [
        "none": "No mandate for it", "limit": "Daily number used up", "ledger": "The log could not be read",
        "path": "A file outside or a protected one", "input": "Not all of it could be read", "card": "The card changed",
        "secret": "Looks like a secret", "test": "Touches a test or a check", "loss": "Could lose something",
        "check": "Switches a check off", "command": "Not one of the plain commands", "state": "The tab had moved on",
        "tree": "Not in a folder of its own", "length": "Too long to read", "program": "Another program had a part in it",
        "rule": "Not this kind of card", "wider": "Would widen something", "act": "Not this kind of act",
        "field": "Something in it was not expected", "tool": "Not one of the plain tools", "language": "Not a language it can read",
        "word": "Names something of yours", "excluded": "You excluded it", "tab": "Not one of these tabs", "grounds": "No strong ground", "own-ground": "No reason of yours",
        "own-words": "Its own words are not handed over", "copied": "Passes on a tab's words",
        "read-full": "It has read more than is kept", "old-card": "Not on the card you clicked then",
        "shadow": "In shadow: it does nothing",
    ]
    public static func miss(_ code: String) -> String { misses[code] ?? readable(code) }
}
