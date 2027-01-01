// LiveCheckSourceControl — the Source Control pane in the real main window,
// against a real engine and a repository made up here, while plain git works on
// that repository from outside.
//
//   scripts/source-control-check.sh [folder for the pictures]
//
// The repository has the size at which the pane was once wrong: 71 commits ahead
// of its upstream, 4,900 untracked files, 150 changed, 60 stashes, 60 branches
// with merges, five linked worktrees.

import AppKit
import MARVINLogic
import SwiftUI

extension LiveCheck {
    func sourceControl(engine: String, claude: String) async {
        let settings = UserDefaults.standard, name = ProcessInfo.processInfo.processName
        let before = settings.persistentDomain(forName: name) ?? [:]
        settings.setPersistentDomain([:], forName: name)
        defer { settings.setPersistentDomain(before, forName: name) }
        let env = ProcessInfo.processInfo.environment
        if let world = env["MARVIN_LIVE_WORLD"] { return await atSize(world, minutes: (Double(env["MARVIN_LIVE_SECONDS"] ?? "") ?? 600) / 60) }
        await check("a repository of the size that went wrong") { try await makeRepository() }
        guard !project.isEmpty else { return }
        do {
            let window = try await mainWindow(width: 2560, height: 1319)
            defer { SurfaceSnapshot.discard(window) }
            showOwnersCase()
            // SwiftUI builds its accessibility tree once something asks for it.
            NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
            BranchService.shared.isInFront = { true }
            // A new project is asked for its rules first.
            await check("the first question of a project is answered") {
                try await press("Start", window)
                try await until("the sheet to go") { window.attachedSheet == nil }
            }
            await check("the column fits its place, whatever pane it shows") { try await columnFits(window) }
            await check("what git does outside is on screen in seconds") { try await outside(window) }
            await check("a commit from an old state commits nothing, and one into an open merge asks") { try await oldState(window) }
            await check("Sync pulls and pushes") { try await sync(window) }
            await check("without an engine, old numbers do not look current") { try await noEngine(window, engine: engine, claude: claude) }
            await check("older commits are reachable") { try await olderCommits(window) }
        } catch { await check("the main window") { throw error } }
    }

    // MARK: - The repository

    private func makeRepository() async throws {
        try write("work/.gitignore", ".marvin/\n")
        try await shell("git init -q -b main \"$1\"", work)
        // Before the worktrees: the engine makes the project's own folder, and takes none that it did not make.
        try await ProjectsService.shared.addProject(workDir: work, name: "Sample")
        for n in 0..<200 { try write("work/src/part\(n % 20)/file\(n).txt", "line one\nline two\n") }
        let script = """
        set -e
        cd "$1"
        export GIT_AUTHOR_NAME=Test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=Test GIT_COMMITTER_EMAIL=test@example.com
        git config user.name Test; git config user.email test@example.com; git config gc.auto 0
        git add -A; git commit -qm "First commit"; git tag v0.1
        git init -q --bare ../upstream.git; git remote add origin ../upstream.git; git push -q -u origin main
        for n in $(seq 1 200); do git commit -q --allow-empty -m "Long ago $n"; done; git push -q
        # 71 ahead: 30 merges of one commit each are 60, and 11 plain ones.
        for n in $(seq 1 30); do
          git checkout -q -b feature/topic-$n; echo "topic $n" > topics-$n.txt; git add topics-$n.txt; git commit -qm "Topic $n"
          git checkout -q main; git merge -q --no-ff -m "Merge branch 'feature/topic-$n'" feature/topic-$n
        done
        for n in $(seq 1 11); do echo "$n" > plain.txt; git add plain.txt; git commit -qm "Plain change $n"; done
        for n in $(seq 1 30); do git branch open/idea-$n main~$n; done
        for n in $(seq 1 60); do echo "stash $n" >> plain.txt; git stash push -q -m "Put aside $n"; done
        for n in 1 2 3 4 5; do git worktree add -q -b marvin/tab/t$n .marvin/worktrees/tab-t$n main; done
        for n in $(seq 0 149); do echo "changed" >> src/part$((n % 20))/file$n.txt; done
        for n in $(seq 0 85); do echo src/part$((n % 20))/file$n.txt; done | git add --pathspec-from-file=-
        for d in $(seq 0 19); do for f in $(seq 1 245); do : > src/part$d/new$f.txt; done; done
        """
        try await shell(script, work)
        try await until("the project") { ProjectsService.shared.activeProjectId != nil }
        project = ProjectsService.shared.activeProjectId ?? ""
        let status = try await FilesService.shared.fetchGitStatus(cwd: work)
        try need(status.branch?.ahead == 71, "\(String(describing: status.branch))")
    }

