// LinkTarget — where a link in a text really leads.
//
// A link's words come from a model, a README or a program's output, and so
// does its address. The system would open anything: a script of the project in
// Terminal, a setting, another app. So only a web page is handed to it. A file
// of the project opens in MARVIN's editor, and everything else stays shut.

import Foundation

public enum LinkTarget: Equatable, Sendable {
    case web(URL)
    case file(path: String, line: Int?)
    /// A section of the same text. The reader is already there: nothing opens.
    case here
    /// Not opened, and the sentence that says why.
    case refused(String)

    public init(_ url: URL, workDir: String?) {
        let scheme = url.scheme?.lowercased() ?? ""
        switch scheme {
        case "http", "https":
            self = url.host()?.isEmpty == false ? .web(url) : .refused("This link has no address.")
        case "" where url.fragment != nil && url.path().isEmpty && url.host() == nil && url.query() == nil:
            self = .here
        case "", "file":
            self = Self.file(url, workDir: workDir)
        default:
            self = .refused("MARVIN opens web pages and files of the project. This link leads to something else: \(Self.words(url))")
        }
    }

    private static func file(_ url: URL, workDir: String?) -> LinkTarget {
        // "docs/setup.md:12" and "docs/setup.md#L12" name a line.
        var path = url.path(percentEncoded: false), line = url.fragment.flatMap { Int($0.drop { !$0.isNumber }) }
        if let colon = path.lastIndex(of: ":"), let n = Int(path[path.index(after: colon)...]) { line = n; path = String(path[..<colon]) }
        guard !path.isEmpty, url.host() ?? "" == "" || url.host() == "localhost" else { return .refused("MARVIN opens web pages and files of the project. This link leads to something else: \(words(url))") }
        guard let workDir, !workDir.isEmpty else { return .refused("No project is open, so MARVIN does not know this file: \(words(url))") }
        let whole = path.hasPrefix("/") ? path : workDir + "/" + path
        let real = URL(fileURLWithPath: whole).resolvingSymlinksInPath().standardizedFileURL.path
        guard ProjectPrograms.isInside(real, workDir) else { return .refused("This file is not in the project, so MARVIN did not open it: \(ActText.visible(whole))") }
        var isFolder: ObjCBool = false
        guard FileManager.default.fileExists(atPath: real, isDirectory: &isFolder) else { return .refused("The project has no such file: \(ActText.visible(path))") }
        return isFolder.boolValue ? .refused("This link leads to a folder: \(ActText.visible(path))") : .file(path: real, line: line)
    }

    private static func words(_ url: URL) -> String {
        let all = ActText.visible(url.absoluteString)
        return all.count > 200 ? all.prefix(200) + "…" : all
    }

    /// What stands beside the pointer before the click.
    public static func hint(_ url: URL) -> String {
        url.scheme == MarkdownLinks.fileScheme ? ActText.visible(url.path(percentEncoded: false)) : words(url)
    }

    /// The addresses of all links in a text, for a view that has one hint.
    public static func hints(_ text: AttributedString) -> String {
        text.runs.compactMap(\.link).map(hint).joined(separator: "\n")
    }

    /// The host a web link leads to, when its words name another one.
    public static func otherHost(words: String, url: URL) -> String? {
        guard ["http", "https"].contains(url.scheme?.lowercased() ?? ""), let real = url.host()?.lowercased() else { return nil }
        let text = words.trimmingCharacters(in: .whitespacesAndNewlines)
        let pattern = #"^(https?://)?(?:[^\s/@]*@)?((?:[\p{L}\p{N}-]+\.)+[\p{L}]{2,})(?=[:/?#]|$)"#
        guard let match = try? NSRegularExpression(pattern: pattern, options: .caseInsensitive).firstMatch(in: text, range: NSRange(text.startIndex..., in: text)),
              let range = Range(match.range(at: 2), in: text) else { return nil }
        let named = text[range].lowercased()
        // "setup.md" and "Node.js" are names of things, not addresses.
        if match.range(at: 1).location == NSNotFound, names.contains((named as NSString).pathExtension) { return nil }
        let bare = { (host: String) in host.hasPrefix("www.") ? String(host.dropFirst(4)) : host }
        return bare(named) == bare(real) ? nil : real
    }

    /// The text, with the real host behind each link whose words name another one.
    public static func named(_ text: AttributedString) -> AttributedString {
        var out = text
        for run in text.runs.reversed() {
            guard let url = run.link, let host = otherHost(words: String(text[run.range].characters), url: url) else { continue }
            let end = text.characters.distance(from: text.startIndex, to: run.range.upperBound)
            out.insert(AttributedString(" (leads to \(host))"), at: out.index(out.startIndex, offsetByCharacters: end))
        }
        return out
    }

    private static let names: Set<String> = ["js", "ts", "md", "rs", "py", "sh", "rb", "go", "cs", "json", "html", "css", "yml", "yaml", "toml", "swift", "txt"]
}
