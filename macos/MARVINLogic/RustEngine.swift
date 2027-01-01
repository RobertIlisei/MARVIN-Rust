// What the two builds with the Rust engine inside share. MARVIN_RUST is the
// separate app "MARVIN Rust"; MARVIN_RUST_REPLACES is MARVIN itself with the
// engine where Node was. That second build takes the normal branch everywhere
// else: its name, id, data folder, logs and settings are MARVIN's.
#if MARVIN_RUST && MARVIN_RUST_REPLACES
#error("Build with MARVIN_RUST or with MARVIN_RUST_REPLACES, not both")
#endif
#if MARVIN_RUST || MARVIN_RUST_REPLACES
import Darwin
import Foundation

public enum RustEngine {
    /// The `claude` the engine runs: the one the build put in the bundle, of
    /// the size the build recorded, or `MARVIN_RUST_CLAUDE` when a test names
    /// one. An installed one is never used: the engine speaks one version's
    /// protocol. `store` is set in the build that carries none: then it is the
    /// one the user had fetched, and no other.
    public static func claudeProgram(
        resources: URL?, bytes: Int?, override: String?, store: ClaudeProgramStore? = nil
    ) -> String? {
        let files = FileManager.default
        if let override, !override.isEmpty {
            return files.isExecutableFile(atPath: override) ? override : nil
        }
        if let store { return store.installed()?.path }
        guard let bytes, let path = resources?.appendingPathComponent("claude").path,
              files.isExecutableFile(atPath: path),
              let size = (try? files.attributesOfItem(atPath: path))?[.size] as? Int,
              size == bytes else { return nil }
        return path
    }

    /// Homebrew, /usr/local and ~/.local/bin in front of what was inherited.
    public static func searchPath(_ inherited: String?, home: URL) -> String {
        var path: [String] = []
        let current = inherited ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        for p in ["/opt/homebrew/bin", "/usr/local/bin", home.path + "/.local/bin"]
            + current.split(separator: ":").map(String.init) where !path.contains(p) {
            path.append(p)
        }
        return path.joined(separator: ":")
    }

    /// Read by the system's `malloc` when the engine starts. Without it, a large
    /// block that grew and was freed stays counted to the process, up to some GB
    /// (ADR-0140). Apple's manual page of `malloc` does not name this setting;
    /// a system that ignores it leaves the engine working the same.
    public static let memorySettings = ["MallocLargeCache": "0"]

#if MARVIN_RUST_REPLACES
    public static let claudeMissing = "The claude program inside MARVIN is missing or is not the one "
        + "it was built with, so no turn can run. Build the app again with "
        + "scripts/build-rust-app.sh --replace. An installed claude is not used instead."

    /// The normal app's data folder, as it reads it.
    public static func dataDir(_ environment: [String: String], home: URL) -> URL {
        if let named = environment["MARVIN_DATA_DIR"], !named.isEmpty {
            return URL(fileURLWithPath: named, isDirectory: true)
        }
        return home.appendingPathComponent(".marvin", isDirectory: true)
    }

    /// The engine's environment: the app's own, as the Node engine got it,
    /// `MARVIN_*` settings included, with the switches that put the Rust one in
    /// its place. Not passed on: switches of MARVIN Rust, and the port block of
    /// a tab (the engine gives each tab its own). `MARVIN_CLAUDE_BIN` passes as
    /// the owner set it; turns run the bundled `claude`, as Node ran the SDK's.
    public static func environment(
        _ inherited: [String: String], port: Int, version: String?, home: URL, claude: String?, node: String?
    ) -> [String: String] {
        let dropped: Set<String> = ["MARVIN_PORT_BASE", "MARVIN_PORT_COUNT"]
        var env = inherited.filter { !$0.key.hasPrefix("MARVIN_RUST_") && !dropped.contains($0.key) }
        env["PATH"] = searchPath(inherited["PATH"], home: home)
        env["MARVIN_PORT"] = String(port)
        env["MARVIN_RUST_REPLACES"] = "1"
        env["MARVIN_RUST_APP"] = "1"
        env["MARVIN_RUST_TURNS"] = "rust"
        env["MARVIN_RUST_ALLOW_TURNS"] = "1"
        if let version { env["MARVIN_APP_VERSION"] = version }
        env["MARVIN_RUST_CLAUDE"] = claude
        if env["MARVIN_DATA_DIR"] == nil { env["MARVIN_DATA_DIR"] = dataDir(inherited, home: home).path }
        // The node of the bundle, as the Node engine ran on: code navigation,
        // plugins and `node` in a turn. A variable the owner set wins.
        if let node, env["MARVIN_NODE"] == nil { env["MARVIN_NODE"] = node }
        return env.merging(memorySettings) { $1 }
    }

    /// Does anything accept connections on this port? A wildcard or IPv6
    /// listener leaves 127.0.0.1 free to bind, so binding alone does not tell.
    public static func somethingAnswers(_ port: Int) -> Bool {
        func connects(_ family: Int32, _ address: UnsafePointer<sockaddr>, _ length: Int) -> Bool {
            let fd = socket(family, SOCK_STREAM, 0)
            guard fd >= 0 else { return false }
            defer { close(fd) }
            return connect(fd, address, socklen_t(length)) == 0
        }
        var v4 = sockaddr_in()
        v4.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        v4.sin_family = sa_family_t(AF_INET)
        v4.sin_port = in_port_t(port).bigEndian
        v4.sin_addr.s_addr = inet_addr("127.0.0.1")
        var v6 = sockaddr_in6()
        v6.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
        v6.sin6_family = sa_family_t(AF_INET6)
        v6.sin6_port = in_port_t(port).bigEndian
        v6.sin6_addr = in6addr_loopback
        let size4 = MemoryLayout<sockaddr_in>.size, size6 = MemoryLayout<sockaddr_in6>.size
        return withUnsafePointer(to: &v4) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connects(AF_INET, $0, size4) }
        } || withUnsafePointer(to: &v6) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connects(AF_INET6, $0, size6) }
        }
    }
#endif
}
#endif
