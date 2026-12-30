// ServerConfig — single source of truth for the sidecar base URL.
//
// Everything in the app that calls the engine or shows its address reads it
// here. By number: a name can also mean ::1, where the engine does not listen
// and another program could.
//
// MARVIN_PORT is set in the launchd plist at install time, so the
// system agent and the Swift app always agree on the same port without
// a rebuild. Default is 3030 when the env var is absent (dev loop).

import Foundation
import MARVINLogic

enum ServerConfig {
    /// Port the Next.js sidecar listens on.
    /// Reads MARVIN_PORT from the process environment; falls back to 3030.
#if MARVIN_RUST
    static let port: Int = RustApp.port()
#else
    static let port: Int = {
        if let raw = ProcessInfo.processInfo.environment["MARVIN_PORT"],
           let n = Int(raw), n > 0 { return n }
        return 3030
    }()
#endif

    /// Base URL for all loopback requests (no trailing slash).
    static let baseURL: URL = URL(string: "http://127.0.0.1:\(port)")!

    /// String form — for display labels and tooltips.
    static let baseURLString: String = baseURL.absoluteString
}

/// Every request to the engine goes out here, so that one that changes
/// something is always shown to be the user's (ADR-0151). Reads stay as they are.
extension UserKey {
    static func signed(_ request: URLRequest) -> URLRequest { shared.sign(request, port: ServerConfig.port) }

    static func send(_ request: URLRequest, over session: URLSession = session) async throws -> (Data, URLResponse) {
        try await session.data(for: signed(request))
    }
}
