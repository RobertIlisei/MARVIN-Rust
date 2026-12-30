// ReadableList — a list in which one damaged record costs only itself.
//
// What the engine reads from a file on disk may hold a record of another shape.
// A plain array then fails as a whole, and the screen shows nothing at all.

public struct ReadableList<Element: Decodable>: Decodable {
    public let items: [Element]
    /// How many records could not be read.
    public let left: Int

    private struct One: Decodable {
        let value: Element?
        init(from decoder: Decoder) throws { value = try? Element(from: decoder) }
    }

    public init(from decoder: Decoder) throws {
        let all = try decoder.singleValueContainer().decode([One].self)
        items = all.compactMap(\.value)
        left = all.count - items.count
    }
}

/// One value that is left out when it cannot be read, and takes nothing with it.
public struct Readable<Value: Decodable>: Decodable {
    public let value: Value?
    public init(from decoder: Decoder) throws { value = try? Value(from: decoder) }
}

public enum TranscriptWords {
    /// The sentence beside a session's first line, or nil when everything was read.
    public static func unreadable(_ lines: Int) -> String? {
        switch lines {
        case ...0: return nil
        case 1: return "1 line of this session could not be read and is not shown."
        default: return "\(lines) lines of this session could not be read and are not shown."
        }
    }
}