    /// Off the main thread, so that the window goes on.
    @discardableResult
    func shell(_ script: String, _ arguments: String...) async throws -> String {
        let run = Process(), out = Pipe()
        run.executableURL = URL(fileURLWithPath: "/bin/bash")
        run.arguments = ["-c", script, "check"] + arguments
        run.standardOutput = out
        run.standardError = out
        try run.run()
        let said = await Task.detached {
            let said = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            run.waitUntilExit()
            return said
        }.value
        try need(run.terminationStatus == 0, "the script ended with \(run.terminationStatus): \(said.suffix(600))")
        return said
    }

    // MARK: - The column's height

    /// A tab that is to have a worktree and has none yet: the pane shows the project's checkout and says so.
    private func showOwnersCase() {
        let bridge = MarvinBridge.shared, registry = SessionRegistry.shared
        UserDefaults.standard.set(["group.changes", "group.staged", "group.untracked", "section.history", "section.stashes", "worktrees.spent"],
                                  forKey: "marvin.sourceControl.collapsed.v1")
        registry.start(projectId: project)
        registry.openTab("made-up-tab")
        // A long name: the strip that says it wraps, and what wraps was measured one letter wide.
        registry.reconcileTabs(with: [SessionSummary(sessionId: "made-up-tab", updatedAt: "", bytes: 0,
                                                     firstUserMessage: "Tidy the made-up ledger and its three exporters", turnCount: 1)])
        registry.noteTree(id: "made-up-tab", tree: SessionTreeWire(mode: .worktree))
        bridge.setActiveMarvinSession("made-up-tab")
    }

    private func columnFits(_ window: NSWindow) async throws {
        let bridge = MarvinBridge.shared
        var wrong: [String] = []
        func look(_ when: String) async throws {
            try await Task.sleep(for: .seconds(1))
            let got = try column(in: window)
            // The least height that the column asks for, which AppKit makes a constraint.
            let floor = split(in: window)?.arrangedSubviews.first?.fittingSize.height ?? 0
            let line = "\(when): at least \(Int(floor)); top \(Int(got.top)), rail \(Int(got.rail)), bottom \(Int(got.bottom)); the column is \(Int(got.height)) pt in a split of \(Int(got.split)) pt"
            print("      " + line)
            leftPart(window, when)
            if floor > 600 || abs(got.rail - 2) > 1.5 || abs(got.top) > 1 || abs(got.bottom) > 1 { wrong.append(line) }
        }
        for tab in ["files", "search", "sessions", "skills", "plugins", "practice", "sourceControl"] {
            bridge.requestedLeftTab = tab
            try await Task.sleep(for: .seconds(tab == "sourceControl" ? 4 : 1))
            for width in tab == "sourceControl" ? [600, 260, 60, 600] : [600] as [CGFloat] {
                split(in: window)?.setPosition(width, ofDividerAt: 0)
                try await look("\(tab), \(Int(width)) pt wide")
            }
        }
        for (n, present) in [true, false].enumerated() {
            let tree = present ? SessionTreeWire(mode: .worktree) : SessionTreeWire(mode: .worktree, path: work + "/.marvin/worktrees/gone", branch: "marvin/tab/gone")
            SessionRegistry.shared.noteTree(id: "made-up-tab", tree: tree)
            try await look("source control, strip \(n + 1)")
        }
        for size in [NSSize(width: 1400, height: 700), NSSize(width: 2560, height: 1410), NSSize(width: 2560, height: 1319)] {
            window.setFrame(NSRect(origin: window.frame.origin, size: size), display: true)
            try await look("source control, window \(Int(size.width))x\(Int(size.height))")
        }
        let projects = bridge.projects, active = bridge.activeProjectId
        bridge.applyProjectsLoad(projects: projects, activeId: nil)
        try await Task.sleep(for: .seconds(1))
        bridge.applyProjectsLoad(projects: projects, activeId: active)
        try await Task.sleep(for: .seconds(3))
        SessionRegistry.shared.noteTree(id: "made-up-tab", tree: SessionTreeWire(mode: .worktree))
        bridge.requestedLeftTab = "sourceControl"
        try await look("the project opened again")
        try need(wrong.isEmpty, "\n" + wrong.joined(separator: "\n"))
    }

