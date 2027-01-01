// SidecarManager — spawn / monitor / tear down the bundled sidecar.
//
// Per ADR-0023, MARVIN.app/Contents/Resources/ ships the Next.js
// sidecar (server.js + .next + node_modules) plus a pinned Node 22
// binary. When the app is installed via Homebrew (or any path that
// drops MARVIN.app into /Applications), the SwiftUI process spawns
// the sidecar as a child process — quitting MARVIN cleans it up.
//
// In dev (running from `swift run` or Xcode), the bundled payload
// isn't present; the manager falls back to "external sidecar
// expected at 127.0.0.1:3030" — which is what the existing dev loop
// (`pnpm dev` from the source repo) provides.
//
// Detection rule: bundled mode iff
//   Contents/Resources/node          exists + executable
//   Contents/Resources/sidecar/sidecar/server.js  exists
// (The double "sidecar/sidecar" path is correct — the Next standalone
// build with outputFileTracingRoot=.. emits the package directory at
// standalone/sidecar/, and bundle-sidecar.sh copies the standalone tree
// into Resources/sidecar/, so the entry sits at Resources/sidecar/sidecar/server.js.
// Resources/sidecar/node_modules/ is the deps tree Node walks up to.)

import AppKit
import Foundation
import MARVINLogic
import Observation

@Observable
@MainActor
final class SidecarManager {
    static let shared = SidecarManager()
    private init() {}

    /// ADR-0142 — `stopped` in dev mode; otherwise what the child is doing.
    private(set) var engineState: EngineState = .stopped

#if MARVIN_RUST || MARVIN_RUST_REPLACES
    /// Spawns the engine and respawns it when it dies on its own.
    @ObservationIgnored
    private lazy var supervisor = EngineSupervisor(
        makeProcess: { [unowned self] in self.makeProcess() },
        log: { [unowned self] line in self.note(line) },
        onState: { [unowned self] state in
            self.engineState = state
            if state == .running {
                self.recordEngine()
                ClaudeProgramService.shared.engineRuns()
            }
        }
    )

#else
    /// Spawns the sidecar and respawns it when it dies on its own.
    @ObservationIgnored
    private lazy var supervisor = EngineSupervisor(
        // The dead sidecar's port may be held by something else by now.
        // `reclaimPort` can take 1.5 s, so a respawn runs it off-main.
        prepareRespawn: { SidecarManager.reclaimPort() },
        makeProcess: { [unowned self] in self.makeProcess() },
        log: { [unowned self] line in self.note(line) },
        onState: { [unowned self] state in self.engineState = state }
    )

#endif

    /// The resolved sidecar log path. Exposed so the menu bar /
    /// settings can offer "Open log file…".
    var logPath: URL? {
        let logsDir = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)
            .first?
            .appendingPathComponent("Logs/MARVIN", isDirectory: true)
#if MARVIN_RUST
        let own = FileManager.default.urls(for: .libraryDirectory, in: .userDomainMask)
            .first?.appendingPathComponent(RustApp.logsFolder, isDirectory: true)
        return own?.appendingPathComponent("engine.log")
#else
        return logsDir?.appendingPathComponent("sidecar.log")
#endif
    }

    /// Returns true if MARVIN.app was built with the bundled sidecar
    /// payload — i.e. this is a real install (Homebrew or
    /// `bin/marvin install-macos-app`), not a dev `swift run`.
    var isBundled: Bool {
#if MARVIN_RUST || MARVIN_RUST_REPLACES
        bundledEngineURL != nil
#else
        bundledNodeURL != nil && bundledServerURL != nil
#endif
    }

    private var bundledNodeURL: URL? {
        guard let resourceURL = Bundle.main.resourceURL else { return nil }
        let candidate = resourceURL.appendingPathComponent("node")
        guard FileManager.default.isExecutableFile(atPath: candidate.path) else { return nil }
        return candidate
    }

    private var bundledServerURL: URL? {
        guard let resourceURL = Bundle.main.resourceURL else { return nil }
        // Next standalone with outputFileTracingRoot=.. emits the
        // entry under sidecar/sidecar/ (package-name nested inside
        // the trace root). bundle-sidecar.sh preserves that layout.
        let candidate = resourceURL
            .appendingPathComponent("sidecar")
            .appendingPathComponent("sidecar")
            .appendingPathComponent("server.js")
        guard FileManager.default.fileExists(atPath: candidate.path) else { return nil }
        return candidate
    }

    /// Start the bundled sidecar. No-op (returns silently) when running
    /// in dev mode or the payload is absent. Idempotent — calling twice
    /// keeps the first process.
    func start() {
        guard supervisor.state == .stopped else { return }
        guard isBundled else {
            // Dev mode — caller (the SwiftUI offline view) will guide
            // the user to start the sidecar manually with `pnpm dev`.
            NSLog("SidecarManager: bundled payload absent — assuming external sidecar at :\(ServerConfig.port)")
            return
        }

        // ADR-0035 — the bundled app OWNS its port. A sidecar leaked by a
        // crashed/force-killed earlier instance keeps :3030 bound; the new
        // spawn then dies on EADDRINUSE and the app silently talks to the
        // STALE server — new on disk, old in memory. (This shipped two
        // releases whose sidecar features weren't actually live.) Reclaim
        // the port before spawning so the serving process is always the
        // one from THIS bundle. Dev builds never reach here (guard above).
#if MARVIN_RUST || MARVIN_RUST_REPLACES
        claimPort()
#else
        Self.reclaimPort()
#endif
        supervisor.start()
    }

