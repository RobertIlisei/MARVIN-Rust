// SupervisorBroken — a card with a part this version cannot read.
//
// Such a card used to be left out of the list, so a tab waited for an answer
// that nobody was asked for. It stands there now with what could be read and
// with the rest as it came. Nobody can say yes on it: the part that is missing
// may be the one that matters.

import Foundation

extension SupervisorInboxItem {
    /// Field by field, so that a part of another shape costs only itself.
    public init(from decoder: Decoder) throws {
        let json = try SupervisorJSON(from: decoder)
        let c = try? decoder.container(keyedBy: CodingKeys.self)
        var bad: [String] = []
        func read<T: Decodable>(_ type: T.Type, _ key: CodingKeys, needed: Bool = false) -> T? {
            if let value = try? c?.decodeIfPresent(type, forKey: key) { return value }
            if needed || !json[key.rawValue].isNull { bad.append(key.rawValue) }
            return nil
        }
        let id = read(String.self, .id, needed: true), revision = read(Int.self, .revision, needed: true)
        let why = json["escalatedBecause"]
        let sent = json["actions"].list
        let actions = read([Action].self, .actions, needed: true)
        self.init(
            id: id ?? "unreadable-\(json.prettyText.hashValue)", revision: revision ?? 0,
            createdAt: read(String.self, .createdAt) ?? "", wakeId: read(String.self, .wakeId),
            sessionId: read(String.self, .sessionId), tabTitle: read(String.self, .tabTitle), ledgerId: read(String.self, .ledgerId),
            kind: read(String.self, .kind, needed: true) ?? "unreadable",
            escalatedBecause: read(EscalatedBecause.self, .escalatedBecause, needed: true)
                ?? .init(code: why["code"].words ?? "unreadable", label: why["label"].words ?? "This needs your decision"),
            heuristic: read(Heuristic.self, .heuristic), rawAct: read(RawAct.self, .rawAct), preview: read(Preview.self, .preview),
            question: read(QuestionSet.self, .question), linkedConfirm: read(LinkedConfirm.self, .linkedConfirm),
            recommendation: read(Recommendation.self, .recommendation), grounds: read([SupervisorGround].self, .grounds) ?? [],
            actions: actions ?? sent.compactMap { a in
                guard let id = a["id"].words, let label = a["label"].words, let role = a["role"].words else { return nil }
                return Action(id: id, label: label, role: role)
            },
            newTab: read(NewTab.self, .newTab), postureChange: read(PostureChange.self, .postureChange),
            guardrail: read(Guardrail.self, .guardrail), queue: read(SupervisorQueueCard.self, .queue),
            modeAtCreation: read(String.self, .modeAtCreation), state: read(String.self, .state) ?? "open",
            resolvedBy: read(String.self, .resolvedBy), burstRank: read(Int.self, .burstRank))

        // These readers leave out what they cannot read, so it is looked for here.
        if question != nil, question?.questions.count != json["question"]["questions"].list.count { bad.append("question") }
        if newTab != nil { bad += Self.unreadable(newTab: json["newTab"]) }
        if let queue { bad += queue.unreadable(in: json["queue"]) }

        if !bad.isEmpty {
            if case .object = json {} else { bad = [""] }
            broken = bad.map { path in
                let value = path.split(separator: ".").reduce(json) { $0[String($1)] }
                return SupervisorActPart(Self.name(path), value.isNull ? "It was not sent." : value.prettyText, isCode: !value.isNull)
            }
            // Without its id or its revision no answer can be sent at all.
            self.actions = id == nil || revision == nil ? [] : self.actions.filter { ["refuse", "dismiss"].contains($0.role) }
        }
        unread = Self.unread(in: json).filter { part in !bad.contains { part.title == $0 || part.title.hasPrefix($0 + ".") || part.title.hasPrefix($0 + " ") } }
    }

    /// Nobody can say yes on it.
    public var isBroken: Bool { !broken.isEmpty }

    private static func unreadable(newTab j: SupervisorJSON) -> [String] {
        let texts = ["title", "delegation", "tree.baseRef", "tree.baseSha", "tree.mode", "posture.model", "posture.modelLabel", "posture.effort",
                     "posture.strategy", "posture.mode", "requestedBy.kind", "follow.until", "notCompared"]
        var out = texts.filter { path in
            let value = path.split(separator: ".").reduce(j) { $0[String($1)] }
            return !value.isNull && value.text == nil
        }
        if !j["wider"].isNull, j["wider"].texts.count != j["wider"].list.count || j["wider"].list.isEmpty && j["wider"] != .array([]) { out.append("wider") }
        return out.map { "newTab.\($0)" }
    }

    private static func name(_ path: String) -> String {
        switch path {
        case "": return "The card"
        case "escalatedBecause": return "Why it is here"
        case "rawAct": return "The act"
        case "newTab": return "The new tab"
        case "linkedConfirm": return "The question of the tab it belongs to"
        case "actions": return "Its buttons"
        default: return SupervisorLabels.readable(path.split(separator: ".").last.map(String.init) ?? path)
        }
    }
}

extension SupervisorQueueCard {
    /// What is there and could not be read. What was not sent is not broken.
    func unreadable(in j: SupervisorJSON) -> [String] {
        func listed(_ key: String) -> Bool { j[key].isNull || (j[key].texts.count == j[key].list.count && (!j[key].list.isEmpty || j[key] == .array([]))) }
        var out = ["kind", "command", "previous", "entryId", "detail", "label", "askedBy", "extra"].filter { !j[$0].isNull && j[$0].text == nil }
        out += ["warnings", "text", "beside"].filter { !listed($0) }
        if entries == nil, !j["entries"].isNull { out.append("entries") }
        switch kind {
        case "merge":
            if proposal == nil, !j["proposal"].isNull { out.append("proposal") }
            if replaces == nil, !j["replaces"].isNull { out.append("replaces") }
        case "command":
            if SupervisorCommand(terms) == nil, !terms.isNull { out.append("proposal") }
        default: break
        }
        return out.map { "queue.\($0)" }
    }
}

extension SupervisorCards {
    /// Why there is no button that says yes, and what the user can do instead.
    public static func brokenNote(_ i: SupervisorInboxItem) -> String {
        let instead = i.sessionId == nil ? "Update MARVIN to answer it." : "Answer it in the tab itself, or update MARVIN."
        let no = i.actions.contains { $0.role == "refuse" } ? "You can say no here, but not yes. " : "You cannot say yes to it here. "
        return "A part of this card cannot be read. \(no)\(instead)"
    }

    /// What could be read of a broken card, part by part.
    public static func readable(_ i: SupervisorInboxItem, tab: (String) -> String? = { _ in nil }) -> [SupervisorActPart] {
        var out: [SupervisorActPart] = []
        if let act = i.rawAct { out += parts(act, tab: tab) }
        if let t = i.newTab {
            if let title = t.title, !title.isEmpty { out.append(.init("Title", title)) }
            if !out.contains(where: { $0.text == t.firstMessage }) { out.append(.init("The first message", t.firstMessage)) }
        }
        for q in i.question?.questions ?? [] {
            out.append(.init("The question", ([q.question] + q.options.map { "• \($0.label)" }).joined(separator: "\n")))
        }
        if let queue = i.queue {
            if !queue.text.isEmpty { out.append(.init("What it says", queue.text.joined(separator: "\n"))) }
            if let command = queue.command { out.append(.init("The exact command", command, isCode: true)) }
            for e in queue.entries ?? [] { out.append(.init(e.title, e.brief)) }
        }
        return out
    }
}