    // MARK: - Plain git, from outside

    private static let who = "export GIT_AUTHOR_NAME=Other GIT_AUTHOR_EMAIL=o@example.com GIT_COMMITTER_NAME=Other GIT_COMMITTER_EMAIL=o@example.com; cd \"$1\"; "

    /// Runs git and says how long after its end the panel showed `what`.
    private func shows(_ script: String, _ window: NSWindow, _ what: String, within limit: Double = 5, at place: String? = nil, _ there: @escaping ([String]) -> Bool) async throws {
        try await shell(Self.who + script, place ?? work)
        let began = Date()
        var said: [String] = []
        while true {
            said = texts(window)
            if there(said) { break }
            try need(Date().timeIntervalSince(began) < 30, "never shown: \(what). There is: \(said.joined(separator: " | ").prefix(1500))")
            try await Task.sleep(for: .milliseconds(50))
        }
        let took = Date().timeIntervalSince(began)
        print(String(format: "      %.1f s  %@", took, what))
        try need(took <= limit, "\(what) took \(took) s")
    }

    private func outside(_ window: NSWindow) async throws {
        try await untilSeen("the panel", window) { self.texts(window).contains("Commit 86") }
        try await untilSeen("the branches", window) { self.texts(window).contains { $0.hasPrefix("Merge: Merge branch") } }
        await pictures(window, "panel, before")
        try await shows("git commit -qm 'Made outside'", window, "a commit: nothing staged, 72 ahead, the commit in the graph") {
            $0.contains("Sync — pull 0 and push 72") && !$0.contains("Commit 86") && $0.contains { $0.hasPrefix("Made outside, Current branch main") }
        }
        try await shows("git add src/part10/file110.txt", window, "a file staged") { $0.contains("Commit 1") }
        try await shows("git stash push -q -m 'Outside stash' -- src/part11/file111.txt", window, "a stash") { $0.contains("Stashes, 61") }
        try await shows("git -C .marvin/worktrees/tab-t1 commit -q --allow-empty -m 'Late in a tab'", window, "a commit in a tab's worktree, in the graph") {
            $0.contains { $0.hasPrefix("Late in a tab, Branch marvin/tab/t1") }
        }
        try await shows("git commit -qm 'Before the merge'; git merge -q --no-ff -m 'Merged outside' marvin/tab/t1", window, "a merge") {
            $0.contains { $0.hasPrefix("Merge: Merged outside, Current branch main") } && $0.contains("Sync — pull 0 and push 75")
        }
        try await shows("git switch -q -c other", window, "another branch, in the title bar too") { said in
            said.contains { $0.hasPrefix("Merge: Merged outside, Current branch other") } && MarvinBridge.shared.branch == "other"
        }
        try await shows("git switch -q main; git branch -D other -q", window, "back, and that branch gone") { said in
            !said.contains { $0.contains("other") && $0.hasPrefix("Merge") } && MarvinBridge.shared.branch == "main"
        }
        try await shows("echo new > src/part0/brand-new.txt", window, "a written file", within: 17) { $0.contains("Untracked, 4901 files, collapsed") }
        leftPart(window, "panel, after")
    }

