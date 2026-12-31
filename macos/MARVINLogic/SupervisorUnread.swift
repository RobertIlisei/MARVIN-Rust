// SupervisorUnread — what a card carries that this version has no words for.
//
// A newer engine may add a field that widens what a click gives. It must not be
// given unseen, so every field that is not in the shape below stands on the
// card as it was sent, under its own name.

import Foundation

enum SupervisorShape {
    /// Known, and shown (or without weight) whatever is in it.
    case any
    case object([String: SupervisorShape])
    case list([String: SupervisorShape])

    static func keys(_ names: String...) -> [String: SupervisorShape] { Dictionary(uniqueKeysWithValues: names.map { ($0, .any) }) }

    static let item: SupervisorShape = .object(
        keys("id", "revision", "createdAt", "wakeId", "sessionId", "tabTitle", "kind", "linkedConfirm", "grounds", "actions", "modeAtCreation",
             "state", "resolvedBy", "resolvedAt", "burstRank", "ledgerId", "origin").merging([
            "escalatedBecause": .object(keys("code", "label", "rule")),
            "heuristic": .object(keys("matched")),
            // The act's own fields are shown one by one by `SupervisorCards.parts`.
            "rawAct": .object(keys("toolName", "input", "digest", "summary", "outward", "destructive", "paths", "shortened").merging([
                "notShown": .object(keys("lines", "characters")),
            ]) { a, _ in a }),
            "preview": .object(keys("kind", "verdict", "behind", "added", "removed", "conflictFiles", "mergeNote")
                .merging(["branches": .list(keys("branch", "commits", "filesChanged"))]) { a, _ in a }),
            "question": .object(["questions": .list(keys("question", "header", "multiSelect").merging(["options": .list(keys("label", "description", "preview"))]) { a, _ in a })]),
            "recommendation": .object(keys("actionId", "text", "answer", "other")),
            "newTab": .object(keys("firstMessage", "title", "wider", "notCompared", "delegation").merging([
                "tree": .object(keys("baseRef", "baseSha", "mode")),
                "posture": .object(keys("model", "modelLabel", "effort", "strategy", "mode")),
                "requestedBy": .object(keys("kind", "ref", "at")),
                "follow": .object(keys("until")),
            ]) { a, _ in a }),
            "postureChange": .object(keys("from", "to", "widenedDimensions")),
            "guardrail": .object(keys("kind", "detail", "verb")),
        ]) { a, _ in a })

    /// A card of the queue, by its kind: `proposal` is another thing in each.
    static func queue(_ kind: String) -> SupervisorShape {
        var out = keys("kind", "text", "label", "askedBy", "extra")
        switch kind {
        case "entries":
            out.merge(keys("warnings")) { a, _ in a }
            out["entries"] = .list(keys("id", "title", "brief", "posture", "wider", "after", "kind").merging(["scopeRef": .object(keys("path", "heading"))]) { a, _ in a })
        case "guard": out.merge(keys("command", "previous")) { a, _ in a }
        case "hold": out.merge(keys("entryId", "detail")) { a, _ in a }
        case "merge":
            out["proposal"] = .object(keys("target", "gate", "timeoutMs", "validForHours", "timeZone", "group", "culprit", "takes", "carries").merging([
                "holds": .list(["pathGlob": .any, "window": .object(keys("from", "to"))]),
                "scripts": .list(keys("path", "files", "text", "digest")),
            ]) { a, _ in a })
            out["replaces"] = .object(keys("target", "gate"))
            out["beside"] = .any
        case "mandate":
            out["proposal"] = .object(keys("category", "mode", "tabs", "perDay", "expiresAt", "rules", "program"))
            out["replaces"] = .any
        case "command":
            out["proposal"] = .object(keys("name", "command", "folder", "limitSeconds", "startedBy", "perDay", "times", "events", "late", "overlap",
                                           "afterCommit", "onlyYou", "pins"))
            out["replaces"] = .any
        case "grant": out["proposal"] = .object(keys("sessionId", "act", "pins", "expiresAt"))
        case "mandate-refused": out["mandateId"] = .any
        case "command-refused": out["commandId"] = .any
        default: break
        }
        return .object(out)
    }

    /// The fields that are not in this shape, each under the way to it.
    func unread(in json: SupervisorJSON, at path: String = "") -> [SupervisorActPart] {
        switch (self, json) {
        case (.any, _), (_, .null): return []
        case (.object(let known), .object(let fields)):
            return fields.sorted { $0.key < $1.key }.flatMap { key, value -> [SupervisorActPart] in
                let here = path.isEmpty ? key : "\(path).\(key)"
                if let shape = known[key] { return shape.unread(in: value, at: here) }
                return value.isNull ? [] : [SupervisorActPart(here, value.prettyText, isCode: true)]
            }
        case (.list(let known), .array(let all)):
            return all.enumerated().flatMap { Self.object(known).unread(in: $1, at: "\(path) \($0 + 1)") }
        // Another shape than the one this version reads: all of it.
        default: return [SupervisorActPart(path, json.prettyText, isCode: true)]
        }
    }
}

extension SupervisorInboxItem {
    public static func unread(in json: SupervisorJSON) -> [SupervisorActPart] {
        guard case .object(var fields) = json else { return [] }
        let queue = fields.removeValue(forKey: "queue") ?? .null
        let kind = queue["kind"].text ?? fields["kind"]?.text ?? ""
        let act = saidOtherwise[kind].map { SupervisorShape.object($0).unread(in: json["rawAct"]["input"], at: "rawAct.input") } ?? []
        return SupervisorShape.item.unread(in: .object(fields)) + act + SupervisorShape.queue(queue["kind"].text ?? "").unread(in: queue, at: "queue")
    }

    /// Cards that say their act in rows of their own and do not draw its fields.
    private static let saidOtherwise: [String: [String: SupervisorShape]] = [
        "new-tab": SupervisorShape.keys("title", "firstMessage", "tree", "posture"),
        "entries": SupervisorShape.keys("entries"), "guard": SupervisorShape.keys("command"),
    ]
}
