// The `claude` program of a MARVIN that does not carry it (ADR-0023).
//
// The program belongs to Anthropic and may not be passed on with a download of
// MARVIN. So the app gets it from Anthropic's own npm package, when the user
// says so. The build wrote into Info.plist which package, which checksum and
// whose signature; nothing else is ever run.

import CryptoKit
import Darwin
import Foundation
import Security

/// The package the build was made for.
public struct ClaudePackage: Equatable, Sendable {
    /// The npm package, its version and the address of its file.
    public var name: String
    public var version: String
    public var address: URL
    /// SHA-512 of that file in base64, as npm writes it.
    public var sha512: String
    public var downloadBytes: Int
    public var programBytes: Int
    /// What the program answers to `--version`, without the words after it.
    public var programVersion: String
    /// The code requirement of the published program. Only tests have none.
    public var requirement: String?

    public init(name: String, version: String, address: URL, sha512: String, downloadBytes: Int,
                programBytes: Int, programVersion: String, requirement: String?) {
        self.name = name
        self.version = version
        self.address = address
        self.sha512 = sha512
        self.downloadBytes = downloadBytes
        self.programBytes = programBytes
        self.programVersion = programVersion
        self.requirement = requirement
    }

    /// From Info.plist. Nil when the app carries the program itself, and when
    /// anything is missing: half a description is not checked half.
    public init?(info: [String: Any]?) {
        func text(_ key: String) -> String? { (info?[key] as? String).flatMap { $0.isEmpty ? nil : $0 } }
        func number(_ key: String) -> Int? { text(key).flatMap { Int($0) }.flatMap { $0 > 0 ? $0 : nil } }
        // The version becomes the name of a folder.
        guard let name = text("MarvinClaudePackage"), name.hasPrefix("@"), let last = name.split(separator: "/").last,
              let version = text("MarvinClaudeVersion"), Self.isVersion(version),
              let sha512 = text("MarvinClaudeSHA512"), Data(base64Encoded: sha512)?.count == SHA512.byteCount,
              let downloadBytes = number("MarvinClaudeDownloadBytes"), let programBytes = number("MarvinClaudeBytes"),
              let programVersion = text("MarvinClaudeProgramVersion"), let requirement = text("MarvinClaudeRequirement"),
              let address = URL(string: "https://registry.npmjs.org/\(name)/-/\(last)-\(version).tgz") else { return nil }
        self.init(name: name, version: version, address: address, sha512: sha512, downloadBytes: downloadBytes,
                  programBytes: programBytes, programVersion: programVersion, requirement: requirement)
    }

    /// Three numbers with dots between them.
    static func isVersion(_ text: String) -> Bool {
        let parts = text.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 3 && parts.allSatisfy { !$0.isEmpty && $0.allSatisfy { ("0"..."9").contains($0) } }
    }
}

/// Why there is still no program. Nothing was installed in any of these cases.
public enum ClaudeFetchError: Error, Equatable, Sendable {
    case noNetwork
    case answered(Int)
    /// The connection ended before the file did.
    case cutShort
    case diskFull(needed: Int)
    /// Another size or checksum than the build recorded.
    case wrongDownload
    /// The package holds a path that leaves its folder, or lacks a file.
    case wrongContents
    /// Another version, another size, or not signed as the published one.
    case wrongProgram
    case cannotWrite(String)

    /// What an error of the system means here.
    public init(_ error: Error, needed: Int) {
        if let known = error as? ClaudeFetchError { self = known; return }
        let error = error as NSError
        let cause = error.userInfo[NSUnderlyingErrorKey] as? NSError
        let full = [error, cause].contains {
            ($0?.domain == NSPOSIXErrorDomain && $0?.code == Int(ENOSPC))
                || ($0?.domain == NSCocoaErrorDomain && $0?.code == CocoaError.fileWriteOutOfSpace.rawValue)
        }
        if full {
            self = .diskFull(needed: needed)
        } else if error.domain == NSURLErrorDomain {
            self = error.code == NSURLErrorNetworkConnectionLost ? .cutShort : .noNetwork
        } else {
            self = .cannotWrite(error.localizedDescription)
        }
    }
}

public enum ClaudeFetchStep: Equatable, Sendable {
    case downloading(Int)
    case checking
}

/// Keeps the program of a running engine from being cleared away, also by
/// another MARVIN. The system gives it back when the app ends, however it ends.
public final class ClaudeProgramHold: Sendable {
    private let file: Int32