    private func messageField(_ window: NSWindow) throws -> NSTextField {
        func fields(_ view: NSView) -> [NSTextField] { (view as? NSTextField).map { [$0] } ?? view.subviews.flatMap(fields) }
        return try some(window.contentView.flatMap { fields($0).first { ($0.placeholderString ?? $0.placeholderAttributedString?.string ?? "").hasPrefix("Commit message") } }, "the message field")
    }

    private func enter(_ text: String, _ window: NSWindow) throws {
        let field = try messageField(window)
        window.makeFirstResponder(field)
        let editor = try some(field.currentEditor() as? NSTextView, "its editor")
        editor.insertText(text, replacementRange: NSRange(location: 0, length: (editor.string as NSString).length))
    }

    /// The state at three widths, light and dark.
    private func pictures(_ window: NSWindow, _ name: String) async {
        let appearance = window.appearance
        for look in [NSAppearance.Name.aqua, .darkAqua] {
            window.appearance = NSAppearance(named: look)
            for width in [260, 420, 600] as [CGFloat] {
                split(in: window)?.setPosition(width, ofDividerAt: 0)
                try? await Task.sleep(for: .milliseconds(600))
                leftPart(window, "\(name), \(look == .aqua ? "light" : "dark"), \(Int(width))")
            }
        }
        window.appearance = appearance
    }

    private func head() async throws -> String { try await shell("cd \"$1\"; git log -1 --format='%s|%P'", work).trimmingCharacters(in: .newlines) }

    /// At once: the panel must still show the old state. The prominent button is AppKit's,
    /// without a name of its own but with its text inside.
    private func pressNow(_ label: String, _ window: NSWindow) throws {
        let all = SidebarSnapshot.elements(in: window.attachedSheet ?? window, withTexts: true).filter { $0.label == label }
        var node = try some(all.last, "“\(label)”").node
        while (node.accessibilityRole?() ?? nil) != .button, let parent = (node.accessibilityParent?() ?? nil) as? NSObject { node = parent }
        if let button = node as? NSButton ?? (node as? NSCell)?.controlView as? NSButton {
            try need(button.isEnabled, "“\(label)” is off")
            return button.performClick(nil)
        }
        try need(node.accessibilityPerformPress?() == true, "“\(label)” takes no press")
    }

    /// Once the button is there and on.
    private func pressWhenOn(_ label: String, _ window: NSWindow) async throws {
        try await untilSeen("“\(label)”", window) { self.texts(window).contains(label) }
        try await Task.sleep(for: .seconds(1.5))
        try pressNow(label, window)
    }

