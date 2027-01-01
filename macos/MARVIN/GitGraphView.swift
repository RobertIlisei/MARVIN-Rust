// GitGraphView — the commit graph in the Source Control panel.
//
// The reference (Antigravity's "Git Graph" panel, and VS Code's newer
// SCM graph) draws a real DAG: one coloured rail per concurrent line
// of development, dots on the rail for each commit, and curves where
// branches fork and merge. MARVIN's previous history surface was a
// straight vertical line with dots on it, which cannot show what the
// user actually looks at a graph for — where a branch came off and
// where it went back in.
//
// ## Lane assignment
//
// One pass over `git log --topo-order --all`, newest first, keeping an
// array of open lanes. Each slot holds the sha that lane is *waiting
// for*:
//
//   1. The commit takes the leftmost lane already waiting for its sha.
//      If nothing waits for it, it is a tip — allocate a free lane.
//   2. Any OTHER lane also waiting for this sha is a branch merging
//      in; record it as an incoming edge and close it.
//   3. The commit's first parent inherits its lane (a line of
//      development continues straight down). Extra parents — a merge
//      commit has two or more — each get a lane of their own, which is
//      what draws the fork on the row below.
//
// Because the walk is topological, a lane's sha is always resolved
// before anything below it needs it, so no lookahead is required.
//
// The layout is pure and `Sendable`, which keeps it testable and off
// the view: `GitGraphLayout.build(commits)` in, rows out.

import MARVINLogic
import SwiftUI

/// One rendered row: the commit plus everything needed to draw its
/// rails without consulting neighbours.
struct GitGraphRow: Identifiable, Equatable {
    let commit: GitGraphCommit
    /// Lane this commit's dot sits on.
    let lane: Int
    /// Lanes occupied ABOVE this row (drawn as line segments from the
    /// row's top edge to its centre).
    let lanesAbove: [Int]
    /// Lanes occupied BELOW this row (centre to bottom edge).
    let lanesBelow: [Int]
    /// Lanes that merge INTO this commit — drawn as a curve from the
    /// top edge at that lane to the dot.
    let incoming: [Int]
    /// Lanes this commit's extra parents open — drawn as a curve from
    /// the dot to the bottom edge at that lane.
    let outgoing: [Int]
    /// Colour index for the commit's own lane.
    var colorIndex: Int { lane }

    var id: String { commit.sha }
}

enum GitGraphLayout {
    /// Assign lanes to a topologically-ordered, newest-first commit
    /// list. Never returns more rows than it was given.
    static func build(_ commits: [GitGraphCommit]) -> [GitGraphRow] {
        // `lanes[i]` = the sha lane `i` is waiting for; nil = free.
        var lanes: [String?] = []
        var rows: [GitGraphRow] = []

        for commit in commits {
            let above = occupied(lanes)

            // 1. Which lane is this commit on?
            var lane = lanes.firstIndex { $0 == commit.sha } ?? -1
            if lane < 0 {
                lane = allocate(&lanes, for: commit.sha)
            }

            // 2. Other lanes waiting for the same sha are branches
            //    landing on this commit. Close them.
            var incoming: [Int] = []
            for (i, waiting) in lanes.enumerated()
            where i != lane && waiting == commit.sha {
                incoming.append(i)
                lanes[i] = nil
            }

            // 3. Hand the lane to the first parent; give every extra
            //    parent a lane of its own.
            var outgoing: [Int] = []
            if let first = commit.parents.first {
                lanes[lane] = first
            } else {
                // Root commit — the line ends here.
                lanes[lane] = nil
            }
            for parent in commit.parents.dropFirst() {
                // A parent already being waited for needs no new lane;
                // the existing one will collect it.
                if let existing = lanes.firstIndex(of: parent) {
                    outgoing.append(existing)
                } else {
                    outgoing.append(allocate(&lanes, for: parent))
                }
            }

            trimTrailingFree(&lanes)

            rows.append(
                GitGraphRow(
                    commit: commit,
                    lane: lane,
                    lanesAbove: above,
                    lanesBelow: occupied(lanes),
                    incoming: incoming,
                    outgoing: outgoing
                )
            )
        }
        return rows
    }

    /// Leftmost free slot, or a new one on the right.
    private static func allocate(_ lanes: inout [String?], for sha: String) -> Int {
        if let free = lanes.firstIndex(where: { $0 == nil }) {
            lanes[free] = sha
            return free
        }
        lanes.append(sha)
        return lanes.count - 1
    }

    private static func occupied(_ lanes: [String?]) -> [Int] {
        lanes.enumerated().compactMap { $1 == nil ? nil : $0 }
    }