    init?(_ program: URL) {
        file = open(program.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW)
        guard file >= 0 else { return nil }
        guard flock(file, LOCK_SH | LOCK_NB) == 0 else { close(file); return nil }
    }

    deinit { close(file) }

    static func isHeld(_ program: URL) -> Bool {
        let file = open(program.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW)
        guard file >= 0 else { return false }
        defer { close(file) }
        return flock(file, LOCK_EX | LOCK_NB) != 0
    }
}

/// Where the program lies: one folder per version, for this user only.
public struct ClaudeProgramStore: Sendable {
    public let folder: URL
    public let package: ClaudePackage
    private let freeBytes: @Sendable (URL) -> Int?

    public init(folder: URL, package: ClaudePackage,
                freeBytes: @escaping @Sendable (URL) -> Int? = ClaudeProgramStore.systemFreeBytes) {
        self.folder = folder
        self.package = package
        self.freeBytes = freeBytes
    }

    public static let systemFreeBytes: @Sendable (URL) -> Int? = { url in
        (try? url.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?
            .volumeAvailableCapacityForImportantUsage.map { Int($0) }
    }

    public var program: URL { versionFolder.appendingPathComponent("claude") }
    private var versionFolder: URL { folder.appendingPathComponent(package.version, isDirectory: true) }

    /// The download and what comes out of it lie there together for a moment.
    public var neededBytes: Int { package.downloadBytes + package.programBytes }

    // MARK: - What is there

    /// The program, if it is the one the build named: its size, and the
    /// signature over every byte of it.
    public func installed() -> URL? { isExpected(program) ? program : nil }

    private func isExpected(_ file: URL) -> Bool {
        guard let facts = try? FileManager.default.attributesOfItem(atPath: file.path),
              facts[.type] as? FileAttributeType == .typeRegular, facts[.size] as? Int == package.programBytes,
              FileManager.default.isExecutableFile(atPath: file.path) else { return false }
        return package.requirement.map { Self.isSigned(file, $0) } ?? true
    }

    /// Is the file unchanged since it was signed, and signed as `requirement` says?
    public static func isSigned(_ file: URL, _ requirement: String) -> Bool {
        var code: SecStaticCode?
        var wanted: SecRequirement?
        guard SecStaticCodeCreateWithPath(file as CFURL, [], &code) == errSecSuccess, let code,
              SecRequirementCreateWithString(requirement as CFString, [], &wanted) == errSecSuccess, let wanted else { return false }
        return SecStaticCodeCheckValidity(code, SecCSFlags(rawValue: kSecCSStrictValidate | kSecCSCheckAllArchitectures), wanted) == errSecSuccess
    }

    public func hold() -> ClaudeProgramHold? { ClaudeProgramHold(program) }

    /// Clears other versions away once this one is there. One that an engine
    /// uses stays until a later start.
    public func removeOthers() {
        guard installed() != nil else { return }
        let files = FileManager.default
        for name in (try? files.contentsOfDirectory(atPath: folder.path)) ?? []
        where ClaudePackage.isVersion(name) && name != package.version {
            let other = folder.appendingPathComponent(name, isDirectory: true)
            if !ClaudeProgramHold.isHeld(other.appendingPathComponent("claude")) { try? files.removeItem(at: other) }
        }
    }

    // MARK: - Getting it

    private static let incoming = ".incoming-"
    private static let wanted = ["claude", "package.json", "LICENSE.md"]
    private static let userOnly: [FileAttributeKey: Any] = [.posixPermissions: 0o700]

    /// Downloads the package, checks it, unpacks it beside its place and moves
    /// it there in one step. On any error nothing is installed and nothing is
    /// left. Throws `ClaudeFetchError`, or `CancellationError`.
    public func install(_ step: @escaping @Sendable (ClaudeFetchStep) -> Void = { _ in }) async throws {
        let files = FileManager.default
        do {
            try files.createDirectory(at: folder, withIntermediateDirectories: true, attributes: Self.userOnly)
            try files.setAttributes(Self.userOnly, ofItemAtPath: folder.path)
            // What an app that was ended in the middle left.
            for name in try files.contentsOfDirectory(atPath: folder.path) where name.hasPrefix(Self.incoming) {
                try files.removeItem(at: folder.appendingPathComponent(name))
            }
            if let free = freeBytes(folder), free < neededBytes { throw ClaudeFetchError.diskFull(needed: neededBytes) }
            let staging = folder.appendingPathComponent(Self.incoming + UUID().uuidString, isDirectory: true)
            try files.createDirectory(at: staging, withIntermediateDirectories: false, attributes: Self.userOnly)
            defer { try? files.removeItem(at: staging) }

            let file = staging.appendingPathComponent("package.tgz")
            try await Download(package).run(into: file) { step(.downloading($0)) }
            step(.checking)
            let unpacked = try unpack(file, in: staging)
            try Task.checkCancellation()
            try check(unpacked, home: staging)
            try Task.checkCancellation()
            try putInPlace(unpacked)
        } catch let error as CancellationError {
            throw error
        } catch {
            throw ClaudeFetchError(error, needed: neededBytes)
        }
    }

    /// Every path of the package is looked at before anything is unpacked, and
    /// only the files that are needed come out.
    private func unpack(_ file: URL, in staging: URL) throws -> URL {
        let paths = try run("/usr/bin/tar", ["-tzf", file.path], home: staging).split(separator: "\n")
        let inside = paths.allSatisfy { path in
            let parts = path.split(separator: "/", omittingEmptySubsequences: false)
            return parts.first == "package" && !parts.contains("..")
        }
        guard !paths.isEmpty, inside else { throw ClaudeFetchError.wrongContents }
        _ = try run("/usr/bin/tar", ["-xzf", file.path, "-C", staging.path] + Self.wanted.map { "package/" + $0 }, home: staging)
        let unpacked = staging.appendingPathComponent("package", isDirectory: true)
        let files = FileManager.default
        for name in Self.wanted {
            let path = unpacked.appendingPathComponent(name).path
            guard try files.attributesOfItem(atPath: path)[.type] as? FileAttributeType == .typeRegular else {
                throw ClaudeFetchError.wrongContents
            }
            try files.setAttributes([.posixPermissions: name == "claude" ? 0o700 : 0o600], ofItemAtPath: path)
        }
        try files.setAttributes(Self.userOnly, ofItemAtPath: unpacked.path)
        return unpacked
    }

    /// Size and signature first: only then is the program asked for its version.
    private func check(_ unpacked: URL, home: URL) throws {
        struct Description: Decodable { let name: String, version: String }
        let text = try Data(contentsOf: unpacked.appendingPathComponent("package.json"))
        let described = try? JSONDecoder().decode(Description.self, from: text)
        let program = unpacked.appendingPathComponent("claude")
        guard described?.name == package.name, described?.version == package.version, isExpected(program),
              let says = try? run(program.path, ["--version"], home: home),
              says.hasPrefix(package.programVersion + " ") else { throw ClaudeFetchError.wrongProgram }
    }

    private func putInPlace(_ unpacked: URL) throws {
        if renamex_np(unpacked.path, versionFolder.path, UInt32(RENAME_EXCL)) == 0 { return }
        // A folder that did not pass `installed`: the two change places, and it
        // goes with the rest of the staging folder.
        guard errno == EEXIST, renamex_np(unpacked.path, versionFolder.path, UInt32(RENAME_SWAP)) == 0 else {
            throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
        }
    }

    /// What the program printed. It gets no environment of the user.
    private func run(_ program: String, _ arguments: [String], home: URL) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: program)
        process.arguments = arguments
        process.currentDirectoryURL = home
        process.environment = ["HOME": home.path, "TMPDIR": home.path, "PATH": "/usr/bin:/bin", "LC_ALL": "C"]
        let output = Pipe()
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        // A program that never answers must not hold the screen for ever.
        let limit = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + 120, execute: limit)
        let text = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        limit.cancel()
        guard process.terminationStatus == 0 else { throw ClaudeFetchError.wrongContents }
        return String(decoding: text, as: UTF8.self)
    }
}