    private func oldState(_ window: NSWindow) async throws {
        try await shell(Self.who + "git add src/part12/file112.txt; git -C .marvin/worktrees/tab-t2 commit -q --allow-empty -m 'For the open merge'", work)
        try await untilSeen("one staged file", window) { self.texts(window).contains("Commit 1") }
        try enter("Mine", window)
        try await Task.sleep(for: .seconds(1))
        let before = try await head()
        try await shell(Self.who + "git add src/part13/file113.txt", work)
        try pressNow("Commit 1", window)
        try await untilSeen("why nothing was committed", window) { self.texts(window).contains { $0.contains("Nothing was committed") } }
        try need(try await head() == before, "something was committed")
        try await untilSeen("the state as it is", window) { self.texts(window).contains("Commit 2") }
        let kept = try messageField(window).stringValue
        try need(kept == "Mine", "the message is “\(kept)”")
        await pictures(window, "refused, old state")

        // The index goes into the merge as it is; git allows it when the merge does not touch those files.
        try await shell(Self.who + "git commit -qm 'Two more'; git merge -q --no-ff --no-commit marvin/tab/t2; git add src/part14/file114.txt", work)
        try await untilSeen("the open merge", window) { self.texts(window).contains { $0.hasPrefix("A merge is open here") } && self.texts(window).contains("Commit 1") }
        await pictures(window, "open merge")
        let open = try await head()
        try await pressWhenOn("Commit 1", window)
        try await untilSeen("the question", window) { window.attachedSheet != nil && self.texts(window).contains { $0.contains("a merge is open in this checkout") } }
        try need(try await head() == open, "committed before the answer")
        try await press("Cancel", window)
        try await until("the sheet to go") { window.attachedSheet == nil }
        try need(try await head() == open, "Cancel committed")
        try await pressWhenOn("Commit 1", window)
        try await untilSeen("the question again", window) { window.attachedSheet != nil }
        try await press("Commit", window, last: true)
        try await until("the merge commit") { try await self.head().hasPrefix("Mine|") }
        let made = try await head()
        try need(made.split(separator: " ").count == 2, "not a merge: \(made)")
        try await untilSeen("no open merge", window) { !self.texts(window).contains { $0.hasPrefix("A merge is open here") } }
    }

    private func level() async throws -> Bool {
        let ends = try await shell("cd \"$1\"; git rev-parse main; git -C ../upstream.git rev-parse main", work).split(separator: "\n")
        return Set(ends).count == 1
    }

    /// The same from the panel's button and from the status bar's.
    private func sync(_ window: NSWindow) async throws {
        func asks(_ title: String) async throws {
            try await untilSeen(title, window) { window.attachedSheet != nil && self.texts(window).contains(title) }
            try await Task.sleep(for: .seconds(1))
            leftPart(window.attachedSheet ?? window, "sync asks")
        }
        func answered() async throws { try await until("the sheet to go") { window.attachedSheet == nil } }
        for (from, button) in [("panel", "Sync — pull"), ("status bar", "Sync")] {
            func click() async throws {
                try await until("the button of the \(from)") { self.elements(window).contains { from == "panel" ? $0.label.hasPrefix(button) : $0.label == button } }
                let found = elements(window).last { from == "panel" ? $0.label.hasPrefix(button) : $0.label == button }
                try need(found?.node.accessibilityPerformPress?() == true, "“\(button)” takes no press")
            }
            try await shell(Self.who + "git commit -q --allow-empty -m 'For the \(from)'; echo x >> src/part16/file116.txt", work)
            try await until("the \(from) to know of it") { try await !self.level() && MarvinBridge.shared.branchAhead > 0 }
            try await Task.sleep(for: .seconds(3))
            try await click()
            try await untilSeen("why a tree with changes is not synced, \(from)", window) { self.texts(window).contains { $0.contains("uncommitted changes") } }
            try need(!texts(window).contains { $0.hasPrefix("Push ") && $0.hasSuffix("to origin?") }, "asked all the same")
            if from == "panel" { leftPart(window, "sync, with changes") }
            if from == "status bar" { try await press("OK", window); try await answered() }
            try await shell(Self.who + "git stash push -q -u -m 'Everything'", work)
            try await untilSeen("a clean tree", window) { self.texts(window).contains { $0.hasPrefix("Working tree clean") } }

            let ahead = try await shell("cd \"$1\"; git rev-list --count origin/main..main", work).trimmingCharacters(in: .newlines)
            func title(_ n: Int) -> String { "Push \(n == 1 ? "1 commit" : "\(n) commits") of main to origin?" }
            let n = try some(Int(ahead), "how many commits are ahead")
            try await click()
            try await asks(title(n))
            try need(!(try await level()), "pushed before the answer")
            try await press("Cancel", window)
            try await answered()
            try await Task.sleep(for: .seconds(2))
            try need(!(try await level()), "Cancel pushed")

            // A commit that comes while the question stands was not asked about.
            try await click()
            try await asks(title(n))
            try await shell(Self.who + "git commit -q --allow-empty -m 'Came in between'", work)
            try await press("Push", window, last: true)
            try await untilSeen("why nothing was pushed", window) { self.texts(window).contains { $0.contains("changed since you were asked") } }
            try need(!(try await level()), "pushed a commit that nobody was asked about")
            if from == "status bar" { try await press("OK", window); try await answered() }

            try await click()
            try await asks(title(n + 1))
            try await press("Push", window, last: true)
            try await until("the pushed branch") { try await self.level() }
            print("      \(from): refused with changes, asked, Cancel pushed nothing, Push pushed \(n + 1)")
            try await untilSeen("level with the upstream", window) { self.texts(window).contains("Sync — up to date with origin/main") }

            // Another clone pushes: there is something to pull and nothing to ask.
            try await shell(Self.who + """
            rm -rf ../other; git clone -q -b main ../upstream.git ../other; git -C ../other commit -q --allow-empty -m 'From a colleague'; git -C ../other push -q
            git fetch -q
            """, work)
            try await untilSeen("one commit to pull", window) { self.texts(window).contains("Sync — pull 1 and push 0") }
            try await until("the status bar to know it") { MarvinBridge.shared.branchBehind == 1 }
            try await click()
            var asked = false
            try await until("the pulled commit") { asked = asked || window.attachedSheet != nil; return try await self.level() }
            try need(!asked, "asked although it only pulls")
            try await untilSeen("level again", window) { self.texts(window).contains("Sync — up to date with origin/main") }
            try await shell(Self.who + "git stash pop -q --index", work)
        }
    }