    /// Keeps the lane array from growing forever on a long history —
    /// without this the rendered width would only ever increase.
    private static func trimTrailingFree(_ lanes: inout [String?]) {
        while let last = lanes.last, last == nil { lanes.removeLast() }
    }
}

/// Rail colours, cycled by lane index. Distinct hues at low
/// saturation so eight concurrent branches stay separable without the
/// panel turning into a fruit salad.
enum GitGraphPalette {
    static let colors: [Color] = [
        Color(red: 0.91, green: 0.63, blue: 0.30),  // amber
        Color(red: 0.45, green: 0.70, blue: 0.90),  // blue
        Color(red: 0.62, green: 0.55, blue: 0.88),  // violet
        Color(red: 0.45, green: 0.80, blue: 0.62),  // teal
        Color(red: 0.88, green: 0.52, blue: 0.66),  // pink
        Color(red: 0.80, green: 0.78, blue: 0.42),  // olive
        Color(red: 0.55, green: 0.78, blue: 0.45),  // green
        Color(red: 0.85, green: 0.47, blue: 0.40),  // rust
    ]

    static func color(_ lane: Int) -> Color {
        colors[abs(lane) % colors.count]
    }
}

// MARK: - View

@MainActor
@Observable
final class GitGraphModel {
    private(set) var rows: [GitGraphRow] = []
    private(set) var isLoading = false
    private(set) var loadError: String? = nil
    private(set) var loadedCwd: String? = nil

    /// How many commits are read. The engine gives a thousand at most.
    private(set) var limit = 120
    static let mostCommits = 1000
    /// Older commits than the last row, for "Show More".
    private(set) var hasMore = false

    private var task: Task<Void, Never>?
    @ObservationIgnored private var wanted: String?
    /// Something changed during the reading: read once more after it.
    @ObservationIgnored private var again = false

    func loadMore() {
        guard let loadedCwd, hasMore else { return }
        limit = min(limit * 3, Self.mostCommits)
        refresh(cwd: loadedCwd, force: true)
    }

    func refresh(cwd: String, force: Bool = false) {
        if !force, loadedCwd == cwd, !rows.isEmpty, !isLoading { return }
        if isLoading, wanted == cwd { again = true; return }
        task?.cancel()
        wanted = cwd
        again = false
        isLoading = true
        let limit = limit
        task = Task { @MainActor in
            defer {
                if !Task.isCancelled {
                    isLoading = false
                    if again { refresh(cwd: cwd, force: true) }
                }
            }
            do {
                let res = try await FilesService.shared.fetchGraph(
                    cwd: cwd, limit: limit
                )
                guard !Task.isCancelled else { return }
                let commits = res.commits ?? []
                // Lane assignment over 120 commits is cheap, but it is
                // still pure CPU on the main actor for no reason.
                let built = await Task.detached(priority: .userInitiated) {
                    GitGraphLayout.build(commits)
                }.value
                guard !Task.isCancelled else { return }
                // The same rows again draw nothing and keep the scroll place.
                if rows != built { rows = built }
                hasMore = commits.count >= limit && limit < Self.mostCommits
                if loadError != nil { loadError = nil }
                loadedCwd = cwd
            } catch is CancellationError {
                /* project switch raced us */
            } catch {
                // `refresh` cancels the request of another tree, and a
                // cancelled URLSession task arrives as URLError(.cancelled)
                // (NSURLErrorDomain -999), never as CancellationError — so the
                // clause above never caught it and the pane rendered a page of
                // NSError internals for work that was simply superseded
                // (user, 2026-09-10).
                guard !BenignCancellation.matches(error) else { return }
                loadError = ErrorText.plain(error)
            }
        }
    }

    func clear() {
        task?.cancel()
        isLoading = false
        wanted = nil
        rows = []
        hasMore = false
        loadedCwd = nil
        loadError = nil
    }
}

/// The scrollable graph list. Hosted by `SourceControlView` as its
/// bottom section; sized by the caller.
@MainActor struct GitGraphView: View {
    let cwd: String
    var model: GitGraphModel
    /// Nil when no branch is checked out; HEAD is marked then.
    var currentBranch: String?

    private static let rowHeight: CGFloat = 24
    private static let laneWidth: CGFloat = 13
    private static let dotRadius: CGFloat = 3.5

