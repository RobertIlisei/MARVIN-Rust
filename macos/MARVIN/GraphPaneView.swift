// GraphPaneView — the "graph" pane the layout popover always promised.
// Until 2026-07-03 the ⌘G toggle flipped `panes.graph` and nothing
// consumed it (the 2026-07-02 frontend audit's "stale buttons" finding).
// This pane renders graphify's interactive graph.html for the ACTIVE
// project via the sidecar's sandboxed `/api/graph/html?cwd=` route —
// a self-contained visualization document (CSP `sandbox allow-scripts`,
// no same-origin privileges), hosted in a WKWebView the same way the
// preview pane hosts dev servers. This is a viewer, not app chrome —
// MARVIN's UI stays native (ADR-0021).

import MARVINLogic
import SwiftUI
import WebKit

@MainActor struct GraphPaneView: View {
    @Environment(MarvinBridge.self) private var bridge

    enum Availability: Equatable {
        case probing
        case ready
        /// 404 — the project has no graphify-out/graph.html yet.
        case missing
        /// Any other failure (e.g. 413 html-too-large) — show the
        /// route's message, never pretend the graph doesn't exist.
        case failed(String)
    }

    @State private var availability: Availability = .probing
    /// Bump to force a WKWebView reload after a rebuild.
    @State private var reloadKey = 0
    @State private var probedWorkDir: String? = nil

    private var graphURL: URL? {
        guard let workDir = bridge.projectWorkDir,
              let encoded = workDir.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed)
        else { return nil }
        return URL(string: "\(ServerConfig.baseURLString)/api/graph/html?cwd=\(encoded)")
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            MarvinDivider()
            content
        }
        .task(id: bridge.projectWorkDir) { await probe() }
    }

    private var header: some View {
        PaneHeader(
            title: "Knowledge graph",
            symbol: "point.3.connected.trianglepath.dotted",
            subtitle: bridge.projectWorkDir.map { ($0 as NSString).lastPathComponent }
        ) {
            Button {
                Task { await probe(force: true) }
            } label: {
                Image(systemName: "arrow.clockwise")
            }
            .accessibilityLabel("Refresh the graph")
            .paneIconButton()
            .disabled(bridge.projectWorkDir == nil)
            .help("Refresh the graph (after /graphify . --update)")
        }
    }

    @ViewBuilder
    private var content: some View {
        if bridge.projectWorkDir == nil {
            filling(PaneEmptyView(state: .noProject("code graph")))
        } else if availability == .missing {
            filling(PaneEmptyView(
                state: PaneEmptyState(
                    headline: "No graph built yet",
                    hint: "Run /graphify . in this project to build it, then refresh.",
                    symbol: "point.3.connected.trianglepath.dotted"),
                actionTitle: "Refresh",
                action: { Task { await probe(force: true) } }))
        } else if case .failed(let message) = availability {
            filling(PaneEmptyView(
                state: .couldNotLoad("the graph", reason: message),
                actionTitle: "Retry",
                action: { Task { await probe(force: true) } }))
        } else if let url = graphURL, availability == .ready {
            GraphWebView(url: url, reloadKey: reloadKey)
        } else {
            filling(PaneLoadingView(label: "Loading the graph…"))
        }
    }

    private func filling(_ view: some View) -> some View {
        view.frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// Availability probe so a failing graph shows a native hint (with
    /// the REAL failure — 404 missing vs 413 too-large vs other)
    /// instead of the route's raw error JSON inside the web view.
    private func probe(force: Bool = false) async {
        guard let url = graphURL else { availability = .probing; return }
        if !force, probedWorkDir == bridge.projectWorkDir, availability == .ready { return }
        probedWorkDir = bridge.projectWorkDir
        availability = .probing
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 10
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            switch status {
            case 200:
                availability = .ready
                if force { reloadKey += 1 }
            case 404:
                availability = .missing
            default:
                struct Wire: Codable { let error: String? }
                let detail = (try? JSONDecoder().decode(Wire.self, from: data))?.error
                availability = .failed("The engine answered HTTP \(status)\(detail.map { ": \($0)" } ?? "").")
            }
        } catch {
            availability = .failed(ErrorText.plain(error))
        }
    }
}

/// Minimal WKWebView host for the sandboxed graph document. Unlike the
/// preview pane there is no URL bar or history — the graph is a single
/// self-contained page; pan/zoom run client-side under the CSP sandbox.
@MainActor private struct GraphWebView: NSViewRepresentable {
    let url: URL
    let reloadKey: Int

    func makeNSView(context: Context) -> WKWebView {
        let view = WKWebView(frame: .zero, configuration: WKWebViewConfiguration())
        view.setValue(false, forKey: "drawsBackground")
        view.load(URLRequest(url: url))
        context.coordinator.lastURL = url
        context.coordinator.lastKey = reloadKey
        return view
    }

    func updateNSView(_ nsView: WKWebView, context: Context) {
        guard context.coordinator.lastURL != url || context.coordinator.lastKey != reloadKey else { return }
        context.coordinator.lastURL = url
        context.coordinator.lastKey = reloadKey
        nsView.load(URLRequest(url: url))
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    final class Coordinator {
        var lastURL: URL? = nil
        var lastKey: Int = -1
    }
}