    private func noEngine(_ window: NSWindow, engine: String, claude: String) async throws {
        try await shell(Self.who + "git reset -q", work)
        try await untilSeen("nothing staged", window) { !self.texts(window).contains { $0.hasPrefix("Staged,") } }
        stop()
        try await shell(Self.who + "git add src/part15/file115.txt", work)
        try await untilSeen("that it is old", window) { self.texts(window).contains { $0.hasPrefix("Could not read git status. This is the state of") } }
        await pictures(window, "no engine")
        try await start(engine: engine, claude: claude)
        try await untilSeen("the state as it is", window) { self.texts(window).contains("Commit 1") && !self.texts(window).contains { $0.hasPrefix("Could not read git status") } }
    }

    private func olderCommits(_ window: NSWindow) async throws {
        // High enough for every row: a list shows VoiceOver what it has drawn.
        let frame = window.frame
        window.setFrame(NSRect(x: frame.minX, y: frame.minY, width: frame.width, height: 9_000), display: true)
        defer { window.setFrame(frame, display: true) }
        try await untilSeen("the end of the first 120", window) { self.texts(window).contains("Show More Commits") }
        try need(!texts(window).contains { $0.hasPrefix("First commit") }, "all commits are there already")
        try await press("Show More Commits", window)
        try await untilSeen("the first commit", window) { self.texts(window).contains { $0.hasPrefix("First commit") } }
    }

    // MARK: - What it costs