    var body: some View {
        Group {
            if let err = model.loadError {
                PaneNoticeStrip(
                    notice: PaneNotice(kind: .error, text: "Could not load the commit history. \(err)"),
                    actionTitle: "Retry",
                    onAction: { model.refresh(cwd: cwd, force: true) }
                )
            } else if model.rows.isEmpty {
                message(model.isLoading ? "Loading history…" : "No commits yet.")
            } else {
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(model.rows) { row in
                            GitGraphRowView(
                                row: row,
                                refs: GraphRef.ordered(row.commit.refs, remote: row.commit.remoteRefs ?? [], current: currentBranch),
                                laneCount: laneCount,
                                rowHeight: Self.rowHeight,
                                laneWidth: Self.laneWidth,
                                dotRadius: Self.dotRadius
                            )
                        }
                        if model.hasMore {
                            Button("Show More Commits") { model.loadMore() }
                                .rowChip(.neutral)
                                .disabled(model.isLoading)
                                .frame(height: Self.rowHeight)
                        } else if model.rows.count >= GitGraphModel.mostCommits {
                            message("These are the newest \(GitGraphModel.mostCommits) commits.")
                        }
                    }
                }
            }
        }
    }

    /// Widest row wins, capped at eight: past that the rail strip
    /// crowds out the subject text, which is the part people read.
    ///
    /// Overflow is a real state, not a theoretical one — 300 commits of
    /// this repo's own history reach lane 8. Rails beyond the cap are
    /// not drawn and the dot CLAMPS to the last rail rather than
    /// disappearing: a slightly misplaced dot still says "a commit is
    /// here", a missing one silently drops a row from the graph.
    private var laneCount: Int {
        let widest = model.rows.reduce(1) { acc, row in
            max(acc, (row.lanesAbove + row.lanesBelow + [row.lane]).max().map { $0 + 1 } ?? 1)
        }
        return min(widest, 8)
    }

    private func message(_ text: String) -> some View {
        Text(text)
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
    }
}

@MainActor private struct GitGraphRowView: View {
    let row: GitGraphRow
    let refs: [GraphRef]
    let laneCount: Int
    let rowHeight: CGFloat
    let laneWidth: CGFloat
    let dotRadius: CGFloat

    @State private var hovering = false

    var body: some View {
        HStack(spacing: 8) {
            rails
            content
        }
        .frame(height: rowHeight)
        .padding(.horizontal, 8)
        .background(hovering ? MarvinTheme.rowHover : Color.clear)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .help(tip)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(spoken)
        .contextMenu {
            Button("Copy SHA") { copy(row.commit.sha) }
            Button("Copy Subject") { copy(row.commit.subject) }
            ForEach(refs) { ref in Button("Copy “\(ref.name)”") { copy(ref.name) } }
        }
    }

    /// A stash has two parents too, and merges nothing.
    private var isMerge: Bool { row.commit.parents.count > 1 && !refs.contains { $0.kind == .stash } }

    /// Every name in full: the row has room for a few.
    private var tip: String {
        let first = "\(row.commit.shortSha) · \(row.commit.author) · \(row.commit.relativeDate)"
        return ([first] + refs.map { "\(Self.says($0.kind)) \($0.name)" }).joined(separator: "\n")
    }

    private var spoken: String {
        ([isMerge ? "Merge: \(row.commit.subject)" : row.commit.subject]
            + refs.map { "\(Self.says($0.kind)) \($0.name)" } + [row.commit.author, row.commit.relativeDate]).joined(separator: ", ")
    }

    private static func says(_ kind: GraphRef.Kind) -> String {
        switch kind {
        case .current: return "Current branch"
        case .detached: return "Checked out, on no branch:"
        case .branch: return "Branch"
        case .remote: return "Remote branch"
        case .tag: return "Tag"
        case .stash: return "Newest"
        }
    }

