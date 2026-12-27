// SymbolSearchSheet — M4. ⌘T "Go to Symbol" powered by the project's
// graphify knowledge graph. Loads <workDir>/graphify-out/graph.json,
// presents a fuzzy-filtered list of graph nodes (functions, types,
// files, concepts), and navigates to the source file on selection.
//
// If no graph exists, shows a one-line hint to run /graphify.
// Mirrors VS Code ⌘T / Xcode ⌘O "Open Quickly" for symbols.

import MARVINLogic
import SwiftUI

// MARK: - Node model

struct GraphNode: Identifiable {
    let id: String
    let label: String
    let sourceFile: String
    let sourceLocation: String?
    let fileType: String
}

// MARK: - Sheet

@MainActor struct SymbolSearchSheet: View {
    @Environment(MarvinBridge.self) private var bridge
    @Environment(\.dismiss) private var dismiss

    @State private var query: String = ""
    @State private var nodes: [GraphNode] = []
    @State private var loadState: LoadState = .idle
    @State private var selection: GraphNode? = nil
    @FocusState private var focused: Bool

    enum LoadState {
        case idle, loading, loaded, noGraph, error(String)
    }

    var body: some View {
        VStack(spacing: 0) {
            PaletteSearchBar(symbol: "scope", prompt: "Go to a symbol…", text: $query,
                             focused: $focused, busy: isLoading) { openSelected() }

            MarvinDivider()

            // Body
            bodyContent

            if case .loaded = loadState {
                MarvinDivider()
                PaletteFooter(count: "\(filtered.count) symbol\(filtered.count == 1 ? "" : "s")",
                              keys: "↑↓ move · ↩ open · esc close")
            }
        }
        .frame(width: 640)
        .onAppear {
            focused = true
            Task { await loadGraph() }
        }
        .onKeyPress(.escape) { dismiss(); return .handled }
        .onKeyPress(.upArrow) { moveSelection(-1); return .handled }
        .onKeyPress(.downArrow) { moveSelection(1); return .handled }
    }

