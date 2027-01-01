// BranchService — ADR-0021 M3.
// Reads GET /api/files/status?cwd= for the project checkout: the title bar's
// branch and the file tree's badges. At once when git's own state there changes
// (a commit, a checkout, a merge, also by another program), after a turn and
// when the app comes to the front; else every 15 s, for files that were edited.
// One reading at a time. Only while the app is in front.
// Keeps the last-known branch on transient errors;
// clears after 3 consecutive failures.

import Foundation
import AppKit
import MARVINLogic

@MainActor
final class BranchService {
    static let shared = BranchService()

    private static let interval: TimeInterval = 15

    private var timer: Task<Void, Never>?
    private var pace = CheckoutPace(isVisible: true)
    private var lastPoll = Date.distantPast
    private let watch = UUID()
    private var currentWorkDir: String? = nil
    private var consecutiveFailures: Int = 0
    private var observers: [Any] = []
    /// The live check's window is never in front.
    var isInFront: () -> Bool = { NSApp.isActive }

    private init() {
        // The dirty-file count changes right after a turn writes files.
        for name in [Notification.Name.marvinTurnCompleted, NSApplication.didBecomeActiveNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { BranchService.shared.ask() }
            })
        }
    }

    // MARK: - External triggers

    /// Called by ProjectsService when the active project changes.
    /// Resets the branch display and starts polling the new workDir.
    func onProjectChanged(to workDir: String) {
        currentWorkDir = workDir
        consecutiveFailures = 0
        CheckoutWatcher.shared.follow(watch, path: workDir) { [weak self] change in
            guard let self else { return }
            // Edited files wait for the next turn of the clock, as before.
            pace.changed(change.intersection([.index, .head, .refs]), at: Date())
            schedule()
        }
        ask()
    }

    // MARK: - Polling

    private func ask() {
        guard currentWorkDir != nil else { return }
        pace.ask(for: .everything)
        schedule()
    }

    private func schedule() {
        guard !pace.isReading else { return }
        timer?.cancel()
        let clock = lastPoll.addingTimeInterval(Self.interval)
        let due = min(pace.due ?? clock, clock)
        timer = Task { @MainActor in
            try? await Task.sleep(for: .seconds(max(0, due.timeIntervalSinceNow)))
            guard !Task.isCancelled else { return }
            _ = pace.start(at: Date())
            let asked = currentWorkDir
            await poll()
            lastPoll = Date()
            pace.finish(at: lastPoll)
            if asked != currentWorkDir { pace.ask(for: .everything) }
            schedule()
        }
    }

    private func poll() async {
        guard isInFront() else { return }
        guard let cwd = currentWorkDir,
              let encoded = cwd.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed),
              let url = URL(string: "\(ServerConfig.baseURLString)/api/files/status?cwd=\(encoded)")
        else { return }

        do {
            var req = URLRequest(url: url)
            req.setValue("1", forHTTPHeaderField: "x-marvin-client")
            let (data, resp) = try await UserKey.send(req)
            guard let http = resp as? HTTPURLResponse,
                  (200..<300).contains(http.statusCode) else {
                throw URLError(.badServerResponse)
            }

            guard cwd == currentWorkDir else { return }

            struct Wire: Codable {
                let isGit: Bool
                let branch: String?
                let upstream: String?
                let ahead: Int?
                let behind: Int?
                let status: [String: String]?
            }
            let w = try JSONDecoder().decode(Wire.self, from: data)
            let b = MarvinBridge.shared
            if w.isGit {
                b.branch = w.branch.flatMap { $0.isEmpty ? nil : $0 }
                b.branchDirtyCount = w.status?.count ?? 0
                // Push the per-file porcelain map so the FileTreeView
                // badges can render. Empty dictionary when nothing is
                // dirty — keeps the bridge field a single source of
                // truth instead of an Optional the renderer would
                // have to guard.
                b.dirtyStatus = w.status ?? [:]
                b.branchUpstream = w.upstream.flatMap { $0.isEmpty ? nil : $0 }
                b.branchAhead = w.ahead ?? 0
                b.branchBehind = w.behind ?? 0
            } else {
                b.branch = nil
                b.branchDirtyCount = 0
                b.dirtyStatus = [:]
                b.branchUpstream = nil
                b.branchAhead = 0
                b.branchBehind = 0
            }
            consecutiveFailures = 0
        } catch {
            consecutiveFailures += 1
            if consecutiveFailures >= 3 {
                MarvinBridge.shared.branch = nil
                MarvinBridge.shared.branchDirtyCount = 0
                MarvinBridge.shared.dirtyStatus = [:]
                MarvinBridge.shared.branchUpstream = nil
                MarvinBridge.shared.branchAhead = 0
                MarvinBridge.shared.branchBehind = 0
                NSLog("[BranchService] 3 consecutive failures, cleared branch: \(error)")
            }
        }
    }
}
