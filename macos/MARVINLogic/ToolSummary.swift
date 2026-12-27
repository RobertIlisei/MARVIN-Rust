// ToolSummary — the one line a collapsed tool row shows, and the name on its
// badge. The row used to fall back to the first line of the pretty-printed
// input, which for `TodoWrite`, `AskUserQuestion` or any tool without a
// `command` / `path` field was a bare `{`.

import Foundation

public enum ToolSummary {
    public struct Todo: Equatable, Sendable {
        public let content: String
        public let status: String
        public let activeForm: String?

        public init(content: String, status: String, activeForm: String? = nil) {
            self.content = content
            self.status = status
            self.activeForm = activeForm
        }
    }

    /// Input fields that say what a call is about, most specific first.
    static let subjectKeys = [
        "command", "file_path", "path", "notebook_path", "pattern", "url", "query",
        "symbol", "description", "title", "name", "prompt", "message", "text", "from",
    ]

    /// - Parameters:
    ///   - fields: the input's string fields.
    ///   - todos: `TodoWrite`'s list.
    ///   - question: the first `AskUserQuestion` question.
    public static func line(tool: String, fields: [String: String], todos: [Todo] = [], question: String? = nil) -> String {
        switch tool {
        case "TodoWrite":
            return todoLine(todos)
        case "ExitPlanMode":
            if let plan = fields["plan"], let heading = firstLine(plan) {
                return String(heading.drop(while: { $0 == "#" || $0 == " " }))
            }
        case "AskUserQuestion":
            if let question, let line = firstLine(question) { return line }
        default:
            break
        }
        for key in subjectKeys {
            if let value = fields[key], !value.isEmpty { return value }
        }
        return fields.keys.sorted()
            .compactMap { key in firstLine(fields[key] ?? "").map { "\(key): \($0)" } }
            .prefix(2)
            .joined(separator: ", ")
    }

    /// An MCP tool is named `mcp__server__tool`; the badge keeps the tool, so
    /// the server prefix does not push the summary off the row. The full name
    /// stays in the tooltip.
    public static func badge(_ tool: String) -> String {
        guard tool.hasPrefix("mcp__") else { return tool.isEmpty ? "Tool" : tool }
        let parts = tool.components(separatedBy: "__")
        return parts.count > 2 ? parts.dropFirst(2).joined(separator: "__") : tool
    }

    private static func todoLine(_ todos: [Todo]) -> String {
        guard !todos.isEmpty else { return "cleared the task list" }
        let done = todos.filter { $0.status == "completed" }.count
        if done == todos.count {
            return todos.count == 1 ? "1 step done" : "all \(todos.count) steps done"
        }
        let count = "\(done) of \(todos.count) done"
        guard let current = todos.first(where: { $0.status == "in_progress" }) else { return count }
        return "\(count) \u{B7} now: \(current.activeForm ?? current.content)"
    }

    private static func firstLine(_ text: String) -> String? {
        text.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .first { !$0.isEmpty }
    }
}
