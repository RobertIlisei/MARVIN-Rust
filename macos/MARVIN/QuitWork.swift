// QuitWork — what is running at the moment of a quit. What it counts and what
// is asked are `RunningWork` and `LeavePrompt`, in MARVINLogic.

import AppKit
import Carbon
import MARVINLogic

@MainActor
enum QuitWork {
    /// How long the engine may take to say what the other projects are doing.
    /// One that does not say is not asked about.
    private static let within: DispatchTimeInterval = .milliseconds(1000)

    /// The open project from the session feed; the others, which no feed is
    /// open for, from the engine.
    static func now() -> RunningWork {
        let registry = SessionRegistry.shared, bridge = MarvinBridge.shared
        var work = RunningWork()
        for e in registry.ledger.entries.values.sorted(by: { $0.id < $1.id }) {
            work.add(id: e.id, name: registry.displayName(e.id), turn: e.liveTurnId != nil, waitsOn: e.waitingOn?.kind)
        }
        if bridge.isBusy, let id = bridge.activeMarvinSessionId {
            work.add(id: id, name: registry.displayName(id), turn: true, waitsOn: nil)
        }
        for rows in others(than: registry.projectId) { work.add(rows) }
        return work
    }

    private static func others(than open: String?) -> [[SessionWatchRowWire]] {
        let answers = Answers(), group = DispatchGroup()
        for project in ProjectsService.shared.projects where project.id != open {
            var url = URLComponents(string: "\(ServerConfig.baseURLString)/api/sessions/watch")
            url?.queryItems = [URLQueryItem(name: "projectId", value: project.id)]
            guard let url = url?.url else { continue }
            group.enter()
            Task.detached {
                if let data = try? await UserKey.send(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData)).0,
                   let rows = SessionWatchRowWire.decodeSnapshot(data) { answers.add(rows) }
                group.leave()
            }
        }
        _ = group.wait(timeout: .now() + within)
        return answers.all
    }

    /// The Mac shuts down, restarts or logs the user out: the quit says why.
    static var systemEnds: Bool {
        let event = NSAppleEventManager.shared().currentAppleEvent
        let why = AEKeyword(kAEQuitReason)
        guard let code = (event?.attributeDescriptor(forKeyword: why) ?? event?.paramDescriptor(forKeyword: why))?.typeCodeValue else { return false }
        return [kAELogOut, kAEReallyLogOut, kAEShowRestartDialog, kAERestart, kAEShowShutdownDialog, kAEShutDown].map { OSType($0) }.contains(code)
    }

    private final class Answers: @unchecked Sendable {
        private let lock = NSLock()
        private var rows: [[SessionWatchRowWire]] = []
        func add(_ new: [SessionWatchRowWire]) { lock.withLock { rows.append(new) } }
        var all: [[SessionWatchRowWire]] { lock.withLock { rows } }
    }
}
