// The separate app "MARVIN Rust" (build setting MARVIN_RUST): every name it
// must not share with the normal MARVIN. Empty in the normal build.
#if MARVIN_RUST
import Foundation

public enum RustApp {
    public static let name = "MARVIN Rust"
    public static let logsFolder = "Logs/MARVIN Rust"
    public static let defaultPort = 3130
    public static let sharedSettings = "Skills and plugins are shared with the normal MARVIN. Manage these in MARVIN."
    /// Row verbs that would change `~/.claude`, which the engine refuses.
    public static let refusedRowActions: Set<String> = ["update", "source", "install", "build", "park", "unpark"]
    /// The normal MARVIN's port; this app never uses it.
    static let forbiddenPort = 3030

    /// `MARVIN_RUST_PORT` for tests; `MARVIN_PORT` is the normal app's.
    public static func port(_ environment: [String: String] = ProcessInfo.processInfo.environment) -> Int {
        guard let raw = environment["MARVIN_RUST_PORT"], let n = Int(raw),
              n > 0, n < 65536, n != forbiddenPort else { return defaultPort }
        return n
    }

    /// `~/.marvin-rust`, or `MARVIN_RUST_DATA_DIR`. `MARVIN_DATA_DIR` is not
    /// read: in the user's environment it names the normal MARVIN's folder.
    public static func dataDir(
        _ environment: [String: String] = ProcessInfo.processInfo.environment,
        home: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> URL {
        let own = home.appendingPathComponent(".marvin-rust", isDirectory: true)
        guard let raw = environment["MARVIN_RUST_DATA_DIR"], !raw.isEmpty else { return own }
        let named = URL(fileURLWithPath: raw, isDirectory: true)
        let original = ProjectOwnership.real(home.appendingPathComponent(".marvin").path)
        let real = ProjectOwnership.real(named.path)
        let shared = real == original || real.hasPrefix(original + "/") || original.hasPrefix(real + "/")
        return shared ? own : named
    }

    /// Where a copy of a refused project goes.
    public static func copiesFolder(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> URL {
        home.appendingPathComponent("MARVIN-Rust-projects", isDirectory: true)
    }

    /// The `claude` the engine runs: the one the build put in the bundle, of
    /// the size the build recorded, or `MARVIN_RUST_CLAUDE` when a test names
    /// one. An installed one is never used: the engine speaks one version's
    /// protocol.
    public static func claudeProgram(resources: URL?, bytes: Int?, override: String?) -> String? {
        let files = FileManager.default
        if let override, !override.isEmpty {
            return files.isExecutableFile(atPath: override) ? override : nil
        }
        guard let bytes, let path = resources?.appendingPathComponent("claude").path,
              files.isExecutableFile(atPath: path),
              let size = (try? files.attributesOfItem(atPath: path))?[.size] as? Int,
              size == bytes else { return nil }
        return path
    }

    /// What the app says when `claudeProgram` found none.
    public static let claudeMissing = "The claude program inside MARVIN Rust is missing or is not the one "
        + "it was built with, so no turn can run. Build the app again with scripts/build-rust-app.sh. "
        + "An installed claude is not used instead."

    /// The engine's environment: nothing of the normal MARVIN's settings, and
    /// this app's port, data folder, `claude` and switches.
    public static func engineEnvironment(
        _ inherited: [String: String], version: String?, home: URL, claude: String?
    ) -> [String: String] {
        let kept: Set<String> = ["MARVIN_USE_HOST_CREDENTIALS"]
        var env = inherited.filter { !$0.key.hasPrefix("MARVIN_") || kept.contains($0.key) }
        var path: [String] = []
        let current = inherited["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        for p in ["/opt/homebrew/bin", "/usr/local/bin", home.path + "/.local/bin"]
            + current.split(separator: ":").map(String.init) where !path.contains(p) {
            path.append(p)
        }
        env["PATH"] = path.joined(separator: ":")
        env["MARVIN_PORT"] = String(port(inherited))
        env["MARVIN_RUST_DATA_DIR"] = dataDir(inherited, home: home).path
        env["MARVIN_RUST_APP"] = "1"
        env["MARVIN_RUST_TURNS"] = "rust"
        env["MARVIN_RUST_ALLOW_TURNS"] = "1"
        if let version { env["MARVIN_APP_VERSION"] = version }
        env["MARVIN_RUST_CLAUDE"] = claude
        env["MARVIN_CLAUDE_BIN"] = claude
        return env
    }
}
#endif
