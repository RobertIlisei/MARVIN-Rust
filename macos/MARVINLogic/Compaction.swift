// Compaction — the `claude` program says when it starts to summarise the
// conversation so far, and when it is done. Nothing else comes meanwhile, so
// without a word about it the chat only looks slow (ADR-0022).

import Foundation

public enum Compaction {
    /// True when this message starts it, false when it is over, nil when the message says nothing about it.
    public static func running(cliEventData data: Data) -> Bool? {
        struct Wire: Decodable { let type: String; let subtype: String?; let status: String?; let parent_tool_use_id: String? }
        guard let m = try? JSONDecoder().decode(Wire.self, from: data), m.parent_tool_use_id == nil else { return nil }
        switch (m.type, m.subtype) {
        case ("system", "status"): return m.status == "compacting"
        case ("system", "compact_boundary"), ("assistant", _), ("result", _): return false
        default: return nil
        }
    }

    public static let headline = "Summarising the conversation so far"
    public static let detail = "This makes room for the next steps. The turn goes on by itself; the chat here stays as it is."
    /// Beside how full the context is.
    public static let whenFull = "At 100% MARVIN summarises the conversation so far and goes on."
    /// In the input bar, where the tab says what it does.
    public static let activity = "Summarising…"
}
