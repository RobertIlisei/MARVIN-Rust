# Changelog

Notable changes to MARVIN. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.5.0] - 2027-01-02

The first release. This part lists what MARVIN can do.

### Added

**Workspace**

- File tree, editor with syntax highlighting, change marks, find and replace, project-wide search and replace, quick open, symbol search and a command palette.
- Source control: stage, commit, push, pull, fetch, branches, diffs, and branches and merges as a graph. The panel follows what other programs do to the repository, and a commit takes what the panel showed or nothing.
- Terminal, problems panel and preview pane.
- Review of the assistant's edits by hunk, file or all at once, with line comments sent back as one message.

**Assistant**

- Ask, Plan and Agent modes, chosen per tab.
- Plans saved in the project, with progress tracked across turns.
- Read-only helpers for research and for a second opinion, and an implementer that works in its own git worktree.
- A model for each role, and an effort level for the assistant and its advisor, from the levels the model has.
- A plain message when a session was started with another account, and nothing sent on the new one unless you say so.
- Background jobs and wakeups that start a new turn when they are due.
- Definitions, references and types from the language servers installed on the Mac.
- Browser checks that leave a video and screenshots.

**Tabs**

- A git worktree, a branch and a block of ten ports for each new tab.
- A Sessions pane that shows which tabs are working, waiting or need you.
- A tab that stops after 8 automatic turns in a row says so under Needs you, with what is still open and a Continue button.
- A trial merge before every merge, local merges, and one merge request for several finished branches.
- Rewind to any of your messages: the chat, the files or both.

**Control**

- A permission gate for every tool call, with three postures: asks first, auto-approve and full auto.
- Only you give a tab more freedom: a message from another program that would do so is refused, and a message that says nothing about it leaves the tab as it is.
- Commands that are refused in every posture, such as a force push or publishing a package.
- A review that must run before a commit on sensitive paths. Of a merge of the project's line it counts only what the tab changed itself and the conflicts it resolved.
- An optional sandbox for shell commands.
- A question in every posture before a tool that MARVIN does not know.
- A turn that runs without the hooks of your Claude Code settings when one of them would answer permission questions, and says so.
- Turns that no other Claude session on the Mac can write into, and that load nothing from the Claude account: no synced skills, plugins or connectors.
- Plugin servers that cannot take the name of one of MARVIN's own.
- Programs that come with a project, such as its linters and language servers, run only after you allow them for that project, or when you press Run yourself.

**Project knowledge**

- Durable facts that show up beside the file or the failure they are about, a backlog and plans as Markdown files in the project's `.marvin/` folder.
- A window of its own for the backlog and one for the plans: list and detail side by side, or one after the other when the window is narrow.
- A code graph and a document graph, if graphify is installed.
- The tests a change can break, by file and line, before the callers outside the change: found by what each test imports or renders, and apart from it by name only.
- The tests of one method: first those that call it, then those that use its class and call the name, then those that reach it through a helper of the tests.
- One section of a long document, or its headings, read from the file as it is now.
- Skills and Claude Code plugins, switched on per project.
- Working rules: MARVIN's, your own in plain words, or none. A rule can be tried on past sessions before it counts.
- Practice: rules proposed from repeated mistakes, which you accept, solve another way or dismiss.

**Supervisor**

- An optional session that watches tabs, answers questions, nudges, and brings the rest to an inbox.
- A list of briefs approved once and opened one by one, and a standing merge behind a test command.
- Mandates with an end date, one-time permissions, and a list of what was decided for you.
- An emergency stop for everything it runs, a default for new tabs, and notes of its own that you can read.
- Backlog items you marked ready, started one by one within limits you set.
- A standing merge into several branches, in groups behind one test.
- Commands you approve once, started by name, time or event, and limits for memory, swap, disk and load that hold new work.
- A tab that investigates a failure, a helper that reads the web sites you allow, and a daily report.

**Costs**

- Cost and tokens per turn, day and model, with a label that says whether the figure is a bill or an estimate.
- How full the context is, and what fills it.

**Claude Code**

- MARVIN runs the Claude Code that you installed, 2.1.354 or newer, and contains none itself. It finds it where Anthropic's installer, Homebrew or your shell put it, never in a project's folder, and looks again at each turn: an update or a first installation needs no restart. Settings ▸ Authentication shows the version in use. Without Claude Code everything but the chat's turns works, and MARVIN links to [Anthropic's installation page](https://code.claude.com/docs/en/setup).

**The app**

- The licences of the libraries and files from other projects are in the app and open from About MARVIN. A build for others stops when a licence text is missing or a licence does not allow it.

[Unreleased]: https://github.com/RobertIlisei/MARVIN-Rust/compare/v1.5.0...main
[1.5.0]: https://github.com/RobertIlisei/MARVIN-Rust/releases/tag/v1.5.0
