import Foundation

/// One request at a time per key, shared by everybody who wants the answer.
///
/// A caller never gets an answer that was already on its way when it asked: the
/// Files pane refetches right after it creates a file. So a load gathers callers
/// for a moment, starts, and whoever comes later shares the NEXT one. Same rule
/// as `SharedRuns` in the sidecar.
@MainActor
public final class SharedLoads<Value: Sendable> {
    /// The load still gathering callers, by key.
    private var open: [String: Task<Value, Error>] = [:]
    /// The newest load of the key; the next one waits for it.
    private var last: [String: Task<Value, Error>] = [:]

    public init() {}

    /// Cancelling the caller does not cancel the load: others may wait for it.
    public func value(for key: String, _ load: @escaping @MainActor () async throws -> Value) async throws -> Value {
        if let gathering = open[key] { return try await gathering.value }
        let before = last[key]
        let task = Task { @MainActor in
            _ = await before?.result
            try? await Task.sleep(for: .milliseconds(50))
            self.open[key] = nil
            return try await load()
        }
        open[key] = task
        last[key] = task
        defer { if last[key] == task { last[key] = nil } }
        return try await task.value
    }
}