    @ViewBuilder
    private var bodyContent: some View {
        switch loadState {
        case .noGraph:
            PaletteMessage(symbol: "point.3.connected.trianglepath.dotted",
                           headline: "No knowledge graph yet",
                           detail: "Type /graphify . in a chat to index this project. ⌘T then searches every symbol.")
        case .error(let message):
            PaletteMessage(symbol: "exclamationmark.triangle", headline: "Couldn't read the graph",
                           detail: message, tint: MarvinTheme.danger,
                           retry: { Task { await loadGraph() } })
        case .loading:
            ProgressView("Loading graph…")
                .frame(maxWidth: .infinity)
                .frame(height: 380)
        case .loaded where filtered.isEmpty:
            PaletteMessage(symbol: "scope", headline: "No symbol matches")
        default:
            // The row Return opens is drawn as selected from the first
            // keystroke and scrolled into view (W1).
            let list = Array(filtered.prefix(200))
            let sel = effectiveSelection(in: list)
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(list) { node in
                            nodeRow(node, selected: node.id == sel?.id).id(node.id)
                        }
                    }
                }
                .frame(height: 380)
                .onChange(of: sel?.id) { _, id in
                    guard let id else { return }
                    proxy.scrollTo(id, anchor: .center)
                }
            }
        }
    }

    private func nodeRow(_ node: GraphNode, selected isSelected: Bool) -> some View {
        return Button { open(node) } label: {
            HStack(spacing: 8) {
                nodeIcon(node)
                    .frame(width: 16)
                VStack(alignment: .leading, spacing: 1) {
                    Text(node.label)
                        .font(MarvinFont.body)
                        .foregroundStyle(MarvinTheme.textPrimary)
                        .lineLimit(1)
                    HStack(spacing: 4) {
                        Text(node.sourceFile)
                            .font(MarvinFont.codeSmall)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .lineLimit(1)
                            .truncationMode(.head)
                        if let loc = node.sourceLocation {
                            Text("· \(loc)")
                                .font(MarvinFont.codeSmall)
                                .foregroundStyle(MarvinTheme.textMuted)
                        }
                    }
                }
                Spacer()
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
            .background(isSelected ? MarvinTheme.rowSelected : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    @ViewBuilder
    private func nodeIcon(_ node: GraphNode) -> some View {
        let (symbol, color) = iconForNode(node)
        Image(systemName: symbol)
            .font(.system(size: 11))
            .foregroundStyle(color)
    }

    private func iconForNode(_ node: GraphNode) -> (String, Color) {
        switch node.fileType {
        case "code":
            let label = node.label.lowercased()
            if label.contains("class") || label.contains("struct") { return ("cube", MarvinTheme.plan) }
            if label.contains("func") || label.contains("fn ") || label.contains("def ") { return ("function", MarvinTheme.info) }
            if label.contains("enum") { return ("list.bullet.rectangle", MarvinTheme.warning) }
            if label.contains("protocol") || label.contains("interface") { return ("curlybraces", .teal) }
            return ("chevron.left.forwardslash.chevron.right", MarvinTheme.textMuted)
        case "document":
            return ("doc.text", .gray)
        case "paper":
            return ("doc.richtext", .indigo)
        case "image":
            return ("photo", .mint)
        default:
            return ("circle.fill", MarvinTheme.textMuted)
        }
    }

    private var isLoading: Bool {
        if case .loading = loadState { return true }
        return false
    }

    // MARK: - Filtering

    private var filtered: [GraphNode] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if q.isEmpty { return nodes }
        var labelHits: [GraphNode] = []
        var fileHits: [GraphNode] = []
        for n in nodes {
            if n.label.lowercased().contains(q) {
                labelHits.append(n)
            } else if n.sourceFile.lowercased().contains(q) {
                fileHits.append(n)
            }
        }
        return labelHits + fileHits
    }

    // MARK: - Navigation

    private func effectiveSelection(in list: [GraphNode]) -> GraphNode? {
        let current = selection.flatMap { sel in list.firstIndex(where: { $0.id == sel.id }) }
        return ListSelection.effective(current, count: list.count).map { list[$0] }
    }

    private func moveSelection(_ delta: Int) {
        let list = Array(filtered.prefix(200))
        let current = effectiveSelection(in: list).flatMap { sel in list.firstIndex(where: { $0.id == sel.id }) }
        guard let next = ListSelection.step(current, by: delta, count: list.count) else { return }
        selection = list[next]
    }

    private func openSelected() {
        if let node = effectiveSelection(in: Array(filtered.prefix(200))) {
            open(node)
        }
    }

    private func open(_ node: GraphNode) {
        guard let workDir = bridge.projectWorkDir else { return }
        let fullPath = workDir + "/" + node.sourceFile
        // Jump to the symbol's LINE, not just its file. `setSelectedFile`
        // opens at the top, so picking `checkFsPath` out of a 900-line file
        // landed you at line 1 with no indication anything had happened —
        // the same defect the Problems rows had. The graph has carried
        // `source_location` all along; it was displayed in the row and then
        // thrown away on selection.
        bridge.openFileFromChat(path: fullPath, line: Self.line(from: node.sourceLocation))
        dismiss()
    }

    /// graphify writes `source_location` as `L<line>` (e.g. `L725`); a bare
    /// number and a `L12-40` range both appear in older graphs, so take the
    /// first run of digits and ignore the rest.
    nonisolated static func line(from location: String?) -> Int? {
        guard let location else { return nil }
        var digits = ""
        for ch in location {
            if ch.isNumber { digits.append(ch) }
            else if !digits.isEmpty { break }
        }
        return digits.isEmpty ? nil : Int(digits)
    }

    // MARK: - Graph loading

    private func loadGraph() async {
        guard let workDir = bridge.projectWorkDir else { return }
        let graphPath = workDir + "/graphify-out/graph.json"

        loadState = .loading
        do {
            let data = try Data(contentsOf: URL(fileURLWithPath: graphPath))
            let raw = try JSONDecoder().decode(RawGraph.self, from: data)
            nodes = raw.nodes.compactMap { n -> GraphNode? in
                guard let src = n.source_file, !src.isEmpty else { return nil }
                return GraphNode(
                    id: n.id,
                    label: n.label,
                    sourceFile: src,
                    sourceLocation: n.source_location,
                    fileType: n.file_type ?? "unknown"
                )
            }
            loadState = .loaded
        } catch CocoaError.fileNoSuchFile, CocoaError.fileReadNoSuchFile {
            loadState = .noGraph
        } catch {
            // Also catch "no such file" from POSIX
            let nsErr = error as NSError
            if nsErr.domain == NSCocoaErrorDomain && nsErr.code == NSFileReadNoSuchFileError {
                loadState = .noGraph
            } else {
                loadState = .error(ErrorText.plain(error))
            }
        }
    }
}

// MARK: - Raw graph JSON models

private struct RawGraph: Decodable {
    let nodes: [RawNode]
    struct RawNode: Decodable {
        let id: String
        let label: String
        let source_file: String?
        let source_location: String?
        let file_type: String?
    }
}
