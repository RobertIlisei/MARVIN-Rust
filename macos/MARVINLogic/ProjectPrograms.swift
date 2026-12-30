// ProjectPrograms — which programs the editor may start for a project.
//
// A repository can bring programs of its own (`node_modules/.bin`, `./mvnw`).
// Whoever wrote the repository wrote them, so opening a file must not run one.
// They are used only after the user allowed it for this project. The answer is
// in MARVIN's preferences: a file in the project could not be trusted with it.

import Foundation

public enum ProjectPrograms {
    static let key = "marvin.projectProgramsAllowed"

    public static func allowed(_ root: String, in defaults: UserDefaults = .standard) -> Bool {
        (defaults.stringArray(forKey: key) ?? []).contains(real(root))
    }

    public static func setAllowed(_ on: Bool, for root: String, in defaults: UserDefaults = .standard) {
        let root = real(root)
        let others = (defaults.stringArray(forKey: key) ?? []).filter { $0 != root }
        defaults.set(on ? others + [root] : others, forKey: key)
    }

    static func real(_ path: String) -> String {
        URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL.path
    }

    /// As written or through a link. macOS file names ignore case.
    static func isInside(_ path: String, _ root: String) -> Bool {
        let written = { (p: String) in URL(fileURLWithPath: p).standardizedFileURL.path }
        let roots = [written(root), real(root)].map { $0.lowercased() }
        return [written(path), real(path)].map { $0.lowercased() }.contains { path in
            roots.contains { path == $0 || path.hasPrefix($0.hasSuffix("/") ? $0 : $0 + "/") }
        }
    }

    /// The folders searched. An app started from the Finder has only the bare
    /// system `PATH`, so the usual places come first.
    public static func searchPath(
        _ environment: [String: String] = ProcessInfo.processInfo.environment,
        home: String = NSHomeDirectory()
    ) -> [String] {
        ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin",
         home + "/.local/bin", home + "/.cargo/bin", home + "/go/bin"]
            + (environment["PATH"] ?? "").components(separatedBy: ":").filter { $0.hasPrefix("/") }
    }

    /// The project's own copy, in `directory` (the project or a part of it).
    public static func own(_ command: String, in directory: String) -> String? {
        let wrappers = ["mvn": "mvnw", "gradle": "gradlew"]
        return [wrappers[command], "node_modules/.bin/" + command]
            .compactMap { $0.map { directory + "/" + $0 } }
            .first { FileManager.default.isExecutableFile(atPath: $0) }
    }

    /// The project's own copy when the user allowed it, else one installed
    /// outside the project, else nil.
    public static func locate(
        _ command: String, in directory: String, root: String, allowed: Bool,
        searchPath: [String] = ProjectPrograms.searchPath()
    ) -> String? {
        if allowed, let mine = own(command, in: directory) { return mine }
        return searchPath.lazy.map { $0 + "/" + command }.first {
            FileManager.default.isExecutableFile(atPath: $0) && (allowed || !isInside($0, root))
        }
    }

    /// `typescript-language-server` runs the project's own `typescript` unless
    /// another one is named. This finds one that is not in the project.
    public static func typescriptServer(
        beside server: String, root: String, searchPath: [String] = ProjectPrograms.searchPath()
    ) -> String? {
        var candidates: [String] = []
        var folder = (real(server) as NSString).deletingLastPathComponent
        while folder != "/" {
            let modules = folder.hasSuffix("/node_modules") ? folder : folder + "/node_modules"
            candidates.append(modules + "/typescript/lib/tsserver.js")
            folder = (folder as NSString).deletingLastPathComponent
        }
        if let tsc = locate("tsc", in: root, root: root, allowed: false, searchPath: searchPath) {
            let bin = (real(tsc) as NSString).deletingLastPathComponent
            candidates.append((bin as NSString).deletingLastPathComponent + "/lib/tsserver.js")
        }
        return candidates.first {
            FileManager.default.fileExists(atPath: $0) && !isInside($0, root)
        }
    }
}