    /// The lane strip. One `Canvas` for the whole row rather than a
    /// stack of shapes — the merge curves cross lane boundaries, so
    /// there is no per-lane view that could own them.
    private var rails: some View {
        Canvas { ctx, size in
            let mid = size.height / 2
            func x(_ lane: Int) -> CGFloat {
                laneWidth * (CGFloat(lane) + 0.5)
            }

            // Straight segments for every lane passing through.
            for lane in row.lanesAbove where lane < laneCount {
                var path = Path()
                path.move(to: CGPoint(x: x(lane), y: 0))
                path.addLine(to: CGPoint(x: x(lane), y: mid))
                ctx.stroke(path, with: .color(GitGraphPalette.color(lane)), lineWidth: 1.5)
            }
            for lane in row.lanesBelow where lane < laneCount {
                var path = Path()
                path.move(to: CGPoint(x: x(lane), y: mid))
                path.addLine(to: CGPoint(x: x(lane), y: size.height))
                ctx.stroke(path, with: .color(GitGraphPalette.color(lane)), lineWidth: 1.5)
            }

            // Branches merging in: curve from the top edge to the dot.
            for lane in row.incoming where lane < laneCount {
                var path = Path()
                path.move(to: CGPoint(x: x(lane), y: 0))
                path.addQuadCurve(
                    to: CGPoint(x: x(row.lane), y: mid),
                    control: CGPoint(x: x(lane), y: mid)
                )
                ctx.stroke(path, with: .color(GitGraphPalette.color(lane)), lineWidth: 1.5)
            }

            // Extra parents: curve from the dot down into their lane.
            for lane in row.outgoing where lane < laneCount && lane != row.lane {
                var path = Path()
                path.move(to: CGPoint(x: x(row.lane), y: mid))
                path.addQuadCurve(
                    to: CGPoint(x: x(lane), y: size.height),
                    control: CGPoint(x: x(lane), y: mid)
                )
                ctx.stroke(path, with: .color(GitGraphPalette.color(lane)), lineWidth: 1.5)
            }

            // The commit dot. A merge is drawn hollow so the two
            // shapes are distinguishable at a glance without colour.
            let centre = CGPoint(x: x(min(row.lane, laneCount - 1)), y: mid)
            let rect = CGRect(
                x: centre.x - dotRadius,
                y: centre.y - dotRadius,
                width: dotRadius * 2,
                height: dotRadius * 2
            )
            let colour = GitGraphPalette.color(row.lane)
            if isMerge {
                ctx.stroke(Path(ellipseIn: rect), with: .color(colour), lineWidth: 1.8)
            } else {
                ctx.fill(Path(ellipseIn: rect), with: .color(colour))
            }
        }
        .frame(width: laneWidth * CGFloat(laneCount))
    }

    /// Ref chips, then the subject, then the author. The chips are the part a
    /// person scans for (which row is the current branch, which is main), so the
    /// others leave first: the author, then the chips after the first ones, then
    /// the subject. A name is cut in the middle only when it is alone and too long.
    private var content: some View {
        ViewThatFits(in: .horizontal) {
            contentRow(chips: 3, showsAuthor: true)
            contentRow(chips: 3, showsAuthor: false)
            if refs.count > 1 {
                contentRow(chips: 2, showsAuthor: false)
                contentRow(chips: 1, showsAuthor: false)
            }
            contentRow(chips: 1, showsAuthor: false, squeezes: true)
        }
    }

    private func contentRow(chips: Int, showsAuthor: Bool, squeezes: Bool = false) -> some View {
        HStack(spacing: 6) {
            ForEach(refs.prefix(chips)) { ref in
                refChip(ref).fixedSize(horizontal: !squeezes, vertical: false).layoutPriority(2)
            }
            if refs.count > chips {
                Text("+\(refs.count - chips)")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize()
                    .layoutPriority(3)
            }
            if isMerge {
                Image(systemName: "arrow.triangle.merge")
                    .font(.system(size: 9))
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            Text(row.commit.subject)
                .font(MarvinFont.detail)
                .foregroundStyle(isMerge ? MarvinTheme.textMuted : MarvinTheme.textPrimary)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(minWidth: 0, idealWidth: squeezes ? 0 : 60, maxWidth: .infinity, alignment: .leading)
            if showsAuthor || hovering {
                Text(hovering ? row.commit.shortSha : row.commit.author)
                    .font(MarvinFont.detail.monospaced())
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
        }
    }

    /// The checked-out branch, a branch, a remote branch and a tag each read
    /// differently, by symbol and by colour.
    private func refChip(_ ref: GraphRef) -> some View {
        let (symbol, tint): (String, Color) = switch ref.kind {
        case .current: ("checkmark", .accentColor)
        case .detached: ("smallcircle.filled.circle", .accentColor)
        case .branch: ("arrow.triangle.branch", GitDecorationColor.added)
        case .remote: ("cloud.fill", GitGraphPalette.color(1))
        case .tag: ("tag.fill", GitDecorationColor.modified)
        case .stash: ("tray.full", MarvinTheme.textMuted)
        }
        return HStack(spacing: 3) {
            Image(systemName: symbol).font(.system(size: 9))
            Text(ref.name)
                .font(MarvinFont.detail.weight(ref.kind == .current ? .semibold : .medium))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .foregroundStyle(MarvinTheme.onWash(tint))
        .padding(.horizontal, 5)
        .padding(.vertical, 1)
        .background(Capsule().fill(tint.opacity(ref.kind == .current ? 0.26 : 0.14)))
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}
