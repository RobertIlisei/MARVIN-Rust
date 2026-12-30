// LSPDocuments — what a language server is told about the open files.
//
// A server takes seconds to start, and a file is often opened before it is
// ready. What is open is kept here with its present text, and announced when
// the server can take it.

import Foundation

public struct LSPDocuments: Sendable {
    public enum Message: Equatable, Sendable {
        case opened(path: String, version: Int, text: String)
        case changed(path: String, version: Int, text: String)
        case closed(path: String)
    }

    private var open: [String: (version: Int, text: String)] = [:]
    private var order: [String] = []
    private var isReady = false

    public init() {}

    public var count: Int { open.count }

    public mutating func opened(_ path: String, text: String) -> Message? {
        guard open[path] == nil else { return nil }
        order.append(path)
        return keep(path, version: 1, text: text).map { .opened(path: path, version: $0, text: text) }
    }

    public mutating func changed(_ path: String, text: String) -> Message? {
        guard let before = open[path] else { return nil }
        return keep(path, version: before.version + 1, text: text).map { .changed(path: path, version: $0, text: text) }
    }

    public mutating func closed(_ path: String) -> Message? {
        guard open.removeValue(forKey: path) != nil else { return nil }
        order.removeAll { $0 == path }
        return isReady ? .closed(path: path) : nil
    }

    /// Everything that is open now, in the order it was opened.
    public mutating func becameReady() -> [Message] {
        isReady = true
        return order.compactMap { path in open[path].map { .opened(path: path, version: $0.version, text: $0.text) } }
    }

    /// The version to send, or nil while nobody can take it. The text is kept
    /// only until then.
    private mutating func keep(_ path: String, version: Int, text: String) -> Int? {
        open[path] = (version, isReady ? "" : text)
        return isReady ? version : nil
    }
}
