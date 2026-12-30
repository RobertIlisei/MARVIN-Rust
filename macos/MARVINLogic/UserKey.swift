import Darwin
import Foundation

/// Tells the engine that a request is the user's (ADR-0151). Any program of
/// this user, a tab's commands included, can reach the engine's port, so the
/// app hands each engine it starts a fresh random key on standard input and
/// sends it with what the user clicks. It is only ever in memory: not in an
/// argument, the environment, a file or a log, where such a program could read
/// it. With no engine of our own there is no key, and nothing is sent.
public final class UserKey: @unchecked Sendable {
    public static let shared = UserKey()
    public static let argument = "--user-key-stdin"
    public static let header = "x-marvin-user-key"

    /// For the requests that carry the key: no proxy that would see it, and no
    /// cache that would write it to disk.
    public static let session = makeSession()
    /// The same for a turn's stream, which has no end in time and a pool of its
    /// own, so that open streams leave the short requests a connection.
    public static let streamSession = makeSession {
        $0.timeoutIntervalForRequest = 0
        $0.timeoutIntervalForResource = 0
        $0.httpMaximumConnectionsPerHost = 16
    }

    /// Another one with its own limits, for a service that needs them.
    public static func makeSession(_ adjust: (URLSessionConfiguration) -> Void = { _ in }) -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.connectionProxyDictionary = [:]
        config.urlCache = nil
        adjust(config)
        return URLSession(configuration: config, delegate: StayHere(), delegateQueue: nil)
    }

    /// A redirect would take the header to wherever it points.
    private final class StayHere: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask,
                        willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest) async -> URLRequest? {
            nil
        }
    }

    private let lock = NSLock()
    private var value: String?

    public init() {}

    /// A new key for the engine about to start, as the process's standard
    /// input. The engine before it, and its key, are gone.
    public func handOver(to process: Process) {
        let key = (0..<32).map { _ in String(format: "%02x", UInt8.random(in: .min ... .max)) }.joined()
        let pipe = Pipe()
        // A shell the app starts meanwhile must not inherit either end.
        for end in [pipe.fileHandleForReading, pipe.fileHandleForWriting] {
            _ = fcntl(end.fileDescriptor, F_SETFD, FD_CLOEXEC)
        }
        do {
            // Fits in the pipe, so nothing waits for the engine to read it.
            try pipe.fileHandleForWriting.write(contentsOf: Data((key + "\n").utf8))
            try pipe.fileHandleForWriting.close()
        } catch {
            // The engine then refuses to start and says why in its log.
            try? pipe.fileHandleForWriting.close()
        }
        process.standardInput = pipe
        process.arguments = (process.arguments ?? []) + [Self.argument]
        lock.lock()
        value = key
        lock.unlock()
    }

    /// The request with the key, when it changes something on this app's own
    /// engine: at 127.0.0.1, where the engine listens. A name can also mean
    /// ::1, which another program could listen on.
    public func sign(_ request: URLRequest, port: Int) -> URLRequest {
        lock.lock()
        let key = value
        lock.unlock()
        guard let key, let url = request.url, request.httpMethod ?? "GET" != "GET",
              url.scheme == "http", url.port == port, url.host == "127.0.0.1" else { return request }
        var signed = request
        signed.setValue(key, forHTTPHeaderField: Self.header)
        return signed
    }
}
