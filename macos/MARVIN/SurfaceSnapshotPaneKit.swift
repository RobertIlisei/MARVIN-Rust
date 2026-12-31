// SurfaceSnapshotPaneKit — realistic loads for the pane standard (kit agent,
// 2026-11-25). Dev-only, inert unless the snapshot harness runs.
//
// The stock fixtures show a pane with six rows. The standard is about what a
// pane looks like with forty-four skills, eighty catalog plugins and a ledger
// of findings, and about its empty and error states, so these generate them.
// Every name is invented and neutral (Golden Rule 6).
//
//     MARVIN_PORT=39031 MARVIN_SNAPSHOT_VIEW=all MARVIN_SNAPSHOT_OUT=/tmp/panes .build/debug/MARVIN
//
// renders `panekit-*` along with every other surface; `list` names them.

import AppKit
import MARVINLogic
import SwiftUI

enum PaneKitFixtures {
    /// `many` is 200 entries, some with names no list can show whole.
    enum Scenario { case dozens, one, many, empty, error }

    /// Set from the main thread before a surface renders, read from the
    /// stand-in sidecar's queue while it does; the two never overlap.
    nonisolated(unsafe) static var skills: Scenario = .dozens
    nonisolated(unsafe) static var plugins: Scenario = .dozens
    nonisolated(unsafe) static var practice: Scenario = .dozens
    /// The rule set the project works with, and whether its files are damaged.
    nonisolated(unsafe) static var practiceSet = "own"
    nonisolated(unsafe) static var practiceDamaged = false
    /// An engine that does not send the rule's text with a finding.
    nonisolated(unsafe) static var practiceUntold = false
    /// The switch of the rule set in the sheet ends the review before a commit.
    nonisolated(unsafe) static var practiceEndsReview = false

