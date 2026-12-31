// ToolLabel — the words a confirm card uses for a tool (critique U12).
//
// The SDK names tools for the model: `Bash`, `MultiEdit`, `ExitPlanMode`,
// `mcp__playwright__browser_click`. A card that asks "may MARVIN do this?"
// reads better in the user's words, so the raw name stays in the transcript
// (machine voice, Mono-For-Machines) and in the card's tooltip, and the card
// itself says what the call does. A name this table does not know passes
// through unchanged: a wrong friendly label would be worse than a raw one.

import Foundation

public enum ToolLabel {
    /// `foreign`: the engine says that MARVIN does not run its server, or has not said that it does. A name like
    /// MARVIN's own gets no plain words then.
    public static func plain(_ toolName: String, foreign: Bool = false) -> String {
        if toolName.isEmpty { return "Tool" }
        switch toolName {
        case "Bash": return "Shell command"
        case "Edit", "MultiEdit": return "Edit file"
        case "Write": return "Write file"
        case "NotebookEdit": return "Edit notebook"
        case "ExitPlanMode": return "Plan"
        case "AskUserQuestion": return "Question"
        case "WebFetch": return "Fetch web page"
        case "Agent", "Task": return "Subagent"
        default: break
        }
        if !foreign, let own = own(toolName) { return own }
        if toolName.hasPrefix("mcp__") {
            let parts = toolName.dropFirst("mcp__".count).components(separatedBy: "__")
            let server = parts.first ?? ""
            let tool = parts.dropFirst().joined(separator: " ").replacingOccurrences(of: "_", with: " ")
            return tool.isEmpty ? server : "\(server) · \(tool)"
        }
        return toolName
    }

    /// Who runs a tool that is not MARVIN's, for the card that asks for it.
    public static func foreignNote(_ toolName: String, foreign: Bool?) -> String? {
        guard foreign == true, toolName.hasPrefix("mcp__") else { return nil }
        let server = toolName.dropFirst("mcp__".count).components(separatedBy: "__").first ?? ""
        return "The server “\(server)” runs this tool. It is not part of MARVIN."
    }

    /// The words for a tool of MARVIN itself; nil for any other, and for one of a newer engine.
    public static func own(_ toolName: String) -> String? {
        if toolName.hasPrefix(graph) {
            return "Code graph: " + toolName.dropFirst(graph.count).replacingOccurrences(of: "_", with: " ")
        }
        return ownTools[toolName]
    }

    private static let graph = "mcp__marvin-graph__graph_"
    private static let ownTools = [
        "mcp__marvin-control__schedule_wakeup": "Schedule a later turn",
        "mcp__marvin-control__cancel_wakeup": "Cancel a later turn",
        "mcp__marvin-control__list_wakeups": "List later turns",
        "mcp__marvin-control__run_background_job": "Run a command in the background",
        "mcp__marvin-control__list_background_jobs": "List background jobs",
        "mcp__marvin-control__cancel_background_job": "Stop a background job",
        "mcp__marvin-control__worktree_create": "Create a worktree",
        "mcp__marvin-control__worktree_list": "List worktrees",
        "mcp__marvin-control__worktree_merge": "Merge a worktree's branch",
        "mcp__marvin-control__worktree_sweep": "Remove finished worktrees",
        "mcp__marvin-control__worktree_remove": "Remove a worktree",
        "mcp__marvin-memory__remember": "Save to memory",
        "mcp__marvin-memory__recall": "Search memory",
        "mcp__marvin-backlog__backlog_add": "Add a backlog item",
        "mcp__marvin-backlog__backlog_claim": "Take a backlog item",
        "mcp__marvin-backlog__backlog_groom": "Review the backlog",
        "mcp__marvin-backlog__backlog_list": "List the backlog",
        "mcp__marvin-backlog__backlog_resolve": "Close a backlog item",
        "mcp__marvin-backlog__backlog_update": "Change a backlog item",
        "mcp__marvin-obsidian__obsidian_status": "Check the Obsidian vault",
        "mcp__marvin-obsidian__obsidian_init": "Set up the Obsidian vault",
    ]
}
