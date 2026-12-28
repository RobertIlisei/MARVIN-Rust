import Foundation

/// What the bundled sidecar process is doing, as the app shows it.
public enum EngineState: Equatable, Sendable {
    /// Not started by this app: dev mode, or stopped on purpose.
    case stopped
    case running
    case restarting(attempt: Int)
    /// Every attempt of `RespawnPolicy` was used; only `restart()` goes on.
    case failed
}

/// Runs one child process and starts it again when it dies without `stop()`
/// (ADR-0142). `SidecarManager` supplies the process; MARVINTests drives this
/// with `/bin/sh`.
@MainActor
public final class EngineSupervisor {
    public private(set) var state: EngineState = .stopped {
        didSet { if state != oldValue { onState(state) } }
    }

    private var policy: RespawnPolicy
    private let prepareRespawn: @Sendable () -> Void
    private let makeProcess: @MainActor () -> (process: Process, output: FileHandle?)?
    private let log: @MainActor (String) -> Void
    private let onState: @MainActor (EngineState) -> Void

    /// The only process whose exit counts. A handler that fires for any other
    /// one is from a process already stopped or replaced.
    private var process: Process?
    private var pending: Task<Void, Never>?
    private var startedAt: TimeInterval = 0

    /// - Parameters:
    ///   - prepareRespawn: blocking work before a respawn; runs off the main thread.
    ///   - makeProcess: a configured, not yet run process, and the handle it writes
    ///     to. The handle is closed here once the child has its own copy.
    public init(policy: RespawnPolicy = RespawnPolicy(),
                prepareRespawn: @escaping @Sendable () -> Void = {},
                makeProcess: @escaping @MainActor () -> (process: Process, output: FileHandle?)?,
                log: @escaping @MainActor (String) -> Void = { _ in },
                onState: @escaping @MainActor (EngineState) -> Void = { _ in }) {
        self.policy = policy
        self.prepareRespawn = prepareRespawn
        self.makeProcess = makeProcess
        self.log = log
        self.onState = onState
    }

#if MARVIN_RUST || MARVIN_RUST_REPLACES
    /// The running child, for the record that lets a later launch stop it.
    public var processID: Int32? { process?.processIdentifier }
#endif

    /// Spawn now, on the calling thread. No-op unless stopped.
    public func start() {
        guard state == .stopped else { return }
        policy.reset()
        spawn()
    }

    /// The user's "Restart engine": a fresh budget, first attempt at once.
    public func restart() {
        guard state == .failed else { return }
        policy.reset()
        _ = policy.nextDelay(uptime: 0)
        respawn(after: 0)
    }

    /// Deliberate stop: cancel a pending respawn, then SIGTERM, `grace`
    /// seconds, SIGKILL. Blocks the caller for at most `grace`.
    public func stop(grace: TimeInterval = 3) {
        pending?.cancel()
        pending = nil
        state = .stopped
        guard let proc = process else { return }
        process = nil
        guard proc.isRunning else { return }
        proc.terminate()
        let deadline = Date().addingTimeInterval(grace)
        while proc.isRunning && Date() < deadline {
            Thread.sleep(forTimeInterval: 0.1)
        }
        if proc.isRunning { kill(proc.processIdentifier, SIGKILL) }
    }

    private func spawn() {
        guard let (proc, output) = makeProcess() else {
            died(uptime: 0, how: "could not be prepared")
            return
        }
        // The child holds its own copy of the descriptor after `run()`.
        defer { try? output?.close() }
        let id = ObjectIdentifier(proc)
        proc.terminationHandler = { [weak self] dead in
            let how = dead.terminationReason == .uncaughtSignal
                ? "was killed by signal \(dead.terminationStatus)"
                : "exited with status \(dead.terminationStatus)"
            Task { @MainActor in self?.terminated(id, how: how) }
        }
        do {
            try proc.run()
        } catch {
            died(uptime: 0, how: "did not spawn: \(error.localizedDescription)")
            return
        }
        process = proc
        startedAt = ProcessInfo.processInfo.systemUptime
        log("spawned pid=\(proc.processIdentifier)")
        state = .running
    }

    private func terminated(_ id: ObjectIdentifier, how: String) {
        guard let current = process, ObjectIdentifier(current) == id else { return }
        process = nil
        died(uptime: ProcessInfo.processInfo.systemUptime - startedAt, how: how)
    }

    private func died(uptime: TimeInterval, how: String) {
        let summary = "sidecar \(how) after \(Int(uptime)) s"
        guard let delay = policy.nextDelay(uptime: uptime) else {
            log("\(summary); giving up after \(policy.attempts) restart attempts")
            state = .failed
            return
        }
        log("\(summary); restart attempt \(policy.attempts) in \(String(format: "%.1f", delay)) s")
        respawn(after: delay)
    }

    private func respawn(after delay: TimeInterval) {
        state = .restarting(attempt: policy.attempts)
        let prepare = prepareRespawn
        pending = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(delay))
            if Task.isCancelled { return }
            await Task.detached(operation: prepare).value
            if Task.isCancelled { return }
            self?.spawn()
        }
    }
}
