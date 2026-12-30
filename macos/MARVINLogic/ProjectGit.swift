// ProjectGit — how the app itself asks git about a project.
//
// A repository's own configuration can name programs that git then starts: a
// monitor, a difference viewer, a text converter, a file filter, a hook.
// Opening a file in the viewer must start none of them, and git gets a short
// environment instead of the app's.

import Foundation

public enum ProjectGit {
    /// Handed over in the environment, where they win over every file and
    /// cannot be mistaken for a part of a name.
    private static let guards = [
        ("core.fsmonitor", "false"), ("core.hooksPath", "/dev/null"), ("protocol.ext.allow", "never"),
        ("submodule.recurse", "false"), ("log.showSignature", "false"),
    ]

    /// What each command needs beside them, so that no program shows its text.
    private static let quiet = [
        "diff": ["--no-ext-diff", "--no-textconv"], "log": ["--no-ext-diff", "--no-textconv"], "blame": ["--no-textconv"],
    ]

    static func arguments(_ command: [String], in folder: String) -> [String] {
        ["-C", folder] + command.prefix(1) + (quiet[command.first ?? ""] ?? []) + command.dropFirst()
    }

    static func environment(_ source: [String: String], filters: [String] = []) -> [String: String] {
        var env = source.filter { ["HOME", "USER", "LOGNAME", "TMPDIR", "LANG", "DEVELOPER_DIR"].contains($0.key) }
        env["PATH"] = "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin"
        env["GIT_OPTIONAL_LOCKS"] = "0"
        env["GIT_TERMINAL_PROMPT"] = "0"
        // An empty filter passes the file through.
        let settings = guards + filters.map { ($0, $0.hasSuffix(".required") ? "false" : "") }
        for (i, setting) in settings.enumerated() {
            env["GIT_CONFIG_KEY_\(i)"] = setting.0
            env["GIT_CONFIG_VALUE_\(i)"] = setting.1
        }
        env["GIT_CONFIG_COUNT"] = String(settings.count)
        return env
    }

    /// The filters that the project's own configuration sets. What only the
    /// user's configuration sets stays.
    static func filters(in listing: String) -> [String] {
        let fields = listing.split(separator: "\0", omittingEmptySubsequences: false).map(String.init)
        return stride(from: 0, to: fields.count - 1, by: 2)
            .filter { !["system", "global", "command"].contains(fields[$0]) }
            .map { fields[$0 + 1] }
    }

    /// What git printed; nil when it could not be started or failed.
    public static func output(_ command: [String], in folder: String) -> String? {
        let set = run(["config", "-z", "--show-scope", "--name-only", "--get-regexp", #"^filter\."#], in: folder, filters: [])
        return run(command, in: folder, filters: filters(in: set ?? ""))
    }

    private static func run(_ command: [String], in folder: String, filters: [String]) -> String? {
        let git = Process()
        git.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        git.arguments = arguments(command, in: folder)
        git.environment = environment(ProcessInfo.processInfo.environment, filters: filters)
        git.currentDirectoryURL = URL(fileURLWithPath: folder)
        let out = Pipe()
        git.standardOutput = out
        git.standardError = FileHandle.nullDevice
        git.standardInput = FileHandle.nullDevice
        do { try git.run() } catch { return nil }
        let data = out.fileHandleForReading.readDataToEndOfFile()
        git.waitUntilExit()
        return git.terminationStatus == 0 ? String(data: data, encoding: .utf8) : nil
    }
}
