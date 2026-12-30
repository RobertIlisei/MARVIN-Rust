// ToolUseCounter — pure helper for the AppStatusBar "graph vs files"
// chip. Parses `cli.event` payloads (the SDK's raw assistant events)
// and returns counts for the per-session ratio.
//
// Why this exists: "ask the graph first" is easy to say and easy to drift
// away from. The chip shows live how often files were read without it.
//
// Two responsibilities, both pure functions for unit-test pinning:
//
//   1. `Counts.merge(cliEventData:)` — given a `cli.event` payload,
//      increment the graph and file-read counters in
//      place. Caller owns the running totals.
//   2. `band(graph:fileReads:)` — classify a (graph_calls, file_reads)
//      pair into one of four health bands.
//
// We do not attempt to detect intent ("should this Read have been a
// graph_query?"). The chip is a signal, not a verdict. The user
// reads the colour to decide whether to nudge MARVIN.

import Foundation

/// Health band for the (graph_calls, file_reads) ratio. Stable enum
/// values so AppStatusBar can switch on the case without re-reading
/// the thresholds.
public enum ToolUseBand: Sendable {
    /// Not enough signal yet (low absolute counts).
    case idle
    /// Healthy ratio — graph calls are pulling their weight.
    case healthy
    /// Drifting — file reads pulling ahead of graph calls.
    case drifting
    /// Egregious drift — file reads far outpace graph calls,
    /// or no graph call at all after many reads.
    case critical

    public var hint: String {
        switch self {
        case .idle:     return "Too few calls yet to say."
        case .healthy:  return "The graph is asked often enough."
        case .drifting: return "Files are read more and more without asking the graph."
        case .critical: return "Nearly all files are read without asking the graph first."
        }
    }
}

public struct ToolUseCounts: Sendable, Equatable {
    /// All `mcp__marvin-graph__*` tool_use blocks seen this session.
    public var graphCalls: Int = 0
    /// `Read` + `Grep` + `Glob` tool_use blocks seen this session.
    public var fileReadCalls: Int = 0

    public init() {}

    public init(graphCalls: Int, fileReadCalls: Int) {
        self.graphCalls = graphCalls
        self.fileReadCalls = fileReadCalls
    }
}

public enum ToolUseCounter {
    /// Parse a `cli.event` payload and return what to add to the
    /// running counts. Returns a zero-delta `ToolUseCounts` if the
    /// event isn't an assistant message with tool_use blocks.
    /// Pinned by `tool-use-counter-parse` test.
    public static func deltaForCliEvent(_ data: Data) -> ToolUseCounts {
        struct Wire: Codable {
            let type: String
            struct Msg: Codable {
                struct Block: Codable {
                    let type: String
                    let name: String?
                }
                let content: [Block]?
            }
            let message: Msg?
        }
        guard let env = try? JSONDecoder().decode(Wire.self, from: data),
              env.type == "assistant",
              let blocks = env.message?.content
        else { return ToolUseCounts() }
        var out = ToolUseCounts()
        for block in blocks where block.type == "tool_use" {
            guard let name = block.name else { continue }
            if name.hasPrefix("mcp__marvin-graph__") {
                out.graphCalls += 1
            } else if name == "Read" || name == "Grep" || name == "Glob" {
                out.fileReadCalls += 1
            }
        }
        return out
    }

    /// Classify (graph_calls, file_reads) into a health band:
    ///
    ///   idle     — fewer than 5 total tool calls of either kind
    ///   healthy  — file:graph ratio ≤ 4:1
    ///   drifting — file:graph ratio in (4:1, 8:1]
    ///   critical — file:graph ratio > 8:1
    ///
    /// No graph call counts as one, so 9 reads without any are critical.
    ///
    /// Pinned by `tool-use-counter-band` test.
    public static func band(_ counts: ToolUseCounts) -> ToolUseBand {
        let total = counts.graphCalls + counts.fileReadCalls
        if total < 5 { return .idle }
        let g = max(counts.graphCalls, 1) // avoid div-by-zero; treat 0 as 1
        let r = Double(counts.fileReadCalls) / Double(g)
        if r > 8.0 { return .critical }
        if r > 4.0 { return .drifting }
        return .healthy
    }
}
