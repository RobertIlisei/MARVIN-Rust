// MARVIN Rust: whose `.marvin/` a folder has. The same rule as the engine's
// `ownership.rs`: a `.marvin/` without our mark is the normal MARVIN's.
#if MARVIN_RUST
import Foundation

public enum ProjectOwnership {
    public static let marker = "marvin-rust-owner"
    static let note = "This .marvin folder belongs to MARVIN Rust. The normal MARVIN and MARVIN Rust must not both use it.\n"

    /// The path with its links followed, as far as it exists.
    public static func real(_ path: String) -> String {
        var rest: [String] = []
        var url = URL(fileURLWithPath: (path as NSString).standardizingPath)
        while url.path != "/" {
            if let found = realpath(url.path, nil) {
                defer { free(found) }
                return rest.reduce(String(cString: found)) { ($0 as NSString).appendingPathComponent($1) }
            }
            rest.insert(url.lastPathComponent, at: 0)
            url.deleteLastPathComponent()
        }
        return rest.reduce("/") { ($0 as NSString).appendingPathComponent($1) }
    }

    static func exists(_ path: String) -> Bool {
        var info = stat()
        return lstat(path, &info) == 0
    }

    static func unmarked(_ folder: String) -> Bool {
        let own = (folder as NSString).appendingPathComponent(".marvin")
        var isDirectory: ObjCBool = false
        let marked = FileManager.default.fileExists(
            atPath: (own as NSString).appendingPathComponent(marker), isDirectory: &isDirectory)
        return exists(own) && !(marked && !isDirectory.boolValue)
    }

    /// A tab worktree is judged at the project it hangs off.
    static func outsideTabTrees(_ path: String) -> String {
        guard let range = (path + "/").range(of: "/.marvin/worktrees/") else { return path }
        return String((path + "/")[..<range.lowerBound])
    }

    /// The main checkout of the linked git worktree `path` lies in, if it does.
    static func mainCheckout(_ path: String) -> String? {
        var top = path
        while top != "/", !exists((top as NSString).appendingPathComponent(".git")) {
            top = (top as NSString).deletingLastPathComponent
        }
        let pointer = (top as NSString).appendingPathComponent(".git")
        guard let text = try? String(contentsOfFile: pointer, encoding: .utf8),
              text.hasPrefix("gitdir:") else { return nil }
        func join(_ base: String, _ more: String) -> String {
            let more = more.trimmingCharacters(in: .whitespacesAndNewlines)
            return more.hasPrefix("/") ? more : (base as NSString).appendingPathComponent(more)
        }
        let gitDir = join(top, String(text.dropFirst("gitdir:".count)))
        guard let common = try? String(
            contentsOfFile: (gitDir as NSString).appendingPathComponent("commondir"), encoding: .utf8)
        else { return nil }
        let found = real(join(gitDir, common))
        guard (found as NSString).lastPathComponent == ".git" else { return nil }
        return (found as NSString).deletingLastPathComponent
    }

    static func firstUnmarked(_ path: String, home: String) -> String? {
        var folder = path
        while folder != home, folder != "/" {
            if unmarked(folder) { return folder }
            folder = (folder as NSString).deletingLastPathComponent
        }
        return nil
    }

    /// The folder whose `.marvin/` is not ours and which work on `path` would
    /// reach, or nil. The home folder's belongs to the normal MARVIN.
    public static func foreign(
        _ path: String, home: String = FileManager.default.homeDirectoryForCurrentUser.path
    ) -> String? {
        let home = real(home)
        var folder = real(path)
        if folder == home || (folder + "/").hasPrefix(home + "/.marvin/") { return home }
        folder = outsideTabTrees(folder)
        if let found = firstUnmarked(folder, home: home) { return found }
        guard let main = mainCheckout(folder) else { return nil }
        return firstUnmarked(outsideTabTrees(main), home: home)
    }

    public enum CopyError: LocalizedError, Equatable {
        case notARepository
        case git(String)
        public var errorDescription: String? {
            switch self {
            case .notARepository:
                return "This folder is not a git repository, so MARVIN Rust cannot make a copy of it."
            case .git(let why):
                return "The copy could not be made. \(why)"
            }
        }
    }

    /// What the offer to copy says.
    public static func offer(for source: String, into copies: URL) -> String {
        "“\((source as NSString).lastPathComponent)” has a .marvin folder that the normal MARVIN made, "
            + "or is in its list. MARVIN Rust does not share a project with it.\n\n"
            + "It can work on a copy in \(copies.path)/ instead. The copy is a git clone: it holds what is "
            + "committed. Ignored files (.env and the like) and uncommitted changes stay behind. "
            + "The clone's link back to the original (its “origin” remote) is removed, so nothing can be "
            + "pushed into the original from the copy."
    }

    /// Clone `source` into `copies`, cut the way back, and mark the clone.
    public static func copy(_ source: String, into copies: URL) throws -> URL {
        try FileManager.default.createDirectory(at: copies, withIntermediateDirectories: true)
        guard (try? git(["-C", source, "rev-parse", "--git-dir"])) != nil else {
            throw CopyError.notARepository
        }
        let name = (source as NSString).lastPathComponent
        var target = copies.appendingPathComponent(name)
        var n = 2
        while exists(target.path) {
            target = copies.appendingPathComponent("\(name)-\(n)")
            n += 1
        }
        try git(["clone", "--quiet", "--no-hardlinks", "--", source, target.path])
        try git(["-C", target.path, "remote", "remove", "origin"])
        // Tracked files under `.marvin/` come with the clone; it is ours.
        let own = target.appendingPathComponent(".marvin")
        try FileManager.default.createDirectory(at: own, withIntermediateDirectories: true)
        try note.write(to: own.appendingPathComponent(marker), atomically: true, encoding: .utf8)
        let exclude = target.appendingPathComponent(".git/info/exclude")
        try FileManager.default.createDirectory(
            at: exclude.deletingLastPathComponent(), withIntermediateDirectories: true)
        let before = (try? String(contentsOf: exclude, encoding: .utf8)) ?? ""
        try (before + "\n/.marvin/\(marker)\n").write(to: exclude, atomically: true, encoding: .utf8)
        return target
    }

    @discardableResult
    public static func git(_ arguments: [String]) throws -> String {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        process.arguments = arguments
        let out = Pipe(), errors = Pipe()
        process.standardOutput = out
        process.standardError = errors
        try process.run()
        let said = errors.fileHandleForReading.readDataToEndOfFile()
        let printed = out.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else {
            throw CopyError.git(String(decoding: said, as: UTF8.self))
        }
        return String(decoding: printed, as: UTF8.self)
    }
}
#endif