    /// Processor seconds of a process and of the children it has waited for.
    private func processor(_ pid: pid_t) -> (own: Double, children: Double) {
        var usage = rusage_info_v2()
        let done = withUnsafeMutablePointer(to: &usage) { p in
            p.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V2, $0) }
        }
        guard done == 0 else { return (0, 0) }
        var base = mach_timebase_info_data_t()
        mach_timebase_info(&base)
        let second = 1e9 * Double(base.denom) / Double(base.numer)
        return (Double(usage.ri_user_time + usage.ri_system_time) / second, Double(usage.ri_child_user_time + usage.ri_child_system_time) / second)
    }

    /// A project of the owner's size (`rust/bench/impact.py world`), with tabs that build in it all the time.
    func atSize(_ world: String, minutes: Double) async {
        await check("a large project opens") {
            project = ""
            try await ProjectsService.shared.addProject(workDir: world, name: "Large")
            try await until("the project") { MarvinBridge.shared.projectWorkDir == world || ProjectsService.shared.activeProjectId != nil }
            project = ProjectsService.shared.activeProjectId ?? ""
        }
        guard !project.isEmpty else { return }
        do {
            let window = try await mainWindow(width: 2560, height: 1319)
            defer { SurfaceSnapshot.discard(window) }
            showOwnersCase()
            NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
            BranchService.shared.isInFront = { true }
            await check("its panel") {
                try await press("Start", window)
                try await until("the sheet to go") { window.attachedSheet == nil }
                MarvinBridge.shared.requestedLeftTab = "sourceControl"
                try await untilSeen("the branches", window) { self.texts(window).contains("Branches and Merges") && self.texts(window).contains { $0.hasPrefix("Untracked") } }
                leftPart(window, "large project")
            }
            await check("a commit from outside, in the large project") {
                // A project used before still shows the commits of that time.
                let run = Int(Date().timeIntervalSince1970)
                for n in 1...3 { try await shows("git commit -q --allow-empty -m 'Outside \(run)-\(n)'", window, "a commit", at: world) { $0.contains { $0.hasPrefix("Outside \(run)-\(n),") } } }
            }
            await check("nothing happens: nothing is read") {
                try need(try await costs("idle, app in front", world, minutes: minutes) == 0, "the panel read all the same")
            }
            BranchService.shared.isInFront = { false }
            await check("the same while another app is in front") {
                try need(try await costs("idle, app behind", world, minutes: minutes / 5) == 0, "the panel read all the same")
            }
            BranchService.shared.isInFront = { true }
            await check("five tabs build: nothing is read") {
                try need(try await costs("writes nobody commits", world, minutes: minutes / 2, writing: Self.builds) == 0, "the panel read all the same")
            }
            await check("files of the checkout are written all the time as well") {
                let n = try await costs("writes in the checkout too", world, minutes: minutes / 2, writing: Self.builds + "echo $n > \"$tracked\"; ")
                try need(Double(n) <= minutes / 2 * 4 + 2 && n > 0, "\(n) readings")
            }
        } catch { await check("the main window") { throw error } }
    }

    /// One round of what other tabs do: build output, packages, graphs, files and the index of their worktrees.
    private static let builds = """
    for d in graphify-out/cache node_modules/made-up .build/debug target/debug; do mkdir -p $d; echo $n > $d/f$((n % 50)); done; \
    k=0; for t in $trees; do k=$((k + 1)); [ $k -gt 5 ] && break; mkdir -p $t/target/debug; echo $n > $t/target/debug/f$((n % 50)); echo $n > $t/made-up.txt; \
    [ $((n % 25)) = $k ] && git -C $t add made-up.txt; done;
    """

    /// The status requests of the panel in that time; prints what it cost.
    private func costs(_ what: String, _ place: String, minutes: Double, writing: String = "") async throws -> Int {
        // A new folder in the checkout itself would be news.
        if !writing.isEmpty { try await shell("cd \"$1\"; mkdir -p graphify-out/cache node_modules/made-up .build/debug target/debug", place) }
        try await Task.sleep(for: .seconds(40))
        func events() async throws -> String {
            try await shell("top -l 1 -stats command,mem,cpu | awk '$1 == \"fseventsd\" {print $2}'").trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let before = try await events()
        let read = SourceControlModel.readings, app = processor(getpid()), engine = processor(self.engine.processIdentifier)
        let ended = Date().addingTimeInterval(minutes * 60)
        if !writing.isEmpty {
            try await shell("""
            cd "$1"; trees=$(git worktree list --porcelain | sed -n 's/^worktree //p' | tail -n +2); tracked=$(git ls-files server | head -1)
            end=$((SECONDS + $2)); n=0; while [ $SECONDS -lt $end ]; do n=$((n + 1)); \(writing) sleep 0.2; done
            echo "rounds of writes: $n"
            """, place, String(Int(minutes * 60) - 15))
        }
        while Date() < ended { try await Task.sleep(for: .seconds(1)) }
        let readings = SourceControlModel.readings - read
        let app2 = processor(getpid()), engine2 = processor(self.engine.processIdentifier)
        print(String(format: "      %@, %.0f min: %d status requests of the panel, %.1f a minute; processor time a minute: window %.2f s, engine %.2f s, its git %.2f s; fseventsd %@, then %@",
                     what, minutes, readings, Double(readings) / minutes, (app2.own - app.own) / minutes, (engine2.own - engine.own) / minutes,
                     (engine2.children - engine.children) / minutes, before, try await events()))
        // Counted before this: putting the file back is a change of the checkout.
        if !writing.isEmpty {
            try await shell("""
            cd "$1"; git checkout -q -- "$(git ls-files server | head -1)"
            for t in $(git worktree list --porcelain | sed -n 's/^worktree //p' | tail -n +2); do git -C $t reset -q; rm -rf $t/made-up.txt $t/target; done
            """, place)
        }
        return readings
    }

    // MARK: - The window

    func mainWindow(width: CGFloat, height: CGFloat) async throws -> NSWindow {
        let health = HealthMonitor()
        await health.refreshNow()
        let host = NSHostingView(rootView: ContentView().environment(health).environment(MarvinBridge.shared))
        host.sizingOptions = []
        let window = CheckWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                                 styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.toolbar = NSToolbar(identifier: "source-control")
        window.toolbarStyle = .unified
        window.contentView = host
        window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: height), display: true)
        window.orderFront(nil)
        try await Task.sleep(for: .seconds(1))
        return window
    }

    /// The left part of the window, as it is drawn.
    func leftPart(_ window: NSWindow, _ name: String) {
        guard let folder = ProcessInfo.processInfo.environment["MARVIN_LIVE_PICTURES"], let view = window.contentView else { return }
        view.layoutSubtreeIfNeeded()
        let part = NSRect(x: 0, y: 0, width: min(700, view.bounds.width), height: view.bounds.height)
        guard let image = view.bitmapImageRepForCachingDisplay(in: part) else { return }
        view.cacheDisplay(in: part, to: image)
        let file = name.replacingOccurrences(of: " ", with: "-").replacingOccurrences(of: ",", with: "")
        try? image.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(file).png"))
    }

    private func split(in window: NSWindow) -> NSSplitView? {
        func find(_ view: NSView) -> NSSplitView? {
            if let split = view as? NSSplitView { return split }
            for v in view.subviews { if let found = find(v) { return found } }
            return nil
        }
        return window.contentView.flatMap(find)
    }

    /// Distances from the edges of the split view's place, downwards; 0 is right for the column,
    /// 2 for the first icon of the rail.
    private func column(in window: NSWindow) throws -> (top: CGFloat, rail: CGFloat, bottom: CGFloat, height: CGFloat, split: CGFloat) {
        let split = try some(split(in: window), "the split view")
        let first = try some(split.arrangedSubviews.first, "the left column")
        func hits(_ view: NSView) -> [NSView] { (view is TooltipHitLayer.HitView ? [view] : []) + view.subviews.flatMap(hits) }
        func hosting(_ view: NSView) -> NSView? {
            if String(describing: type(of: view)).contains("Hosting") { return view }
            for v in view.subviews { if let found = hosting(v) { return found } }
            return nil
        }
        let place = window.contentLayoutRect
        let column = (hosting(first) ?? first)
        let frame = column.convert(column.bounds, to: nil)
        let icon = try some(hits(first).map { $0.convert($0.bounds, to: nil).maxY }.max(), "the rail's first icon")
        let area = split.convert(split.bounds, to: nil)
        let top = min(place.maxY, area.maxY)
        return (top - min(frame.maxY, place.maxY), top - icon, frame.minY - area.minY, frame.height, area.height)
    }
}