#if MARVIN_RUST || MARVIN_RUST_REPLACES
    private var bundledEngineURL: URL? {
        guard let candidate = Bundle.main.resourceURL?.appendingPathComponent("marvin-engine"),
              FileManager.default.isExecutableFile(atPath: candidate.path) else { return nil }
        return candidate
    }

#if MARVIN_RUST
    private static let appName = "MARVIN Rust"
    private var recordFile: URL { EngineRecord.file(in: RustApp.dataDir()) }
    private var portTaken: Bool { !EngineRecord.portIsFree(ServerConfig.port) }
    private var takenBy: String {
        "Port \(ServerConfig.port) is in use by another program, so MARVIN Rust cannot start its engine."
    }
    private static var claudeMissing: String { RustApp.claudeMissing }
#else
    private static let appName = "MARVIN"
    private var recordFile: URL {
        EngineRecord.file(in: RustEngine.dataDir(
            ProcessInfo.processInfo.environment, home: FileManager.default.homeDirectoryForCurrentUser))
    }
    private var portTaken: Bool {
        !EngineRecord.portIsFree(ServerConfig.port) || RustEngine.somethingAnswers(ServerConfig.port)
    }
    private var takenBy: String {
        "Port \(ServerConfig.port) is in use: another MARVIN engine, or another program, has it. "
            + "Quit it (an older MARVIN, or `bin/marvin start`), then open MARVIN again."
    }
    private static var claudeMissing: String { RustEngine.claudeMissing }
#endif

    /// Stop the engine a vanished instance of this app left, by its record
    /// only. A port someone else holds ends the launch: nothing is killed, and
    /// this window never talks to a server it did not start.
    private func claimPort() {
        var why: String?
        if EngineRecord.stopLeftover(recordFile) == .inUse {
            why = "\(Self.appName) is already running."
        } else if portTaken {
            why = takenBy
        }
        guard let why else { return }
        note(why)
        let alert = NSAlert()
        alert.messageText = why
        alert.addButton(withTitle: "Quit")
        alert.runModal()
        exit(1)
    }

    private func recordEngine() {
        guard let pid = supervisor.processID, let engine = ProcessIdentity(of: pid),
              let app = ProcessIdentity(of: getpid()) else { return }
        do {
            try EngineRecord(engine: engine, app: app).write(recordFile)
        } catch {
            note("the engine could not be recorded: \(error.localizedDescription)")
        }
    }

    /// The engine: the Rust binary in the bundle, on this app's port and data
    /// folder.
    private func makeProcess() -> (process: Process, output: FileHandle?)? {
        guard let engineURL = bundledEngineURL, let resources = Bundle.main.resourceURL else { return nil }
        note("starting the bundled engine (\(engineURL.path))")
        let home = FileManager.default.homeDirectoryForCurrentUser
        let claude = RustEngine.claudeProgram(
            resources: resources,
            bytes: (Bundle.main.infoDictionary?["MarvinClaudeBytes"] as? String).flatMap { Int($0) },
            override: ProcessInfo.processInfo.environment["MARVIN_RUST_CLAUDE"],
            store: ClaudeProgramService.shared.store)
        ClaudeProgramService.shared.engineStarts(with: claude)
        if claude == nil { reportMissingClaude() }
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
#if MARVIN_RUST
        let env = RustApp.engineEnvironment(
            ProcessInfo.processInfo.environment, version: version, home: home, claude: claude)
#else
        let env = RustEngine.environment(
            ProcessInfo.processInfo.environment, port: ServerConfig.port, version: version,
            home: home, claude: claude, node: bundledNodeURL?.path)
#endif
        let proc = Process()
        proc.executableURL = engineURL
        // The graph builder and the adopted skills are looked for from here up.
        proc.currentDirectoryURL = resources
        proc.environment = env
        UserKey.shared.handOver(to: proc)
        let output = logPath.flatMap { SidecarLaunch.appendHandle(at: $0) }
        let sink = output ?? FileHandle.nullDevice
        proc.standardOutput = sink
        proc.standardError = sink
        return (proc, output)
    }

    private var reportedMissingClaude = false

    private func reportMissingClaude() {
        guard ClaudeProgramService.shared.store == nil else {
            return note("the claude program is not there yet; no turn runs until the user gets it")
        }
        note(Self.claudeMissing)
        guard !reportedMissingClaude else { return }
        reportedMissingClaude = true
        // Not in the start path itself: a modal there would hold the engine back.
        DispatchQueue.main.async {
            let alert = NSAlert()
            alert.messageText = "No claude program"
            alert.informativeText = Self.claudeMissing
            alert.runModal()
        }
    }
