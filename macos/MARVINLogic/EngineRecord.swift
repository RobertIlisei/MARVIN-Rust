// A build with the Rust engine stops only an engine it recorded itself: the pid, when that
// process started and which file it runs. Never by name, never by port.
#if MARVIN_RUST || MARVIN_RUST_REPLACES
import Darwin
import Foundation

public struct ProcessIdentity: Codable, Equatable, Sendable {
    public var pid: Int32
    /// Start time in microseconds: a reused pid does not have it.
    public var started: Int64
    public var path: String

    public init?(of pid: Int32) {
        guard pid > 1 else { return nil }
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.stride)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return nil }
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 else { return nil }
        self.pid = pid
        self.started = Int64(info.pbi_start_tvsec) * 1_000_000 + Int64(info.pbi_start_tvusec)
        self.path = String(cString: buffer)
    }

    public var alive: Bool { ProcessIdentity(of: pid) == self }
}

public struct EngineRecord: Codable, Equatable, Sendable {
    public var engine: ProcessIdentity
    /// The app that started it.
    public var app: ProcessIdentity

    public init(engine: ProcessIdentity, app: ProcessIdentity) {
        self.engine = engine
        self.app = app
    }

    public static func file(in dataDir: URL) -> URL {
        dataDir.appendingPathComponent("app-engine.json")
    }

    public static func read(_ file: URL) -> EngineRecord? {
        guard let data = try? Data(contentsOf: file) else { return nil }
        return try? JSONDecoder().decode(EngineRecord.self, from: data)
    }

    public func write(_ file: URL) throws {
        try FileManager.default.createDirectory(
            at: file.deletingLastPathComponent(), withIntermediateDirectories: true,
            attributes: [.posixPermissions: 0o700])
        try JSONEncoder().encode(self).write(to: file, options: .atomic)
    }

    public enum Leftover: Equatable, Sendable {
        /// No recorded engine runs.
        case none
        /// The recorded one was still running and is gone now.
        case stopped
        /// Another running MARVIN Rust owns it.
        case inUse
    }

    /// End the engine of an app that is gone. SIGTERM, a wait long enough for
    /// running turns to write their ends, then SIGKILL.
    public static func stopLeftover(_ file: URL, grace: TimeInterval = 20) -> Leftover {
        guard let record = read(file), record.engine.alive else { return .none }
        if record.app.alive, record.app.pid != getpid() { return .inUse }
        kill(record.engine.pid, SIGTERM)
        let deadline = Date().addingTimeInterval(grace)
        while record.engine.alive, Date() < deadline { Thread.sleep(forTimeInterval: 0.05) }
        if record.engine.alive { kill(record.engine.pid, SIGKILL) }
        return .stopped
    }

    /// Is something else listening there? Asked by binding it, which touches
    /// nothing that holds it.
    public static func portIsFree(_ port: Int) -> Bool {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        var yes: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &yes, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = in_port_t(port).bigEndian
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        return withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) == 0
            }
        }
    }
}
#endif
