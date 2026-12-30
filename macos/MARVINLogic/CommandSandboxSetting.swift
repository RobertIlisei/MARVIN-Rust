// CommandSandboxSetting — the opt-in OS sandbox for MARVIN's shell commands
// (ADR-0150).
//
// The app writes `<data dir>/sandbox.json` and the sidecar reads it at the start
// of every turn and background job. A file and not an HTTP route on purpose: a
// command inside the sandbox can reach the ports of this Mac, but it cannot write the data
// directory. The reading rules mirror `readCommandSandbox` in the runtime, so
// the toggle shows what will actually happen.

import Foundation

public struct CommandSandboxSetting: Equatable, Sendable {
    public var enabled: Bool
    /// Extra folders commands may write to: absolute, or `~/…`.
    public var allowWrite: [String]

    public init(enabled: Bool = false, allowWrite: [String] = []) {
        self.enabled = enabled
        self.allowWrite = allowWrite
    }

    public static let coverage =
        "macOS stops MARVIN's shell commands from writing outside the tab's checkout, temporary folders and package caches, and from reading your SSH and cloud keys; it does not cover MARVIN's file-editing tools, MCP servers, the Keychain or the network."

    public static let breaks =
        "While it is on, git over SSH, Docker, browsers started from a command and changes to git config fail."

    public static func fileURL(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> URL {
#if MARVIN_RUST
        let dir = RustApp.dataDir(environment, home: home)
#else
        let dir = environment["MARVIN_DATA_DIR"].flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0, isDirectory: true) }
            ?? home.appendingPathComponent(".marvin", isDirectory: true)
#endif
        return dir.appendingPathComponent("sandbox.json")
    }

    /// No file means off; a file that cannot be understood means on.
    public static func load(from url: URL) -> CommandSandboxSetting {
        let data: Data
        do {
            data = try Data(contentsOf: url)
        } catch CocoaError.fileReadNoSuchFile {
            return CommandSandboxSetting()
        } catch {
            return CommandSandboxSetting(enabled: true)
        }
        guard let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            return CommandSandboxSetting(enabled: true)
        }
        return CommandSandboxSetting(
            enabled: (object["enabled"] as? Bool) ?? true,
            allowWrite: (object["allowWrite"] as? [Any])?.compactMap { $0 as? String } ?? []
        )
    }

    public func save(to url: URL) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        let data = try JSONSerialization.data(
            withJSONObject: ["enabled": enabled, "allowWrite": Self.paths(from: allowWrite.joined(separator: "\n"))],
            options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        )
        try data.write(to: url, options: .atomic)
    }

    /// One folder per line; blank lines and relative paths are dropped, as the
    /// sidecar drops them.
    public static func paths(from text: String) -> [String] {
        text.split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { $0.hasPrefix("/") || $0.hasPrefix("~/") }
    }
}