#endif

    /// The engine reads where its `claude` is when it starts. This one started
    /// without it, so it has no turn that could be cut off.
    func startAgain() {
        guard supervisor.state != .stopped else { return }
        supervisor.stop(grace: 20)
        supervisor.start()
    }

    /// "Restart engine", offered once the automatic attempts are spent.
    func restart() {
        supervisor.restart()
    }

    /// A line in the sidecar log and the system log.
    private func note(_ line: String) {
        NSLog("SidecarManager: \(line)")
        guard let url = logPath, let handle = SidecarLaunch.appendHandle(at: url) else { return }
        let stamped = "[\(ISO8601DateFormatter().string(from: Date()))] \(line)\n"
        try? handle.write(contentsOf: Data(stamped.utf8))
        try? handle.close()
    }

#if !(MARVIN_RUST || MARVIN_RUST_REPLACES)
    /// One configured, not yet run, sidecar process and the log it writes to.
    private func makeProcess() -> (process: Process, output: FileHandle?)? {
        guard let nodeURL = bundledNodeURL, let serverURL = bundledServerURL else { return nil }
        note("starting bundled sidecar (\(serverURL.path))")

        let proc = Process()
        proc.executableURL = nodeURL
        // `--max-old-space-size` (SidecarLaunch.heapLimitMB): headroom over
        // Node's ~4 GB default, which the sidecar hit on 2026-12-03.
        proc.arguments = SidecarLaunch.nodeArguments(serverPath: serverURL.path)
        // Working directory must be the sidecar package dir so Next's
        // standalone server.js resolves its `.next/` neighbour.
        proc.currentDirectoryURL = serverURL.deletingLastPathComponent()

        var env = ProcessInfo.processInfo.environment
        // A Finder / Spotlight launch hands us the minimal launchd PATH
        // (/usr/bin:/bin:/usr/sbin:/sbin), which OMITS Homebrew
        // (/opt/homebrew/bin) and /usr/local/bin where the user's node / npx
        // live. Subprocesses the sidecar spawns then ENOENT — notably the
        // Playwright MCP server's bare `npx` (ADR-0045), which silently fails
        // so the browser tools never register. Prepend the common node
        // locations (de-duplicated, order-preserving) so they resolve
        // regardless of how MARVIN was launched. The sidecar also re-enriches
        // PATH for SDK-spawned subprocesses (belt-and-braces).
        let currentPath = env["PATH"] ?? "/usr/bin:/bin:/usr/sbin:/sbin"
        var mergedPath: [String] = []
        // ~/.local/bin is where uv tools and pipx install (graphify's
        // recommended install among them); launchd's PATH never has it.
        let userBin = NSHomeDirectory() + "/.local/bin"
        for p in ["/opt/homebrew/bin", "/usr/local/bin", userBin] + currentPath.split(separator: ":").map(String.init) {
            if !p.isEmpty && !mergedPath.contains(p) { mergedPath.append(p) }
        }
        env["PATH"] = mergedPath.joined(separator: ":")
        env["PORT"] = String(ServerConfig.port)
        env["HOSTNAME"] = "127.0.0.1"
        env["NODE_ENV"] = "production"
        // The SDK runner reads MARVIN_DATA_DIR for transcripts / cost
        // tracker / projects.json. Default matches the dev loop's
        // ~/.marvin layout so a brew install picks up an existing dev
        // user's data without surprise.
        if env["MARVIN_DATA_DIR"] == nil {
            let home = FileManager.default.homeDirectoryForCurrentUser
            env["MARVIN_DATA_DIR"] = home.appendingPathComponent(".marvin").path
        }
        // The bundled sidecar shouldn't fall through to Next's image
        // optimizer (we ship `images.unoptimized: true` in next.config),
        // but belt-and-braces: tell it not to look for sharp.
        env["NEXT_SHARP_PATH"] = ""
        // ADR-0035 — stamp the spawning app's version into the sidecar so
        // /api/health can report which bundle the SERVING process came
        // from. Null on the wire = dev sidecar or pre-0.1.19 bundle.
        if let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String {
            env["MARVIN_APP_VERSION"] = version
        }
        proc.environment = env

        // stdout + stderr go straight to the log file: one appending
        // descriptor keeps their order, nothing is lost when the process
        // dies, and the app holds no pipe to drain. `appendHandle` rotates
        // past 10 MB and never truncates: an earlier `createFile` here
        // emptied the log on every start, so a restart after an OOM wiped
        // V8's own record of it (2026-12-03).
        let output = logPath.flatMap { SidecarLaunch.appendHandle(at: $0) }
        let sink = output ?? FileHandle.nullDevice
        proc.standardOutput = sink
        proc.standardError = sink
        return (proc, output)
    }

