// GraphRefs: what a commit's row says about branches and tags.
//
// Git answers `HEAD, main, feature/x, tag: v1, origin/main`. A person looks for
// the branch that is checked out first, then for the other names; a name with a
// slash is a remote branch only when git says so.

import Foundation

public struct GraphRef: Equatable, Hashable, Identifiable, Sendable {
    public enum Kind: Sendable { case current, detached, branch, remote, tag, stash }

    public let name: String
    public let kind: Kind
    public var id: String { "\(kind)\(name)" }

    public init(_ name: String, _ kind: Kind) {
        self.name = name
        self.kind = kind
    }

    /// The checked-out branch, the other branches, the tags, then the remote branches.
    public static func ordered(_ refs: [String], remote: [String], current: String?) -> [GraphRef] {
        let isRemote = Set(remote)
        let all = refs.compactMap { ref -> GraphRef? in
            if ref == "HEAD" { return current.map(refs.contains) == true ? nil : GraphRef("HEAD", .detached) }
            if ref == "refs/stash" { return GraphRef("stash", .stash) }
            if ref.hasPrefix("tag: ") { return GraphRef(String(ref.dropFirst(5)), .tag) }
            if isRemote.contains(ref) { return GraphRef(ref, .remote) }
            return GraphRef(ref, ref == current ? .current : .branch)
        }
        let order: [Kind] = [.current, .detached, .branch, .tag, .stash, .remote]
        return order.flatMap { kind in all.filter { $0.kind == kind } }
    }
}