/// One file from one address into one file, with its checksum taken on the way.
private final class Download: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let package: ClaudePackage
    // Used by the session's own queue only, one call after the other.
    private var file: FileHandle?
    private var checksum = SHA512()
    private var count = 0
    private var told = 0
    private var failure: Error?
    private var tell: @Sendable (Int) -> Void = { _ in }
    private var end: CheckedContinuation<Void, Error>?

    init(_ package: ClaudePackage) { self.package = package }

    func run(into target: URL, _ tell: @escaping @Sendable (Int) -> Void) async throws {
        guard FileManager.default.createFile(atPath: target.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
            throw ClaudeFetchError.cannotWrite(target.lastPathComponent)
        }
        file = try FileHandle(forWritingTo: target)
        self.tell = tell
        // No cookies, no cache, no sign-in: the request says nothing about the user.
        let session = URLSession(configuration: .ephemeral, delegate: self, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let task = session.dataTask(with: package.address)
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { end in
                self.end = end
                task.resume()
            }
        } onCancel: {
            task.cancel()
        }
    }

    /// The user was told which server is asked. It is not left for another one.
    func urlSession(_: URLSession, task: URLSessionTask, willPerformHTTPRedirection _: HTTPURLResponse,
                    newRequest _: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status != 200 { failure = ClaudeFetchError.answered(status) }
        completionHandler(status == 200 ? .allow : .cancel)
    }

    func urlSession(_: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard failure == nil else { return }
        do {
            count += data.count
            guard count <= package.downloadBytes else { throw ClaudeFetchError.wrongDownload }
            try file?.write(contentsOf: data)
            checksum.update(data: data)
        } catch {
            failure = error
            dataTask.cancel()
            return
        }
        // At most about two hundred steps for the progress bar.
        if count - told >= package.downloadBytes / 200 || count == package.downloadBytes {
            told = count
            tell(count)
        }
    }

    func urlSession(_: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        try? file?.close()
        if let error = failure ?? error {
            let cancelled = failure == nil && (error as? URLError)?.code == .cancelled
            end?.resume(throwing: cancelled ? CancellationError() : error)
        } else if count < package.downloadBytes {
            end?.resume(throwing: ClaudeFetchError.cutShort)
        } else if Data(checksum.finalize()).base64EncodedString() != package.sha512 {
            end?.resume(throwing: ClaudeFetchError.wrongDownload)
        } else {
            end?.resume()
        }
        end = nil
    }
}