    /// The sidecar's answer for a path this file owns, or nil to let the stock
    /// fixtures answer. `SurfaceRoutesMore.handle` asks first.
    static func response(path: String) -> FixtureSidecar.Response? {
        switch path {
        case "/api/skills": return answer(skills, dozens: skillsJSON(names: names(skills, skillNames)), empty: emptySkills)
        case "/api/plugins": return answer(plugins, dozens: pluginsJSON(names: names(plugins, pluginNames)), empty: #"{"plugins":[],"catalog":[]}"#)
        case "/api/practice": return answer(practice, dozens: practiceJSON(), empty: emptyPractice)
        case "/api/practice/set": return .json(practiceSwitch())
        default: return nil
        }
    }

    private static func answer(_ s: Scenario, dozens: String, empty: String) -> FixtureSidecar.Response {
        switch s {
        case .dozens, .one, .many: return .json(dozens)
        case .empty: return .json(empty)
        case .error: return .json(#"{"error":"The sidecar could not read ~/.claude/skills."}"#, status: 500)
        }
    }

    private static func names(_ s: Scenario, _ base: [String]) -> [String] {
        switch s {
        case .one: return [base[1]]
        case .many: return (0..<200).map { i in
            let name = "\(base[i % base.count])-\(i + 1)"
            return i % 9 == 0 ? "\(name)-with-a-name-that-is-far-too-long-for-any-column" : name
        }
        default: return base
        }
    }

    // MARK: Skills

    private static let skillNames = [
        "accessibility-audit", "api-design-review", "changelog-writer", "code-explainer", "csv-cleaner",
        "db-migration-checklist", "dependency-upgrade", "docker-compose-help", "e2e-test-writer", "error-budget-report",
        "figma-handoff", "git-bisect-guide", "graphify", "i18n-extractor", "incident-postmortem", "json-schema-author",
        "k8s-manifest-lint", "log-triage", "markdown-linter", "metrics-dashboard", "oauth-flow-debug", "openapi-diff",
        "pdf-extract", "perf-profiling", "pr-review", "regex-builder", "release-notes", "rollback-plan", "security-audit",
        "slide-builder", "spreadsheet-tools", "sql-optimizer", "storybook-stories", "systematic-debugging",
        "tailwind-conventions", "terraform-plan-review", "test-driven-development", "threat-model", "typescript-strictness",
        "vitest-patterns", "web-vitals-check", "xlsx-recipes", "yaml-validator", "zod-schema-gen",
    ]

    private static let skillBlurbs = [
        "Review HTTP route handlers for naming, status codes, validation and error shape.",
        "Walk a page against the WCAG checklist and report each failure with its selector.",
        "Draft release notes from merged branches using this repository's changelog format.",
        "Explain an unfamiliar function: what it does, who calls it, what breaks if it changes.",
        "Read, clean and write tabular files; preserves quoting and encodings.",
        "Steps to run before and after a database migration, with a rollback for each.",
        "Plan a dependency upgrade: breaking changes, codemods, and the order to land them.",
        "Write the failing test first, then the smallest change that makes it pass.",
        "Find the root cause before proposing a fix. Four phases, no guessing.",
        "Compose a static poster or card layout from a brief and a palette.",
        "", ">",
    ]

    static func skillsJSON(names skillNames: [String]) -> String {
        var user: [String] = []
        var active: [String] = []
        for (i, name) in skillNames.enumerated() {
            let blurb = name == "api-design-review"
                ? "Review an HTTP or RPC interface before it ships: names, status codes, paging, errors and versioning. Use it when a route is added or changed, and before a public endpoint is released. It reports what would break a client and suggests the smallest fix."
                : skillBlurbs[(i * 7 + i / 3) % skillBlurbs.count]
            let hard = #"{"blocked":false,"reason":"The file has no description, so MARVIN reads its first lines instead."}"#
            let updatable = i % 3 != 0
            let source = updatable
                ? #"{"url":"https://github.com/example-org/skills/tree/main/skills/\#(name)","marketplace":null,"plugin":null,"installedAt":"2026-08-12T09:14:03Z","lastUpdated":"2026-10-0\#(1 + i % 9)T17:40:55Z","updatable":true}"#
                : "null"
            user.append(#"{"name":"\#(name)","description":"\#(blurb)","path":"/tmp/demo/.claude/skills/\#(name)/SKILL.md","source":\#(source),"loadIssue":\#(name == "csv-cleaner" ? hard : "null")}"#)
            if i % 3 == 1 { active.append("\"\(name)\"") }
        }
        let local = skillNames.count == 1 ? [] : [
            #"{"name":"release-notes-local","description":"Draft release notes from merged branches using this repository's changelog format.","path":"/tmp/demo/Atlas/.marvin/skills/release-notes-local/SKILL.md","shadowsUserGlobal":false,"source":null,"loadIssue":null}"#,
            #"{"name":"migration-checklist","description":"","path":"/tmp/demo/Atlas/.marvin/skills/migration-checklist/SKILL.md","shadowsUserGlobal":false,"source":null,"loadIssue":{"blocked":true,"reason":"frontmatter has no `description:` — the loader requires it and skips the file without it, so MARVIN cannot invoke this skill."}}"#,
        ]
        return #"""
        {"fingerprint":{"tags":["typescript","nextjs","react","vitest","swift","swiftui","macos","git"],"detectedAt":"2026-10-29T08:12:44Z"},
         "suggestions":[
          {"name":"tailwind-conventions-2","verb":"install","matchedTags":["react","nextjs"],"rationale":"The project uses React with Next.js; this skill keeps utility-class usage consistent.","alreadyInstalled":false,"scope":"user-global"},
          {"name":"swiftui-layout-audit","verb":"build","matchedTags":["swift","swiftui","macos"],"rationale":"A native macOS app with SwiftUI panes would benefit from a project-specific layout checklist.","alreadyInstalled":false,"scope":"project-local"},
          {"name":"api-design-review","verb":"install","matchedTags":["typescript"],"rationale":"Route handlers under src/app/api benefit from a consistent review checklist.","alreadyInstalled":true,"scope":"user-global"}],
         "userGlobal":[\#(user.joined(separator: ","))],
         "projectLocal":[\#(local.joined(separator: ","))],
         "audit":{"decided":false,"skillsMdPath":"/tmp/demo/Atlas/.marvin/skills.md","decisionLine":null},
         "discovered":{"suggestions":[{"name":"route-handler-scaffold","description":"Scaffold a new API route with validation, CSRF guard and a matching test.","rationale":"Eleven route files repeat the same guard and parsing boilerplate.","suggestedBody":"# Route handler scaffold"}],"discoveredAt":"2026-10-28T19:05:12Z","costCents":2,"stale":false},
         "enablement":{"active":[\#(active.joined(separator: ","))],"explicit":true,"core":["graphify"]}}
        """#
    }

    private static let emptySkills = #"""
    {"fingerprint":{"tags":[],"detectedAt":"2026-10-29T08:12:44Z"},"suggestions":[],"userGlobal":[],"projectLocal":[],
     "audit":{"decided":true,"skillsMdPath":"/tmp/demo/Atlas/.marvin/skills.md","decisionLine":"parked 2026-10-01"},"discovered":null,
     "enablement":{"active":[],"explicit":false,"core":[]}}
    """#

    // MARK: Plugins

    private static let pluginNames = [
        "review-suite", "release-helper", "docs-writer", "perf-lab", "db-toolkit", "api-forge", "test-pilot", "design-kit",
        "ops-runbook", "data-notebook", "security-pack", "mobile-bridge",
    ]
    private static let catalogNames = [
        "aws-toolkit", "azure-devops", "bigquery-explorer", "changelog-bot", "cloudflare-pages", "code-tour", "commit-coach",
        "contract-testing", "csv-wizard", "dagger-pipelines", "datadog-notes", "deno-helper", "devcontainer-setup",
        "django-patterns", "elixir-guide", "figma-sync", "firebase-admin", "github-actions-lint", "graphql-schema",
        "helm-charts", "honeycomb-observability", "i18n-pack", "jira-bridge", "jupyter-run", "kafka-inspector",
        "laravel-kit", "linear-sync", "log-parser", "migrations-safe", "monorepo-nx", "nextjs-app-router", "notion-export",
        "openapi-tools", "pagerduty-runbooks", "playwright-pack", "postgres-tuning", "prisma-helper", "pydantic-models",
        "rails-conventions", "react-native-kit", "redis-patterns", "rust-analyzer-tips", "sentry-triage", "slack-digest",
        "snowflake-sql", "spring-boot-kit", "stripe-recipes", "supabase-kit", "svelte-guide", "tailwind-ui", "terraform-docs",
        "typeorm-notes", "vercel-deploy", "vite-config", "vue-composition", "webhook-tester", "wordpress-blocks", "zod-forms",
    ]

    static func pluginsJSON(names pluginNames: [String]) -> String {
        let parts = #"["bin","hooks","language servers","monitors"]"#
        let refused = #"["the whole plugin: its manifest is not a JSON object that MARVIN can read, so its hooks cannot be removed"]"#
        var plugins: [String] = []
        for (i, name) in pluginNames.enumerated() {
            let enabled = i % 2 == 0
            let updatable = i % 3 != 2
            let source = updatable
                ? #"{"url":"https://github.com/example-org/example-marketplace","marketplace":"example-marketplace","plugin":"\#(name)","installedAt":"2026-08-20T10:30:00Z","lastUpdated":"2026-10-05T09:12:41Z","updatable":true}"#
                : "null"
            let desc = i % 5 == 4 ? "" : "Commands, skills and a read-only agent for \(name.replacingOccurrences(of: "-", with: " ")) work."
            plugins.append(#"{"key":"\#(name)@example-marketplace","name":"\#(name)","marketplace":"example-marketplace","author":"\#(i % 4 == 0 ? "Anthropic" : "Northwind Labs")","version":"1.\#(i).0","description":"\#(desc)","skills":["\#(name)-basics","\#(name)-checklist"],"commands":["\#(name)"],"agents":\#(i % 3 == 0 ? #"["reviewer"]"# : "[]"),"hasMcp":\#(i % 4 == 1),"hasHooks":\#(i % 5 == 1),"enabled":\#(enabled),"leftOut":\#(i == 2 ? parts : i == 3 ? refused : "null"),"source":\#(source)}"#)
        }
        var catalog: [String] = []
        for (i, name) in catalogNames.enumerated() {
            catalog.append(#"{"marketplace":"\#(i % 2 == 0 ? "example-marketplace" : "community-tools")","name":"\#(name)","displayName":null,"description":"Helpers for \#(name.replacingOccurrences(of: "-", with: " ")): commands, a skill and examples.","category":"\#(["development", "productivity", "deployment", "database"][i % 4])","author":"\#(i % 5 == 0 ? "Anthropic" : "Example Org")","installed":false}"#)
        }
        return #"{"plugins":[\#(plugins.joined(separator: ","))],"catalog":[\#(catalog.joined(separator: ","))]}"#
    }

    // MARK: Practice

    private static let emptyPractice = #"""
    {"projectId":"tmp-demo-atlas","config":{"enabled":true,"hour":3,"thresholds":{"minSessions":3,"minValue":0.6},"verifyWindow":5,"windowDays":45},
     "sessionsSeen":1,"starters":[],"findings":[],"rules":[],"runs":[],"lastRun":null}
    """#

    static func practiceJSON() -> String {
        let kinds = [
            "ship.unreviewed", "graph.first.skipped", "turn.stalled", "plan.stale", "command.retried", "skill.bypassed:review",
            "scope.met.missing", "cache.recreated", "edit.without.read", "test.skipped", "commit.unscoped", "wakeup.missed",
            "branch.stale", "doc.unlinked", "adr.skipped", "lint.ignored", "secret.suspect", "plan.horizontal",
        ]
        let details = [
            "commit touching deploy/ci.yml with no review skill run this session",
            "9 source files read before the first graph query",
            "turn ended with no question or handoff; user typed continue",
            "4 edits under a plan whose checklist was never updated",
            "same failing command re-run unchanged 3 times",
        ]
        // What the engine says about each kind; one it has no sentence for keeps its id.
        let say = [
            "ship.unreviewed": "Changes to sensitive files, such as CI, credentials or migrations, were committed without a review.",
            "graph.first.skipped": "Many source files were read before the code graph was asked.",
            "turn.stalled": "The assistant stopped without a question, and you had to tell it to go on.",
            "plan.stale": "Files were changed while the plan's checklist stood still.",
            "command.retried": "A failing command was run again without a change.",
            "skill.bypassed:review": "The skill “review” was read by hand instead of being run.",
            "scope.met.missing": "Work ended without saying whether it was finished.",
            "cache.recreated": "One turn had to load a very large context again.",
            "plan.horizontal": "Plans were built layer by layer, so nothing runs before the last step.",
            "ship.reviewed": "Changes to sensitive files were reviewed before the commit.",
            "graph.first.followed": "The code graph was asked before many files were read.",
            "scope.met.present": "Work ended by saying what was finished.",
            "plan.ticked": "The plan's checklist moved along with the work.",
        ]
        let texts = [
            "Run the review skill on the staged changes before you commit a file of CI, credentials or migrations. If the review finds something, repair it first and run it again. Never pass a finding on as “known”; say in the last message which finding stayed open and why.",
            "Ask the code graph before you read more than three source files. Read then only what it points to.",
            "Do not end a turn in the middle of approved steps. Go on, or ask one question.",
        ]
        let plain = [
            "A commit that changes sensitive files waits until a review has run.",
            "Before the fifth source file of a turn, the assistant asks the code graph.",
            "While steps of an approved plan remain, the assistant goes on without asking.",
        ]
        func words(_ kind: String) -> String { say[kind].map { #","say":"\#($0)""# } ?? "" }
        let states = ["proposed", "proposed", "proposed", "active", "regressed", "proposed", "fixed", "observed", "observed", "proposed", "confirmed", "dismissed", "proposed", "observed", "report", "confirmed", "proposed", "regressed"]
        // Times are counted back from the render, so the pane reads "2 hr. ago".
        let ago = { (hours: Double) in SurfaceRoutesMore.iso(hours * 60) }
        var findings: [String] = []
        for (i, k) in kinds.enumerated() {
            let st = states[i]
            let value = max(0.42, 0.93 - Double(i) * 0.027)
            let rule = (st == "active" || st == "regressed") ? #","ruleId":"rule-\#(i)","sessionsAfter":4,"recurrenceAfter":\#(st == "regressed" ? 3 : 0)"# : ""
            let fix = st == "fixed" ? #","fixNote":"plan checklist now ticks itself on commit","sessionsAfter":3,"recurrenceAfter":0"# : ""
            let dis = st == "dismissed" ? #","dismissReason":"flaky network in this sandbox, not a behaviour""# : ""
            let more = k == "cache.recreated"
                ? #","aboutMarvin":true,"places":[],"advice":"A long break in a long session causes this. Start a new tab for a new task.""#
                : #","places":["prompt","nudge","deny","file"],"recommended":"\#(["deny", "nudge", "prompt"][i % 3])""#
            let told = practiceUntold ? "" : #","ruleSay":"\#(plain[i % plain.count])","ruleText":"\#(texts[i % texts.count])","tier":"\#(["deny", "nudge", "prompt"][i % 3])""#
            let covered = k == "graph.first.skipped" ? #","coveredBy":"The assistant asks the code graph before it reads files.""# : ""
            findings.append(#"{"id":"\#(k)"\#(told)\#(covered),"kind":"\#(k)","polarity":"failure","state":"\#(st)","firstSeen":"\#(ago(600))","lastSeen":"\#(ago(Double(3 + i * 2)))","sessions":{"s-\#(i)":{"count":2,"cost":2,"lastAt":"\#(ago(Double(3 + i * 2)))","detail":"\#(details[i % details.count])"}},"distinctSessions":\#(3 + i % 6),"costTotal":\#(7 + i * 3),"rate":0.\#(10 + i),"value":\#(String(format: "%.2f", value)),"unit":"commits","template":\#(k != "cache.recreated")\#(rule)\#(fix)\#(dis)\#(words(k))\#(more)}"#)
        }
        for (i, k) in ["ship.reviewed", "graph.first.followed", "scope.met.present", "tests.first", "plan.ticked"].enumerated() {
            findings.append(#"{"id":"\#(k)","kind":"\#(k)","polarity":"success","state":"practice","firstSeen":"\#(ago(1400))","lastSeen":"\#(ago(Double(2 + i * 5)))","sessions":{"s-a\#(i)":{"count":3,"cost":3,"lastAt":"\#(ago(Double(2 + i * 5)))","detail":"done right"}},"distinctSessions":\#(19 + i * 4),"costTotal":27,"value":0.88,"unit":"commits","template":false\#(words(k))}"#)
        }
        // One rule for each of the first five findings, in their order.
        let mine = [
            ("Review before commit", "Run the review skill before committing CI, auth or release changes."),
            ("Ask the graph before reading files", "Query the knowledge graph first, then open only what it points to."),
            ("End a turn with a question or a handoff", "Never end a turn silently: ask one question, or say what is done."),
            ("Keep the plan checklist current", "Tick each plan step as it lands, before the next commit."),
            ("Change something before a retry", "Do not re-run a failing command unchanged; read the error first."),
        ]
        let own = [
            #","brake":"twice","whenText":"When a commit is made and review has not run in this session.""#,
            #","whenText":"In every turn.""#,
            #","brake":"always","whenText":"When a commit takes a file matching deploy/** and review has not run in this session.""#,
            #","inFile":"AGENTS.md","whenText":"In every turn.""#, "",
        ]
        var rules: [String] = []
        for (i, rule) in mine.enumerated() {
            rules.append(#"{"id":"rule-\#(i)","builtin":false,"fingerprint":"\#(kinds[i])","title":"\#(rule.0)","tier":"\#(["deny", "prompt", "deny", "file", "nudge"][i])","message":"\#(rule.1)"\#(own[i]),"levels":\#([1, 3].contains(i) ? #"["prompt"]"# : #"["deny","nudge","prompt"]"#),"status":"\#(i == 4 ? "retired" : "active")","scope":{"projectId":\#(i == 2 ? "null" : #""tmp-demo-atlas""#)},"metrics":{"fired":\#(3 + i * 5),"bypasses":\#(i % 2)},"acceptedAt":"\#(ago(150))","updatedAt":"\#(ago(20))"\#(i == 1 ? #","suggestGlobal":true,"confirmedIn":3"# : "")}"#)
        }
        let gates = [
            ("Graph before the first structural read", "The first file search of a turn waits until the graph has been asked."),
            ("Graph drift stop", "After many new files with no graph call, the next read is refused."),
            ("Advisor before an ADR-trigger edit", "An edit on an auth, schema or CI path needs an advisor consult first."),
            ("Review before a boundary commit", "A commit touching auth, CI or migrations needs a review this session."),
            ("Narrow reads after the graph", "After a graph answer, read the lines it pointed to, not whole files."),
            ("Keep a seeded plan current", "A second commit with no checklist update is refused."),
        ]
        for (i, gate) in gates.enumerated() {
            rules.append(#"{"id":"builtin:b\#(i)","builtin":true,"fingerprint":"builtin.\#(i)","title":"\#(gate.0)","tier":"\#(["deny", "deny", "nudge", "deny", "nudge", "prompt"][i])","message":"\#(gate.1)","status":"\#(i == 5 ? "retired" : "active")","scope":{"projectId":null},"metrics":{"fired":\#(i * 11),"bypasses":0},"acceptedAt":"2026-09-01T00:00:00.000Z","updatedAt":"2026-09-01T00:00:00.000Z"}"#)
        }
        var runs: [String] = []
        for i in 0..<14 {
            runs.append(#"{"at":"\#(ago(Double(2 + i * 24)))","durationMs":\#(1100 + i * 90),"sessionsRead":\#(2 + i % 5),"sessionsSkippedLive":0,"occurrences":\#(11 + i),"findingsNew":\#(i % 3),"recurring":4,"proposed":\#(i % 2),"confirmed":0,"regressed":\#(i == 0 ? 1 : 0),"trigger":"\#(i % 5 == 4 ? "backtest" : "schedule")"}"#)
        }
        return #"""
        {"projectId":"tmp-demo-atlas","config":{"enabled":true,"hour":3,"thresholds":{"minSessions":3,"minValue":0.6},"verifyWindow":5,"windowDays":45,
          "fit":{"at":"\#(SurfaceRoutesMore.iso(2880))","samples":14,"labelled":9,"method":"rank-correlation","rho":0.62}},
         "sessionsSeen":38,
         "choice":{"set":"\#(practiceSet)","from":"template","chosen":true},"ask":false,"working":[\#(working().joined(separator: ","))],"offFindings":2,
         "setsDamaged":\#(practiceDamaged),"rulesUnreadable":\#(practiceDamaged ? "\"Permission denied (os error 13)\"" : "null"),
         "starters":[{"ruleId":"rule-thin-slice","fingerprint":"plan.horizontal","title":"Thin slice before widening the plan","tier":"nudge","message":"Re-present the plan with milestone 1 as a thin slice.","confirmedIn":["alpha-service","beta-web"]}],
         "findings":[\#(findings.joined(separator: ","))],"rules":[\#(rules.joined(separator: ","))],"runs":[\#(runs.joined(separator: ","))],
         "lastRun":\#(runs[0])}
        """#
    }

    /// MARVIN's rules as the engine lists them: id, sentence, tier, and when it
    /// gives way ("+": it can also always stop).
    private static func working() -> [String] {
        let all = [
            ("graphify-first", "The assistant asks the code graph before it reads files.", "deny", "twice+"),
            ("graph-drift-deny", "After many new files it has to ask the code graph again.", "deny", "once+"),
            ("graph-pointer", "Once the code graph has named places, it reads those places and not whole files.", "nudge", ""),
            ("ship-impact", "Before a commit that needs a review, it asks what else the change reaches.", "deny", "twice+"),
            ("ship-review", "Large changes, and changes to sensitive files, are reviewed before a commit.", "deny", "twice+"),
            ("advisor-on-adr", "It asks a second model before it edits sensitive files.", "deny", "twice+"),
            ("advisor-verdict", "The second model is asked once, and its “no” is answered before the work goes on.", "deny", "once"),
            ("plan-spine", "The plan's checklist is brought up to date before the next commit.", "deny", "twice+"),
            ("plan-upkeep", "The checklist of a plan is kept true, and approved steps are worked off without a stop.", "deny", "once"),
            ("scope-met", "Work that changed files ends with a line that says what is finished.", "deny", "once"),
            ("skills-named", "Work is not closed before the skills you named have run.", "deny", "session+"),
            ("skills-first", "Skills you marked as first run before the first change.", "deny", "session+"),
            ("backlog-care", "Work it finds on the way is parked, and items it claims to have done are checked.", "deny", "twice"),
            ("go-ahead", "When your message already holds the plan, it starts without asking.", "deny", "once"),
            ("prose-question", "A closing question comes as a card, so that you do not miss it.", "nudge", ""),
            ("command-retry", "A command that failed is not run again without a change.", "nudge", ""),
            ("plan-first", "Larger work starts with a plan and a definition of done, and is checked against it.", "prompt", ""),
            ("decisions", "Decisions that are hard to undo are written down as decision records.", "prompt", ""),
            ("skill-moments", "It uses its skills at fixed moments, such as a failing test or a new feature.", "prompt", ""),
            ("simple-code", "It writes the smallest change that does the job and leaves other code alone.", "prompt", ""),
            ("wording", "It answers briefly and starts with the result.", "prompt", ""),
            ("project-upkeep", "It points out what a project still lacks, such as decision records or a skill check.", "prompt", ""),
        ]
        func levels(_ id: String, _ tier: String) -> String {
            if ["prose-question", "command-retry"].contains(id) { return #"["nudge"]"# }
            if id == "skills-named" { return #"["deny"]"# }
            if ["go-ahead", "scope-met", "plan-upkeep", "backlog-care"].contains(id) { return #"["deny","prompt"]"# }
            if ["graph-drift-deny", "graph-pointer", "plan-spine", "skills-first"].contains(id) { return #"["deny","nudge"]"# }
            return tier == "prompt" ? #"["prompt"]"# : #"["deny","nudge","prompt"]"#
        }
        let note = #","note":"“Remind” isn't available for this rule. It stops once per turn. You can switch it off.""#
        return all.enumerated().map { i, w in
            let always = w.3.hasSuffix("+")
            let on = practiceSet != "blank" && !(practiceSet == "own" && (i == 5 || i == 20))
            let brake = w.2 == "deny" ? (always && i != 3 ? #""always""# : #""twice""#) : "null"
            return #"{"id":"builtin:\#(w.0)","say":"\#(w.1)","on":\#(on),"tier":"\#(w.2)","builtTier":"\#(w.2)","passes":"\#(w.3.replacingOccurrences(of: "+", with: ""))","canAlways":\#(always),"brake":\#(brake),"message":null,"fired":\#(w.2 == "prompt" ? 0 : i * 7 % 40),"bypasses":\#(i % 5 == 3 ? 2 : 0),"counted":\#(w.2 != "prompt" && !["prose-question", "command-retry"].contains(w.0)),"levels":\#(levels(w.0, w.2))\#(w.0 == "go-ahead" && practiceSet == "own" ? note : ""),"since":"\#(SurfaceRoutesMore.iso(60 * 24 * 9))"}"#
        }
    }

    private static func practiceSwitch() -> String {
        let off = (0..<(practiceEndsReview ? 22 : 0)).map { #""builtin:r\#($0)""# }.joined(separator: ",")
        let warning = practiceEndsReview
            ? #","warning":"Without this rule nothing reviews a commit that changes sign-in, credentials, CI or migrations. MARVIN's own protection stays on: it still asks before it pushes or merges, and it still guards your secrets.""#
            : ""
        return #"{"ok":true,"preview":{"on":\#(practiceEndsReview ? "[]" : #"["builtin:advisor-on-adr","builtin:wording"]"#),"off":[\#(off)],"changed":\#(practiceEndsReview ? "[]" : #"["builtin:ship-impact"]"#),"ownRules":false,"endsReview":\#(practiceEndsReview)\#(warning)}}"#
    }

    // MARK: Surfaces

    private static let widths: [CGFloat] = [260, 420]
    /// Skills and Plugins also at half of a large window: with no file open the
    /// left area takes about 1,240 points of a 2,560 point one.
    private static let wideWidths: [CGFloat] = [260, 420, 640, 1240]
    private static let height: CGFloat = 760

    /// Everything open, so the long lists are on screen; the stock key is the
    /// pane's default (Off and Suggested closed) and is rendered too.
    @MainActor private static func expandAll(_ pane: String, _ ids: [String]) {
        UserDefaults.standard.set(Dictionary(uniqueKeysWithValues: ids.map { ($0, false) }),
                                  forKey: PaneCollapseState.defaultsKey(pane: pane))
    }

    @MainActor private static func clear(_ pane: String) {
        UserDefaults.standard.removeObject(forKey: PaneCollapseState.defaultsKey(pane: pane))
        practiceUntold = false
    }

    /// Type into the first editable field, the way a person would.
    @MainActor private static func typeFilter(_ text: String) -> @MainActor (NSView) -> Void {
        { host in
            func field(in v: NSView) -> NSTextField? {
                if let f = v as? NSTextField, f.isEditable { return f }
                for s in v.subviews { if let f = field(in: s) { return f } }
                return nil
            }
            guard let f = field(in: host), let window = host.window else { return }
            window.makeFirstResponder(f)
            (f.currentEditor() as? NSTextView)?.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
            RunLoop.main.run(until: Date().addingTimeInterval(0.6))
        }
    }

    @MainActor private static func segment(_ index: Int) -> @MainActor (NSView) -> Void {
        { host in
            func seg(in v: NSView) -> NSSegmentedControl? {
                if let c = v as? NSSegmentedControl { return c }
                for s in v.subviews { if let c = seg(in: s) { return c } }
                return nil
            }
            guard let c = seg(in: host), index < c.segmentCount else { return }
            c.selectedSegment = index
            if let a = c.action { _ = c.sendAction(a, to: c.target) }
        }
    }

    @MainActor static var surfaces: [SurfaceSnapshot.Surface] {
        func surface(_ id: String, _ title: String, tall: CGFloat? = nil, scenario: @escaping @MainActor () -> Void,
                     interact: (@MainActor (NSView) -> Void)? = nil,
                     make: @escaping @MainActor () -> AnyView?) -> SurfaceSnapshot.Surface {
            SurfaceSnapshot.Surface(id, title, .populated, widths: widths, height: tall ?? height, settleMs: 1800,
                                    prepareEachAppearance: false, prepare: scenario, interact: interact, make: make)
        }
        /// A state of the Skills or Plugins screen, at all four widths.
        func library(_ id: String, _ title: String, _ scenario: Scenario, _ place: LibraryPlace = LibraryPlace(),
                     checked: Bool = true, waiting: Bool = true, failures: Bool = false,
                     interact: (@MainActor (NSView) -> Void)? = nil) -> SurfaceSnapshot.Surface {
            let isSkills = id.hasPrefix("panekit-skills")
            let known = seededState(skills: isSkills, checked: checked, waiting: waiting, silent: failures)
            return SurfaceSnapshot.Surface(
                id, title, .populated, widths: wideWidths, height: height, settleMs: 1800, prepareEachAppearance: true,
                prepare: {
                    if isSkills { skills = scenario } else { plugins = scenario }
                    clear(isSkills ? "skills" : "plugins")
                },
                interact: interact) {
                    let library = LibraryUpdatesModel(seed: known, project: nil)
                    return isSkills
                        ? AnyView(SkillsPane(library: library, seedPlace: place))
                        : AnyView(PluginsPane(library: library, seedPlace: place))
                }
        }
        return [
            // Skills and Plugins are one layout (PaneLibrary): the same states for both.
            library("panekit-skills", "Skills — Installed, a check has run", .dozens),
            library("panekit-skills-selected", "Skills — a skill with an update, its detail open", .dozens,
                    LibraryPlace(selection: skillPath("api-design-review"), detailOpen: true)),
            library("panekit-skills-problem", "Skills — a skill the loader skips, its detail open", .dozens,
                    LibraryPlace(selection: "/tmp/demo/Atlas/.marvin/skills/migration-checklist/SKILL.md", detailOpen: true)),
            library("panekit-skills-own-problem", "Skills — the user's own skill that is hard to choose, its detail open", .dozens,
                    LibraryPlace(selection: skillPath("csv-cleaner"), detailOpen: true)),
            library("panekit-skills-failed", "Skills — a source that is gone, its detail open", .dozens,
                    LibraryPlace(selection: skillPath("docker-compose-help"), detailOpen: true), failures: true),
            library("panekit-skills-updates", "Skills — Updates, seven waiting", .dozens, LibraryPlace(tab: .updates)),
            library("panekit-skills-updates-failed", "Skills — Updates with a source that is gone", .dozens, LibraryPlace(tab: .updates), failures: true),
            library("panekit-skills-updates-idle", "Skills — Updates, not checked yet", .dozens, LibraryPlace(tab: .updates), checked: false),
            SurfaceSnapshot.Surface("library-whats-new", "What's New — a skill's update with things to look at", .populated, widths: [760], height: 620) {
                guard let shown = previewFixture() else { return nil }
                let row = LibraryRow(id: shown.id, name: shown.name, state: .update, source: .init(label: shown.source), from: shown.from, to: shown.to)
                let desk = LibraryUpdateDesk(one: "skill", model: LibraryUpdatesModel(seed: LibraryState(items: [row]), project: nil))
                return AnyView(LibraryWhatsNewSheet(row: row, project: nil, desk: desk, refresh: {}, seed: shown))
            },
            SurfaceSnapshot.Surface("library-review", "Review — seven skills with a newer version, in three groups", .populated, widths: [600, 1000], height: 900) {
                let rows = reviewRows(changed: true)
                let desk = LibraryUpdateDesk(one: "skill", model: LibraryUpdatesModel(seed: LibraryState(items: rows), project: nil))
                return AnyView(LibraryReviewSheet(ids: rows.map(\.id), project: nil, desk: desk, refresh: {}))
            },
            SurfaceSnapshot.Surface("library-review-open", "Review — one skill's difference unfolded", .populated, widths: [600, 1000], height: 1100) {
                let rows = reviewRows(changed: false)
                let desk = LibraryUpdateDesk(one: "skill", model: LibraryUpdatesModel(seed: LibraryState(items: rows), project: nil))
                return AnyView(LibraryReviewSheet(ids: rows.map(\.id), project: nil, desk: desk, refresh: {}, seed: previewFixture()))
            },
            library("panekit-skills-suggested", "Skills — Suggested", .dozens, LibraryPlace(tab: .browse)),
            library("panekit-skills-suggested-selected", "Skills — a proposed skill, its detail open", .dozens,
                    LibraryPlace(tab: .browse, selection: "discovered:route-handler-scaffold", detailOpen: true)),
            SurfaceSnapshot.Surface("panekit-skills-back", "Skills — Esc in an opened detail: the list, at the same row", .populated,
                                    widths: [260, 420], height: height, settleMs: 1800, prepareEachAppearance: true,
                                    prepare: { skills = .dozens; clear("skills") }, interact: pressEscape) {
                AnyView(SkillsPane(library: LibraryUpdatesModel(seed: seededState(skills: true, checked: true, waiting: true, silent: false), project: nil),
                                   seedPlace: LibraryPlace(selection: skillPath("web-vitals-check"), detailOpen: true)))
            },
            library("panekit-skills-filtered", "Skills — filter “git”", .dozens, interact: typeFilter("git")),
            library("panekit-skills-nomatch", "Skills — filter with no match", .dozens, interact: typeFilter("zzzz")),
            library("panekit-skills-one", "Skills — one installed", .one),
            library("panekit-skills-many", "Skills — 200 installed, long names", .many),
            library("panekit-skills-empty", "Skills — nothing installed", .empty),
            library("panekit-skills-error", "Skills — the sidecar answered with an error", .error),
            SurfaceSnapshot.Surface("panekit-skills-stale", "Skills — the server went away after the list was read", .populated,
                                    widths: wideWidths, height: height, prepare: { clear("skills") }) { layout(.ready) },
            SurfaceSnapshot.Surface("panekit-skills-loading", "Skills — the first read", .populated, widths: wideWidths, height: height) {
                layout(.loading("Reading the installed skills…"))
            },

            library("panekit-plugins", "Plugins — Installed, a check has run", .dozens),
            library("panekit-plugins-selected", "Plugins — a plugin with an update and hooks, its detail open", .dozens,
                    LibraryPlace(selection: "review-suite@example-marketplace", detailOpen: true)),
            library("panekit-plugins-hooks", "Plugins — a plugin with MCP servers and hooks, its detail open", .dozens,
                    LibraryPlace(selection: "release-helper@example-marketplace", detailOpen: true)),
            library("panekit-plugins-left-out", "Plugins — parts that MARVIN does not load, its detail open", .dozens,
                    LibraryPlace(selection: "\(pluginNames[2])@example-marketplace", detailOpen: true)),
            library("panekit-plugins-refused", "Plugins — one that MARVIN does not load at all, marked in the list, its detail open", .dozens,
                    LibraryPlace(selection: "\(pluginNames[3])@example-marketplace", detailOpen: true)),
            library("panekit-plugins-updates", "Plugins — Updates, two waiting", .dozens, LibraryPlace(tab: .updates)),
            library("panekit-plugins-updates-idle", "Plugins — Updates, everything up to date", .dozens, LibraryPlace(tab: .updates), waiting: false),
            library("panekit-plugins-browse", "Plugins — Browse, 58 offered", .dozens, LibraryPlace(tab: .browse)),
            library("panekit-plugins-browse-selected", "Plugins — an offered plugin, its detail open", .dozens,
                    LibraryPlace(tab: .browse, selection: "catalog:community-tools/code-tour", detailOpen: true)),
            library("panekit-plugins-browse-filtered", "Plugins — Browse, filter “data”", .dozens, LibraryPlace(tab: .browse), interact: typeFilter("data")),
            library("panekit-plugins-filtered", "Plugins — filter “data”: matches here and in Browse", .dozens, interact: typeFilter("data")),
            library("panekit-plugins-many", "Plugins — 200 installed, long names", .many),
            library("panekit-plugins-empty", "Plugins — none installed", .empty),
            library("panekit-plugins-error", "Plugins — the sidecar answered with an error", .error),

            surface("panekit-practice", "Practice — Findings, 18 failures", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; expandAll("practice", ["findings.below", "findings.done", "findings.marvin"])
            }) { AnyView(PracticePane()) },
            surface("panekit-practice-default", "Practice — Findings, default disclosure", tall: 1200, scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }) { AnyView(PracticePane()) },
            surface("panekit-practice-selected", "Practice — a finding selected, its detail open", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }) { AnyView(PracticePane(seedSelection: "ship.unreviewed")) },
            surface("panekit-practice-untold", "Practice — a finding whose rule text was not sent: it cannot be accepted", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice"); practiceUntold = true
            }) { AnyView(PracticePane(seedSelection: "ship.unreviewed")) },
            surface("panekit-practice-firmer", "Practice — a rule that does not hold: its text, and the button that makes it firmer", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }) { AnyView(PracticePane(seedSelection: "command.retried")) },
            surface("panekit-practice-rules", "Practice — Rules, the user's own list", tall: 1900, scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane()) },
            surface("panekit-practice-rules-selected", "Practice — one of MARVIN's rules, its detail open", tall: 1900, scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane(seedSelection: "builtin:ship-review")) },
            surface("panekit-practice-rules-mine", "Practice — a rule of the user's, its detail open", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = false; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane(seedSelection: "rule-0")) },
            surface("panekit-practice-rules-template", "Practice — Rules, MARVIN's rules as they are built", scenario: {
                practice = .dozens; practiceSet = "template"; practiceDamaged = false; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane(seedSelection: "rules.set")) },
            surface("panekit-practice-rules-blank", "Practice — Rules, a project without rules", scenario: {
                practice = .dozens; practiceSet = "blank"; practiceDamaged = false; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane()) },
            surface("panekit-practice-damaged", "Practice — the rules files cannot be read", scenario: {
                practice = .dozens; practiceSet = "own"; practiceDamaged = true; clear("practice")
            }, interact: segment(2)) { AnyView(PracticePane()) },
            surface("panekit-practice-runs", "Practice — Runs", scenario: { practice = .dozens; clear("practice") },
                    interact: segment(3)) { AnyView(PracticePane()) },
            surface("panekit-practice-empty", "Practice — nothing found yet", scenario: { practice = .empty; clear("practice") }) { AnyView(PracticePane()) },
            surface("panekit-practice-error", "Practice — the ledger could not be read", scenario: { practice = .error }) { AnyView(PracticePane()) },

            SurfaceSnapshot.Surface("panekit-gallery", "The kit: every row anatomy, a group header with a bulk action, notices", .fixture,
                                    widths: widths, height: 900) { AnyView(PaneKitGallery()) },
        ]
    }

    private static func skillPath(_ name: String) -> String { "/tmp/demo/.claude/skills/\(name)/SKILL.md" }
    private static let checkTime = Calendar.current.date(bySettingHour: 14, minute: 32, second: 0, of: Date())

    @MainActor private static let pressEscape: @MainActor (NSView) -> Void = { host in
        guard let window = host.window, let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}",
            isARepeat: false, keyCode: 53) else { return }
        window.sendEvent(event)
        RunLoop.main.run(until: Date().addingTimeInterval(0.6))
    }

    /// Two states no fixture can hold still, fed to the layout itself: the first
    /// read under way, and a list whose second read failed.
    @MainActor private static func layout(_ phase: PaneLibraryModel.Phase) -> AnyView {
        var model = PaneLibraryModel(phase: phase)
        model.isStale = phase == .ready
        model.checkable = 3
        model.items = skillNames.prefix(9).enumerated().map { i, n in
            PaneLibraryItem(entry: LibraryEntry(id: n, name: n, summary: skillBlurbs[i % skillBlurbs.count], place: .installed(on: i < 5)),
                            onToggle: { _ in }, kind: "Installed for all projects")
        }
        let words = PaneLibraryWords(title: "Skills", symbol: "sparkles.rectangle.stack", one: "skill", browse: "Suggested", addHelp: "Add skills", about: "", offered: "", browseAbout: [],
                                     nothingYet: "", browseEmpty: ("", ""), nothingToCheck: "")
        return AnyView(PaneLibrary(words: words, model: model, place: .constant(LibraryPlace()), groups: PaneCollapseStore(pane: "skills")))
    }

    /// What the engine knows: most have a source, some have a newer version, one
    /// has a source to confirm.
    @MainActor private static func seededState(skills isSkills: Bool, checked: Bool, waiting: Bool, silent: Bool) -> LibraryState {
        let url = "https://github.com/example-org/example-skills"
        let rows = (isSkills ? skillNames : pluginNames).enumerated().map { i, n -> LibraryRow in
            let id = isSkills ? LibraryRow.skillID(folder: n, inProject: false) : LibraryRow.pluginID(key: "\(n)@example-marketplace")
            let kind = isSkills ? "skill" : "plugin"
            if i % 3 == 2 {
                return LibraryRow(id: id, kind: kind, name: n, state: .yours,
                                  proposal: checked && i % 9 == 2 ? .init(from: "lock-file", label: url, same: true) : nil, local: .unknown)
            }
            let from = LibraryVersion(version: "1.\(i).0", commit: "3f2a91c0", date: "2026-10-05T09:12:41Z")
            if silent, n == "docker-compose-help" {
                return LibraryRow(id: id, kind: kind, name: n, state: .gone, reason: "It is no longer in that repository.",
                                  source: .init(label: url, url: url), from: from)
            }
            let hasNew = checked && waiting && i % 4 == (isSkills ? 1 : 0)
            return LibraryRow(
                id: id, kind: kind, name: n, state: !checked ? .unchecked : hasNew ? .update : .current, source: .init(label: url, url: url), from: from,
                to: hasNew ? LibraryVersion(version: "1.\(i + 1).0", commit: "9b8d7c6e", date: "2026-11-20T08:00:00Z") : nil,
                tree: hasNew ? "tree:\(i)" : nil, attention: hasNew && i % 8 == 1 ? ["script", "address"] : [],
                kept: i == 0 ? [.init(id: "k1", at: "2026-11-02T08:00:00Z", version: LibraryVersion(version: "0.9.0"))] : [])
        }
        return LibraryState(look: true, checkedAt: checked ? checkTime.map { ISO8601DateFormatter().string(from: $0) } : nil, items: rows)
    }

    /// One row of each kind the review tells apart; the first has a difference
    /// to unfold.
    private static func reviewRows(changed: Bool) -> [LibraryRow] {
        func row(_ name: String, _ points: [LibraryPoint] = [], local: LibraryRow.Local = .clean, tree: String = "tree:9") -> LibraryRow {
            var kinds: [String] = []
            for p in points where !kinds.contains(p.kind) { kinds.append(p.kind) }
            return LibraryRow(id: "skill:\(name)", name: name, state: .update, source: .init(label: "https://github.com/example-org/example-skills"),
                              from: LibraryVersion(version: "1.4.0"), to: LibraryVersion(version: "1.5.0"), tree: tree, attention: kinds, points: points, local: local)
        }
        let link = LibraryPoint(kind: "address", path: "SKILL.md", detail: "example.com/style", site: "example.com", count: 1, known: false)
        let first = row("api-design-review", [LibraryPoint(kind: "script", path: "scripts/lint.sh", detail: "added"), link], tree: "tree:2")
        guard changed else { return [first] }
        let more = [LibraryPoint(kind: "address", path: "SKILL.md", detail: "docs.example/start, docs.example/faq", site: "docs.example", count: 4, known: true)]
        let hidden = (0..<9).map { LibraryPoint(kind: "hidden", path: $0 < 7 ? "scripts/tests/case_\($0).py" : "guide-\($0).md", detail: "characters that cannot be seen") }
        let scripts = (0..<3).map { LibraryPoint(kind: "script", path: "scripts/\($0).py", detail: "changed") }
        return [row("changelog-writer"), row("code-explainer", [link]), row("incident-postmortem", more), first,
                row("pdf-extract", scripts + hidden), row("release-notes", [link], local: .changed), row("sql-optimizer", local: .unknown)]
    }

    private static func previewFixture() -> LibraryPreview? {
        let json = #"""
        {"id":"skill:api-design-review","name":"api-design-review","source":"https://github.com/example-org/example-skills",
         "from":{"version":"1.4.0","commit":"3f2a91c0","date":"2026-10-05T09:12:41Z"},"to":{"version":"1.5.0","commit":"9b8d7c6e","date":"2026-11-20T08:00:00Z"},
         "tree":"tree:2","base":"tree:1","local":"changed",
         "files":[{"path":"SKILL.md","change":"changed"},{"path":"scripts/lint.sh","change":"added"}],
         "texts":[{"path":"SKILL.md","text":"@@ -1,4 +1,5 @@\n # Review an API\n \n-Read the routes.\n+Read the routes and the errors.\n+See https://example.com/style for the rules.\n Then report.","added":2,"removed":1,"cut":false},
                  {"path":"scripts/lint.sh","text":"@@ -0,0 +1,2 @@\n+#!/bin/sh\n+echo checked","added":2,"removed":0,"cut":false}],
         "attention":[{"kind":"script","path":"scripts/lint.sh","detail":"added"},{"kind":"address","path":"SKILL.md","detail":"example.com/style"}]}
        """#
        return try? JSONDecoder().decode(LibraryPreview.self, from: Data(json.utf8))
    }
}

/// Every anatomy the kit draws, on one page: what a pane author is shown first.
@MainActor private struct PaneKitGallery: View {
    @State private var selection: String? = "detail"
    @State private var filter = "gra"
    private let store = PaneCollapseStore(pane: "gallery")

    var body: some View {
        VStack(spacing: 0) {
            PaneHeader(title: "Gallery", symbol: "square.grid.2x2", subtitle: "ran 2h ago", count: 7) {
                PaneActionButton(title: "Add…", role: .primary) {}
                PaneOverflowMenu(label: "More") { Button("Reload") {} }
            }
            PaneFilterField(text: $filter, prompt: "Filter skills")
            PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "All up to date, but 2 could not be checked.", detail: "They have no recorded source."), onDismiss: {})
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    PaneGroup(store: store, id: "a", title: "Needs update", count: 3, tint: .orange, help: "A check found a newer version.",
                              trailing: { PaneActionButton(title: PaneBulkAction.title("Update all", count: 3), role: .primary) {} }) {
                        PaneListRow(rowID: "r1", title: "graphify", titleIsIdentifier: true,
                                    leading: .glyph("point.3.connected.trianglepath.dotted"),
                                    secondary: "Build and query a knowledge graph of the codebase before reading files.",
                                    items: [PaneRowItem(id: "u", title: "Update", role: .primary, perform: {}),
                                            PaneRowItem(id: "v", title: "View SKILL.md", perform: {}),
                                            PaneRowItem(id: "d", title: "Remove", role: .destructive, perform: {})])
                        PaneListRow(rowID: "r2", title: "a-name-that-is-far-too-long-for-a-narrow-sidebar-to-show", titleIsIdentifier: true,
                                    leading: .glyph("shippingbox"),
                                    secondary: "No description", secondaryStyle: .placeholder, trailingText: "Updated", trailingSymbol: "checkmark",
                                    trailingTint: GitDecorationColor.added, busy: true)
                        PaneListRow(rowID: "detail", title: "pr-review", titleIsIdentifier: true,
                                    leading: .glyph("folder"), secondary: "Pre-landing review of the current branch diff.",
                                    trailingText: "Project", selected: selection == "detail",
                                    items: [PaneRowItem(id: "v", title: "View SKILL.md", perform: {})],
                                    onSelect: { selection = "detail" }, showsDetail: true,
                                    detail: { Text("The whole description, the source URL and when it was last updated, one block under the row.")
                                        .font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true) })
                    }
                    PaneGroup(store: store, id: "b", title: "Not loaded", count: 1, tint: GitDecorationColor.deleted) {
                        PaneListRow(rowID: "r4", title: "migration-checklist", titleIsIdentifier: true,
                                    leading: .glyph("exclamationmark.triangle.fill", GitDecorationColor.deleted),
                                    secondary: "SKILL.md frontmatter has no name; the skill loader skips it.", secondaryStyle: .error,
                                    trailingText: "Not loaded", trailingSymbol: "exclamationmark.triangle.fill", trailingTint: GitDecorationColor.deleted)
                    }
                    PaneGroup(store: store, id: "c", title: "Off in this project", count: 12, startsCollapsed: true) {
                        PaneNote(text: "Closed groups draw nothing below their header.")
                    }
                    PaneGroup(store: store, id: "d", title: "Quiet group", count: 0) {
                        PaneNote(text: "A group with a note instead of rows. Zero draws no count.")
                    }
                    PaneEmptyView(state: .filtered(query: "zeta", noun: "skills"), actionTitle: "Clear Filter") {}
                    PaneLoadingView(label: "Reading the skills index…")
                    PaneEmptyView(state: .couldNotLoad("skills", reason: "The sidecar did not answer."), actionTitle: "Retry") {}
                }
            }
        }
    }
}