#endif
    /// Stop the bundled sidecar. SIGTERM with a 3 s grace, then
    /// SIGKILL, and no respawn. Safe to call from `applicationWillTerminate` —
    /// blocking the main thread up to 3 s on quit is acceptable for
    /// a cleanup path that prevents a leaked Node process.
    func stop() {
#if MARVIN_RUST || MARVIN_RUST_REPLACES
        // Long enough for running turns to write their ends; the engine
        // stops what it started itself.
        note("the app is quitting and ends its engine")
        let began = Date()
        supervisor.stop(grace: 20)
        note(String(format: "the engine has ended (%.1f s)", Date().timeIntervalSince(began)))
#else
        supervisor.stop()
#endif
    }

#if !(MARVIN_RUST || MARVIN_RUST_REPLACES)
    /// ADR-0035 — kill whatever is listening on the sidecar port before
    /// we spawn ours. SIGTERM first, brief grace, SIGKILL leftovers.
    ///
    /// Runs synchronously at app boot, and off the main thread before a
    /// respawn (bounded: one lsof + ≤1.5 s grace,
    /// and only when the port is actually contended). Deliberately
    /// unconditional in bundled mode — even a same-version listener gets
    /// replaced, because "kill and respawn" is deterministic where
    /// "probe and adopt" left us serving six-day-old code. A user who
    /// intentionally runs `pnpm dev` on this port alongside the BUNDLED
    /// app loses that race by design: the installed app owns its port.
    private nonisolated static func reclaimPort() {
        let port = ServerConfig.port
        guard let pids = listenerPids(onPort: port), !pids.isEmpty else { return }
        NSLog("SidecarManager: reclaiming port \(port) from stale pid(s) \(pids)")
        for pid in pids { kill(pid, SIGTERM) }
        let deadline = Date().addingTimeInterval(1.5)
        while Date() < deadline {
            if listenerPids(onPort: port)?.isEmpty ?? true { return }
            Thread.sleep(forTimeInterval: 0.1)
        }
        for pid in listenerPids(onPort: port) ?? [] {
            NSLog("SidecarManager: SIGKILL stubborn pid \(pid) on port \(port)")
            kill(pid, SIGKILL)
        }
        // One last beat so the kernel releases the socket before bind.
        Thread.sleep(forTimeInterval: 0.2)
    }

    /// PIDs listening on `port` (loopback or any-interface), via lsof.
    /// Returns nil when lsof itself failed (treat as "unknown" — we
    /// proceed to spawn and let EADDRINUSE surface in the log).
    private nonisolated static func listenerPids(onPort port: Int) -> [pid_t]? {
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/sbin/lsof")
        proc.arguments = ["-ti", "tcp:\(port)", "-sTCP:LISTEN"]
        let pipe = Pipe()
        proc.standardOutput = pipe
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
        } catch {
            return nil
        }
        proc.waitUntilExit()
        // lsof exits 1 when nothing matches — that's the happy path.
        let data = pipe.fileHandleForReading.readDataToEndOfFile()
        guard let out = String(data: data, encoding: .utf8) else { return [] }
        return out.split(whereSeparator: \.isNewline).compactMap { pid_t($0.trimmingCharacters(in: .whitespaces)) }
    }
#endif
}