// MARK: - What the user sees

public enum ClaudeProgramPhase: Equatable, Sendable {
    /// There, or the app carries its own.
    case ready
    case missing
    case downloading(Int)
    case checking
    case failed(ClaudeFetchError)

    public var isFetching: Bool {
        switch self {
        case .downloading, .checking: true
        case .ready, .missing, .failed: false
        }
    }
}

/// The words of the question and of its answers.
public struct ClaudeProgramText: Sendable {
    private let package: ClaudePackage

    public init(_ package: ClaudePackage) { self.package = package }

    public static let title = "Get the Claude Program"
    public static let why = "MARVIN talks to Claude through Anthropic's own claude program. It belongs to Anthropic, "
        + "so it is not part of MARVIN's download. MARVIN can get it for you now, straight from Anthropic's package."
    public static let without = "Without it the chat cannot answer. Files, source control and the editor work. "
        + "A claude that you installed yourself is not used: MARVIN needs exactly this version."
    public static let terms = URL(string: "https://code.claude.com/docs/en/legal-and-compliance")!

    public var facts: [(name: String, value: String)] {
        [("From", "Anthropic, over \(package.address.host ?? "")"),
         ("Package", "\(package.name) \(package.version)"),
         ("Program", "claude \(package.programVersion)"),
         ("Size", "\(Self.size(package.downloadBytes)) to download, \(Self.size(package.programBytes)) on this Mac")]
    }

    public static func size(_ bytes: Int) -> String { "\(Int((Double(bytes) / 1_000_000).rounded())) MB" }

    public func progress(_ bytes: Int) -> String {
        "Downloading: \(Int((Double(bytes) / 1_000_000).rounded())) of \(Self.size(package.downloadBytes))"
    }

    /// What happened and what to do, in one or two short sentences.
    public func problem(_ error: ClaudeFetchError) -> String {
        let host = package.address.host ?? ""
        return switch error {
        case .noNetwork: "MARVIN cannot reach \(host). Check the internet connection, then retry."
        case .answered(let status): "\(host) did not give the package (answer \(status)). Retry later."
        case .cutShort: "The download ended before it was complete. Nothing was installed."
        case .diskFull(let needed): "The disk is too full. Make \(Self.size(needed)) free, then retry."
        case .wrongDownload: "The download is not the file that Anthropic published, so it was deleted. Retry, or try another network."
        case .wrongContents: "The package does not hold what MARVIN expects. Nothing was installed."
        case .wrongProgram: "The program is not the one this MARVIN was built for, so it was deleted."
        case .cannotWrite(let why): "MARVIN could not save the program. \(why)"
        }
    }
}
