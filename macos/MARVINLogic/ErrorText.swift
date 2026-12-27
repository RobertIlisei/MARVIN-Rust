// ErrorText — any error, as one short sentence a person can act on
// (UI audit 2026-12-27, finding 3).
//
// `String(describing:)` and a bridged `localizedDescription` put
// `Error Domain=NSURLErrorDomain Code=-1004 … UserInfo={…}` or
// `transport(underlying: …)` on screen. Every view that shows a caught error
// asks here instead:
//
//   ErrorText.plain(error)
//
// Order: a `URLError` anywhere underneath, else the error's own sentence
// (`LocalizedError`, a server's `message`), else a plain fallback.
// Pure, so the classification is test-pinned.

import Foundation

public enum ErrorText {
    public static let fallback = "Something went wrong. Try again."

    private static let maxDepth = 4
    private static let maxLength = 200

    public static func plain(_ error: Error) -> String {
        if BenignCancellation.matches(error) { return "The request was cancelled." }
        if let url = urlError(in: error, depth: 0) { return sentence(for: url) }
        if let text = (error as? LocalizedError)?.errorDescription, let clean = tidy(text) { return clean }
        if let text = responseBody(in: error, depth: 0) { return text }
        if error is DecodingError { return "MARVIN couldn't read the engine's answer. Try again." }
        let ns = error as NSError
        let written = ns.userInfo[NSLocalizedDescriptionKey] as? String
        if let written, let clean = tidy(written) { return clean }
        if ns.domain == NSCocoaErrorDomain || ns.domain == NSPOSIXErrorDomain,
           let clean = tidy(ns.localizedDescription) {
            return clean
        }
        return fallback
    }

    // MARK: - Network

    private static func urlError(in error: Error, depth: Int) -> URLError? {
        if let url = error as? URLError { return url }
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain {
            return URLError(URLError.Code(rawValue: ns.code), userInfo: ns.userInfo)
        }
        guard depth < maxDepth else { return nil }
        if let underlying = ns.userInfo[NSUnderlyingErrorKey] as? Error {
            return urlError(in: underlying, depth: depth + 1)
        }
        for child in payload(of: error) {
            if let inner = child.value as? Error, let found = urlError(in: inner, depth: depth + 1) {
                return found
            }
        }
        return nil
    }

    private static func sentence(for error: URLError) -> String {
        // Nearly every request goes to the engine on this Mac; name the host
        // only for the few that leave it.
        let host = error.failingURL?.host
        let remote = host.flatMap { ["127.0.0.1", "localhost", "::1"].contains($0) ? nil : $0 }
        switch error.code {
        case .notConnectedToInternet, .dataNotAllowed, .internationalRoamingOff:
            return "You appear to be offline. Check the network and try again."
        case .cannotConnectToHost, .cannotFindHost, .dnsLookupFailed, .networkConnectionLost:
            if let remote { return "Couldn't reach \(remote). Check the network and try again." }
            return "MARVIN's engine isn't reachable. Try again in a moment."
        case .timedOut:
            if let remote { return "\(remote) took too long to answer. Try again." }
            return "MARVIN's engine took too long to answer. Try again."
        case .secureConnectionFailed, .serverCertificateUntrusted, .serverCertificateHasBadDate,
             .serverCertificateNotYetValid, .serverCertificateHasUnknownRoot:
            return "The secure connection failed. Check the network and try again."
        case .badServerResponse, .cannotParseResponse, .cannotDecodeContentData, .cannotDecodeRawData,
             .zeroByteResource:
            // Some services put the status in the description ("HTTP 409").
            if let status = error.userInfo[NSLocalizedDescriptionKey] as? String, status.hasPrefix("HTTP ") {
                return "MARVIN's engine answered \(status). Try again."
            }
            return "MARVIN's engine sent an unexpected answer. Try again."
        default:
            return "The network request failed. Try again."
        }
    }

    // MARK: - Our own enums

    /// The associated values of an enum case, one level deep:
    /// `case transport(underlying: Error)` mirrors as a child holding the
    /// payload tuple, not the error itself.
    private static func payload(of subject: Any) -> [Mirror.Child] {
        Mirror(reflecting: subject).children.flatMap { child -> [Mirror.Child] in
            if child.value is Error { return [child] }
            let inner = Array(Mirror(reflecting: child.value).children)
            return inner.isEmpty ? [child] : inner
        }
    }

    /// `case httpStatus(Int, body: String?)`: the route's own sentence if the
    /// body carries one, else the status.
    private static func responseBody(in error: Error, depth: Int) -> String? {
        let values = payload(of: error)
        var status: Int?
        var body: String?
        for child in values {
            if let number = child.value as? Int, (100..<600).contains(number) { status = number }
            if child.label == "body" { body = child.value as? String }
        }
        if let data = body?.data(using: .utf8),
           let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] {
            for key in ["message", "reason", "detail", "error"] {
                // A bare slug (`worktree-failed`) is a code, not a sentence.
                if let s = json[key] as? String, s.contains(" "), let clean = tidy(s) { return clean }
            }
        }
        if let status { return "MARVIN's engine refused the request (HTTP \(status))." }
        return nil
    }

    // MARK: - Tidying

    /// One line, no dump, no home folder. Nil when nothing readable is left.
    private static func tidy(_ raw: String) -> String? {
        var text = raw.split(whereSeparator: \.isNewline).first.map(String.init) ?? ""
        let generic = "The operation couldn’t be completed. "
        if text.hasPrefix(generic) { text = String(text.dropFirst(generic.count)) }
        text = text.trimmingCharacters(in: .whitespaces)
        let dumps = ["Error Domain=", "UserInfo=", "NSURLError", "(underlying:", "Optional("]
        // "(MARVIN.SomeError error 0.)" is the bridged text of a Swift enum.
        if text.isEmpty || dumps.contains(where: text.contains)
            || text.range(of: #"\([\w.]+ error -?\d+\.\)"#, options: .regularExpression) != nil {
            return nil
        }
        text = text
            .replacingOccurrences(of: "file://", with: "")
            .replacingOccurrences(of: #"/(Users|home)/[^/\s"']+"#, with: "~", options: .regularExpression)
        if text.count > maxLength {
            let head = text.prefix(maxLength)
            text = (head.lastIndex(of: " ").map { String(head[..<$0]) } ?? String(head)) + "…"
        }
        if let last = text.last, !".!?…".contains(last) { text += "." }
        return text
    }
}
