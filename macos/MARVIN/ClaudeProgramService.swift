// ClaudeProgramService — the `claude` program of a MARVIN that does not carry
// it (ADR-0023). The logic is `ClaudeProgramStore` in MARVINLogic; this holds
// its state for the screens and starts the engine again once the program is there.

import Foundation
import MARVINLogic
import Observation

@Observable
@MainActor
final class ClaudeProgramService {
    static let shared = ClaudeProgramService()

    /// Nil when this build carries the program.
    let package = ClaudePackage(info: Bundle.main.infoDictionary)
    private(set) var phase = ClaudeProgramPhase.ready
    /// The sheet over the main window is open.
    var asking = false

    @ObservationIgnored let store: ClaudeProgramStore?
    @ObservationIgnored private var asked = false
    @ObservationIgnored private var fetch: Task<Void, Never>?
    /// Keeps the running engine's program while this app runs.
    @ObservationIgnored private var hold: ClaudeProgramHold?

    private init() {
        store = package.map {
            ClaudeProgramStore(folder: URL.applicationSupportDirectory.appendingPathComponent("MARVIN/claude", isDirectory: true),
                               package: $0)
        }
    }

    /// The engine is about to start, with this program or without one.
    func engineStarts(with program: String?) {
        guard let store, !phase.isFetching else { return }
        hold = program == nil ? nil : store.hold()
        phase = program == nil ? .missing : .ready
        // The first launch asks in the onboarding, a later one in a sheet.
        if program == nil, !asked, NativePrefs.shared.hasCompletedOnboarding { ask() }
    }

    /// It runs with the new program, so the older ones can go.
    func engineRuns() {
        guard let store, hold != nil else { return }
        Task.detached(priority: .utility) { store.removeOthers() }
    }

    func ask() {
        asked = true
        asking = true
    }

    /// Not now: nothing asks again until the next launch.
    func later() {
        asked = true
        asking = false
    }

    func download() {
        guard let store, !phase.isFetching, phase != .ready else { return }
        phase = .downloading(0)
        fetch = Task {
            do {
                try await store.install { step in
                    Task { @MainActor in self.took(step) }
                }
                phase = .ready
                SidecarManager.shared.startAgain()
            } catch let error as ClaudeFetchError {
                phase = .failed(error)
            } catch {
                phase = .missing
            }
        }
    }

    func cancel() { fetch?.cancel() }

    /// The steps come from another thread; one that arrives late changes nothing.
    private func took(_ step: ClaudeFetchStep) {
        switch (phase, step) {
        case (.downloading(let before), .downloading(let now)) where now > before: phase = .downloading(now)
        case (.downloading, .checking): phase = .checking
        default: break
        }
    }
}
