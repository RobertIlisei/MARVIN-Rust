# Changelog

User-visible changes, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Versions follow the
`0.1.x` then `1.x` line.

The long engineering notes (symptom, cause, decision, how it was checked) are
in the [development log](./development-log.md). Current work is in the
[roadmap](../roadmap.md), decisions in [decisions](../decisions/README.md).

## [Unreleased]

## [1.5.0] - unreleased

### Changed

- MARVIN's engine is written in Rust instead of TypeScript. The window, the data
  in `~/.marvin` and in each project, the settings and the port stay the same,
  and 1.4.6 can read everything it writes. With a large data folder it uses
  about a quarter of the memory and starts in a fraction of the time. How to
  switch and how to go back: `rust/REPLACE.md`.

## [1.4.6] - 2026-12-28

### Changed

- Skills and Plugins are redesigned and now share one layout. Three tabs keep
  apart what used to be one long list: Installed (on in this project first, then
  off, with anything that does not work above both), Updates, with the number
  waiting and one "Update All", and Browse for plugins or Suggested for skills. A
  row is a name, one line and its switch at the right edge; the "Update" button on
  every row is gone. Choosing a row shows everything about it: the whole
  description, what it loads by name, where it comes from, its dates and its
  actions. In a wide window the details sit beside the list; in a narrow one they
  take its place, with a way back.
- Browse lists every plugin of your marketplaces. Before, it stopped at 15, or 50
  while filtering. A filter also says how many matches are in the other tabs.
- A skill or plugin whose update failed keeps the reason until the next try, and a
  list that could not be read again says that it is from before. A switch that the
  server refused now says so.

### Fixed

- **The supervisor's searches no longer return secrets (ADR-0127).** It refused a
  secret file named in a call, but a `Grep` over a folder returned the lines of
  `.env` files and keys. The CLI now leaves them out of every search and read,
  and the list also covers `*.key`, certificates and credential files. Both
  auditors have the same rules. No runtime-dispatched call expands an `@path`
  in its prompt any more, which attached files with no tool call; a diff that
  mentioned `@.env` sent that file with the commit-message request.
- Scouts and advisors can search files again (`Grep`, `Glob`). Since a Claude
  Code update they could only read a file they already knew, or ask the graph.
  They are now handed a fixed list of reading tools, which also takes web
  search and starting other agents out of their reach.
- A command with a very long run of blanks after `git push`, `curl` or a few
  other words no longer stalls the engine for seconds or minutes while the
  safety check reads it. The check answers as before.
- A damaged list of worktrees or a damaged supervisor queue is no longer
  written over. The old file is kept beside the new one under a name with the
  time, and the log says so.
- After a start, the Sessions pane could wait minutes for its first answer in a
  project with many tabs or large checkouts, because every row waited for git.
  It now answers within about a second; a tab's changes and branch facts appear
  as git delivers them. Closing a tab still waits for git.
- A supervisor queue or worktree registry that is there but cannot be read no
  longer counts as empty. The sweep keeps every branch while the queue is
  unreadable, and removes nothing while the registry is.
- Skills and Plugins could change the wrong project. A list that arrived late
  could replace the one of the project opened meanwhile, and the next switch then
  saved the first project's choices into the second. An answer now counts only
  for the open project, and a switch does not move before that project's list is
  there. "Update all" stays with the project it was started in, and names it when
  another one is open at the end.
- Two switches flipped quickly under Skills or Plugins: the second one undid the
  first. They are now saved one after another. A switch shows its new position at
  once and goes back when the save is refused.
- A turn could wait up to 11 seconds for the list of Claude models when the
  network or the keychain did not answer. It now uses the last list, kept on
  disk, while the list is fetched in the background; only the very first start
  uses the built-in one. A turn on a model your sign-in does not have now fails
  and names the model.
- In a narrow window the Skills, Plugins, Source Control, Practice and Sessions
  panes were cut off on both sides. They now fit, and tabs that do not fit
  side by side become a menu.
- Clicking a skill or plugin that was already selected did not give the list the
  keyboard, so the arrow keys and Space did nothing.
- A skill or plugin switched on or off with Space moved to the right group but
  kept showing its old switch position, and two rows looked selected.
- The sidebar's saved width was sometimes not restored at launch, and then not
  saved either. It now always is; hidden and shown again, the sidebar keeps its
  width. A sidebar that an earlier version left almost closed opens once at its
  normal width.

## [1.4.5] - 2026-12-27

### Fixed

- Many messages had no file rewind on a busy Mac or a large project: the
  snapshot before a turn had 3 seconds. It now runs beside the turn with 15, and
  only a step that changes files waits for it. A message without a snapshot says
  why.
- When git was too slow while MARVIN looked for a project's dependency folders
  and env files, it saved "none" to `.marvin/worktree.json` for good. It now
  saves nothing and looks again for the next tab, and an empty file it saved
  earlier and you have not edited is looked at once more.
- A new tab could start in the shared checkout when git was slow to answer. It
  now gets its own worktree or is refused.
- A git call that was killed could be read as "no commits", "no worktrees" or
  "branch not there". A tab close could then discard without asking, and the
  supervisor's merge could move a branch under the checkout that had it.
- Removing or discarding a worktree reported success when git had refused, for
  example for a locked tree. The record now stays, and the answer says that the
  checkout is still there and why. "Reclaim spent" no longer counts a tree it
  kept as reclaimed.
- A home folder with `$` in its name was not protected after a `cd` into it:
  `cd ~ && rm -rf .` was not refused, because the name was taken for something
  only a shell could fill in.
- The session auditor, the supervisor auditor and the model-drafted practice
  message now name the tools they may have: the auditors can read files and ask
  the code graph, the draft has none. Before, they only listed what was
  forbidden, so tools such as sending messages to other sessions, workflows and
  scheduled jobs were still offered to them.
- Asking for an audit report by path could read any file MARVIN can read, by
  stepping out of the audits folder with `..` or through a link. Only a plain
  report file of that project is read now.
- A practice ledger file that named another project inside it was written to
  that project's folder. It now stays in the folder it was read from.
- Approving, dismissing or clearing a practice finding while a run was reading
  transcripts was undone when the run finished. The run now adds its readings
  to the ledger as it is at the end.
- The nightly practice run could run twice when MARVIN was restarted during its
  hour, and its "once a day" counted days in UTC. The day is now your local
  date and is remembered on disk.
- A half-written or damaged practice file (rules, settings or a ledger) was
  read as empty and then overwritten. It is now kept beside the new one, named
  with `.damaged-`.
- Files of a project that are sent to a model or written by MARVIN may no
  longer lead out of the project through a link: `CLAUDE.md` in the drafted
  practice message, `.marvin/memory.md` in skill discovery, the discovery cache
  and audit reports. The practice weight fit also refuses project ids that are
  not a folder name.
- One transcript line that held `null` made the whole practice run fail. Lines
  and blocks that are not records are skipped.
- Skill discovery never showed what it cost.
- The number on a waiting tab was black on brown in the light theme.
- The welcome screen still said MARVIN runs on an API key only. It also runs on
  your Claude Code login.
- A target held in a variable that the same command line sets is now seen:
  `d=~; rm -rf "$d"`, `export d=$HOME/x/..`, one variable through another, and
  `$OLDPWD`. A value only a shell could tell is read as before.
- A tab can no longer drive another MARVIN on the same machine: the control
  routes on ports 3030, 3130 and 3131 are closed beside the tab's own, and so
  are the supervisor folder and the engine lock in `~/.marvin` and
  `~/.marvin-rust`.
- The session auditor and the supervisor auditor could never use the code
  graph: every call was refused. They may now use the graph tools that only
  read.
- The graph's change-impact tool could read a file outside the project, when
  given its path or a link leading to it.

### Changed

- The test that runs what the gate calls read-only now runs a seeded sample on a
  developer's machine. The full set runs on CI and with `MARVIN_CANARY_FULL=1`,
  and on macOS for `main` and by hand.
- No test can start the real Claude any more: a test run gets a stand-in, a dead
  address and an invented key, and fails when something tries. One test had been
  starting a small real call with the developer's login.

## [1.4.4] - 2026-12-27

### Fixed

- The "Generate" button for a commit message could use every tool. It was meant
  to have none, but the setting used only said which tools need no question,
  and questions were switched off. The model read the staged diff, which can
  hold text somebody else wrote, with the shell, file editing and web access in
  the project folder. It now has no tool, no MCP server and no permission
  bypass, and your Claude hooks no longer run for this one call. Sign-in
  settings are read as before.
- The change review could lose an agent's edit: a look at the list between the
  moment MARVIN saved a file's earlier text and the write forgot the file. It
  was never offered for review, and a later edit took the agent's own text as
  the earlier one. Listing no longer forgets anything; what was saved and never
  written is dropped when the turn ends.
- Rejecting a change in a tab whose worktree folder is gone is refused. It used
  to create the folder again, with the file in it and no checkout.
- The command check misread a home or project folder with `$&` or a similar mark
  in its name, so deleting that folder was not recognised as such.

## [1.4.3] - 2026-12-27

### Changed

- The app, the README and the guides now say how MARVIN really signs in: with
  your Claude Code login or with an API key. They used to call the login "not
  supported" although it works. What Anthropic says about it is on the
  [credentials page](../security/credentials.md#using-your-claude-code-login).

### Fixed

- A sub-agent, or an Ask or Plan turn, could merge, create, sweep or remove
  worktrees, because MARVIN's own tools were allowed by name. They are refused
  now. Sub-agents also cannot schedule a wakeup, start or cancel a background
  job, or write memory and backlog records.
- A commit command full of unclosed quotes could hold the engine for seconds.
  Reading it now takes time in step with its length, and one too big to read is
  logged as a commit that could not be checked.
- Removing a worktree with `force` throws away its uncommitted work, so MARVIN
  now asks first and shows which worktree, which branch and how many changed
  files. Like the other containment questions, `full` does not ask.
- A very long or deeply nested shell command could stop every tab for half a
  minute while MARVIN checked it. It is now checked in about a second, and one
  that cannot be checked to its end is refused or asked about, never run
  unasked.
- A file in a project that is a link to somewhere outside it (the README, the
  instruction files, memory, backlog, decisions, graph) is no longer read into
  what the model sees. The context says which one was skipped. A `.marvin`
  folder you keep elsewhere is still read.
- A project with folder links that point back at themselves no longer makes the
  start of a session hang.
- Loading a project's skills and plugins, and setting up an Obsidian vault, no
  longer write through a link that leads out of the project.
- Rejecting an agent's change no longer deletes the file when the saved copy
  cannot be read, restores files that are not UTF-8 byte for byte, and never
  writes or deletes through a link that leads out of the project. Such files are
  refused one hunk at a time; reject the whole file.
- A tab's worktree is no longer treated as clean when git cannot say whether it
  is. It is kept, and looked at once more right before anything is removed.
  Commits made on a detached HEAD also keep it.
- Removing only a tab's checkout now refuses when it holds work nothing else
  has: uncommitted or untracked files, or commits on a detached HEAD.
- MARVIN deletes only checkouts inside `.marvin/worktrees`. One elsewhere is
  kept, with the `git worktree remove` command to use.
- When `.marvin` or `.marvin/worktrees` is a link, leftover folders are reported
  and not deleted. Tabs, merging and closing work as before.
- Setting up a tab never writes through a link that leaves its worktree, and a
  tab whose folder was deleted is reported as missing instead of being set up
  again in a folder that is no checkout.
- A crash in the middle of creating a worktree can no longer leave a tree that
  nothing cleans up, and a damaged or planted marker file cannot make MARVIN
  delete its own folders.
- The checks that run before a commit now see the commit however it is written:
  after `VAR=value` or `env`, inside brackets, after a pipe, in an `if` or a
  loop, by the full path to git, with git's own options first, or inside
  `bash -c '…'`. Text that only mentions a commit no longer counts.
- A very large commit is no longer let through unreviewed, and an untracked
  link to a device no longer makes the engine read without end.
- A slow git no longer freezes every tab while a commit is being checked. The
  check waits at most 20 seconds in all, and logs when it gives up.
- A tab changing its own numbered file is no longer refused because another tab
  uses the same number.
- The unticked "Scope of Done" check reads the whole section, not just its first
  line.
- A background job call that fails now gets the same "that already failed"
  advice as a failed command.
- The graph overview is no longer reported as an error when something in the
  project has "absent" in its name.
- Files with accents or other non-English letters in their names are now read
  correctly in the branch impact report, in the check that notices deleted
  files, and in the review check that runs before a commit.
- The branch impact report no longer misses mentions in files with Windows line
  ends.
- A damaged entry in the graph's cache no longer breaks the "who calls this" and
  branch impact tools.
- A turn whose Claude Code process was ended from outside by a signal is now
  shown as interrupted, so it can be resumed. A crash is still shown as an error.
- The same now holds for a turn whose process was killed with exit code 137.
- File names with accents, spaces or quotes are now read correctly when MARVIN
  merges a tab's branch, warns other tabs about overlapping files, checks for
  two files taking the same number, and applies the supervisor's time windows
  for merges. Before, such a file could slip past a window.
- The first commit of a new repository is now reviewed like any other. It used to
  pass without the check.
- A renamed or moved file now counts under its old name too, so moving a file out
  of a protected folder still asks for the reviews, still waits for the
  supervisor's time window, and still warns other tabs. How many lines a change
  is said to have is unchanged.
- The list of conflicting files in the merge preview shows names with accents,
  spaces or quotes as they are.
- A Claude Code process killed with SIGKILL now says it was probably out of
  memory, instead of saying MARVIN was quit or restarted.

## [1.4.2] - 2026-12-27

A safety and reliability release. **Update before you install or update another
skill or plugin**: in every earlier version a package made for the purpose could
delete your home folder.

### Security

- "Read-only" now means it. A shell command runs without asking only when it is proven to read: a fixed list of programs and options, checked paths, no substitutions. `curl`, `printf` and `cat` of a secret or of a file outside the project now ask (Ask, Plan and subagents are refused and told to use Read, Grep or Glob).
- Path rules (project boundary, worktree containment, protected folders) read `..`, links, letter case, `~`, `$HOME` and `cd` the way the shell does. An implementer is refused a target that cannot be read; a tab is asked only when the same command also points out of its tree.
- A push from a shared tab whose branch is a variable is refused; write the branch name or `HEAD`.
- Commands run through `Monitor` or `PowerShell` now get the same confirmations and refusals as shell commands.
- If one of MARVIN's own safety checks fails with an error, the call is now refused with a message saying so, instead of running unchecked.
- Background jobs now follow the same rules as shell commands: what MARVIN refuses or asks about in Bash it refuses or asks about before a job starts, including in Ask / Plan, to subagents and in a `gated` tab (ADR-0038 addendum).
- Saving skill, plugin or Honeycomb settings never follows a link: a `.marvin/`
  folder that leads out of the project, or a linked file in it, is refused with
  a message, and the skill viewer no longer reads through such a folder.
- The sign-in file's temporary copy is created private, an error from the model
  list no longer quotes your key or token, and a made-up role name is refused.
- **Honeycomb: one project's key no longer reaches another's turns.** Saving
  the settings left the key in the server's environment, where every later turn
  of every project used it. Each turn now reads its own project's config.
- A `honeycomb.json` that is committed in a repository, or is a link, is no
  longer used: it could send your telemetry to the repository author's team.
  The config status says why. A project downloaded without its `.git` folder
  cannot be told apart and is not covered (see `docs/guides/honeycomb.md`).
- Testing a Honeycomb key only ever sends it to `*.honeycomb.io`, and a key no
  longer appears in the error when a check fails.
- **A skill or plugin package can no longer reach outside itself.** A package
  is refused when it holds a link that leaves it or loops, when the skill folder
  is itself a link, when it holds more than 20,000 files or 200 MB, or when its
  marketplace entry points outside the repository. A repository address or
  branch named by a marketplace is checked like one you type, and only a
  marketplace on your own machine may name a repository on your machine.
- An allow rule in your `~/.claude/settings.json` no longer lets a command run past MARVIN's permission gate: the hard denies, the read-only rule for subagents and Ask / Plan, worktree containment and the gated confirm card now apply to every tool call (ADR-0118 addendum).
- Inline shell in a skill or command (`!` followed by a backtick command) no longer runs, because it ran without the gate and a repository's `.marvin/skills/` could use it.
- `.marvin/worktree.json` can no longer set the variables that choose which program a plain command runs (`DEVELOPER_DIR`, `SDKROOT`, `TOOLCHAINS`, `PYENV_*`, `VOLTA_*`, `ASDF_*`, `MISE_*`, `NODENV_*`, `FNM_*`). The tab is told which names were not applied; `JAVA_HOME`, `CARGO_HOME` and the like still work.
- A command of more than 400 simple commands or 2,000 words is not read for where it writes: a tab is asked, an implementer refused.
- A tab is asked before it writes a shell start-up file, `~/.ssh` or a login item, and before `tar -C`, `unzip -d`, `curl -o`, `make -C` and the like write into the main checkout. A project's `.marvin/worktree.json` can no longer set `RIPGREP_CONFIG_PATH`, `IFS`, `CDPATH` or a `GIT_*` variable other than author and committer.

### Fixed

- **Installing or updating a skill or plugin can no longer delete your files.**
  A repository that named a skill `..` removed the whole `~/.claude` folder, and
  a plugin whose marketplace, name and version were all `..` removed your home
  folder. A name that is empty, `.`, `..` or starts with a dot is now refused
  with a message, as is a destination that is a link to somewhere else and a
  project skills folder that leads out of the project. MARVIN only deletes
  inside the skills folders and the plugin cache.
- Files with names such as `[id]`, `a*` or `{x,y}` are trashed, staged, unstaged, discarded, diffed and logged by that exact name; before, the name was read as a pattern and could reach other files.
- A task that ran by itself right after MARVIN started could not be seen or stopped, and typing to its tab started a second run beside it.
- In a project with a very long path, messages sent during a running turn, and a tab's settings and plan, are kept again.
- Quitting MARVIN ends the background jobs it started, and one left over after a crash is ended at the next start, before MARVIN tells you it was interrupted.
- Turning a skill on or off keeps every other setting in `skills.json`,
  including the allow list.
- **A damaged plugin registry is no longer replaced by an empty one.** When
  `installed_plugins.json` is half written or holds something else, installing
  and updating say so and leave the file as it is, and the Plugins list answers
  with the reason instead of failing. The registry is written in one step.
- A failed install or update leaves the version you had: the new copy is made
  beside it and takes its place when it is complete. When a repository holds
  several skills and one of them is refused, none is installed.
- **Session ids are checked where a path is built.** A `projectId` or session id
  that is not a plain name can no longer reach a file outside the data folder:
  `GET /api/sessions` answers 400, a single session answers 404, `/api/chat` and
  `/api/changes/*` answer 400. A transcript that is already on disk under another
  name stays listed and readable.
- **Two processes on one data folder no longer lose cost entries** (the cost file
  is changed under a lock file).
- The session list cache (`.summaries.json`) is replaced by one rename; a session
  record whose stored id is not a string counts as damaged instead of failing the
  request; a session another process reopens shows up again in the watch.
- A git command ended by a signal no longer leaves its request waiting; words such as `constructor` in a command no longer crash the check.
- A project skill called by its short name works again: MARVIN corrects the name instead of failing with "Unknown skill".
- Cancelling a background job now ends everything it started, including programs that ignore the first stop signal.
- A scheduled check or a background-job report that you interrupted by typing was lost. It now runs again after your turn.
- A message you sent while a background turn was running could run twice, or stop its own turn. It now runs once, also if MARVIN quits at that moment: it then runs when MARVIN starts again.
- A permission card is no longer shown for a command MARVIN always refuses, one command shows one card even when two rules apply, and a change you allow on such a card now appears in change review and the audit log.
- In `gated` mode, a new message could interrupt a background turn while a change you had just allowed was being written.
- Parallel tabs no longer overwrite each other's backlog changes: two tabs claiming one item both succeeded and one of two edits made at once was lost. Every read-change-write of an item and every index rebuild now takes a lock, and item and index files are replaced whole (ADR-0044 addendum).
- Facts remembered by several tabs at once all reach the memory index; an older rebuild could be written last and leave one out.
- A plan tag with a number above 1,000 (`[1001]`, `[1-100000000]`) is read as plain text. A todo row tagged with a number of 16 digits or more and marked completed looped forever and stopped the engine.
- A backlog item or note with a very long run of text and no file name no longer stalls the engine while its file paths are read.
- Listing closed backlog items no longer loops forever when a page of their files cannot be read.
- The global Honeycomb config is read from `MARVIN_DATA_DIR`.
- About and `/api/health` no longer call a model live when it came from the built-in list.
- A path outside the repository in diff, stage, unstage or discard, and a commit with nothing staged, answer with a plain message instead of a gateway error carrying git's own text.
- The project list is written in one step and under a lock, so two MARVIN processes writing at once no longer lose a project or leave half a file.
- Deleting a branch that is checked out in another worktree says so, instead of calling it unmerged, asking to confirm and then failing with git's own text.
- Files with non-ASCII names, quotes or ` -> ` in them get their status badge in the file tree.
- A nonsense `depth=` on the file tree (`NaN`, `Infinity`, `-1`) keeps the default depth limit instead of removing it.
- Files and folders whose name starts with `..` (such as `..notes`) can be opened, saved and deleted; paths that really leave the project are still refused.
- File search no longer times out when ripgrep prints many warnings.
- A file-write confirmation that sends one string where a list of paths belongs is refused, instead of reading each character as a path.

### Changed

- Plain reads of the project's files (`ls -la`, `grep -rn x src`, `head`, `find`, `wc`, `git status`, `git log main..HEAD --oneline`, pipes of them) run without a confirm card, also in Ask, Plan and subagents. Secret files are excluded. Options go before the file names (`grep -rn --include=*.ts x .`).
- Skill authors: MARVIN no longer fills in an inline `!` command's output when the skill loads. Write the instruction instead ("run `git status`"); the command then runs as a normal tool call through the gate.
- Because every call now reaches the gate, shell reads it does not treat as automatic ask in a gated tab and are refused in Ask / Plan turns and to subagents; the file reading and search tools are unaffected.

## [1.4.1] - 2026-12-27

### Security

- Libraries with published security flaws were updated (Next.js 16.4.6, zod 4.6.7 and others) and the unused Monaco editor package was removed; we found none of the flaws reachable in MARVIN, so this is upkeep.
- The Node runtime inside the app is 22.24.0 (was 22.11.0), with the security releases in between.

### Fixed

- A command that was running when the engine died or the app quit is now stopped instead of finishing unseen: at quit at once, after a crash when the engine starts again.

## [1.4.0] - 2026-12-27

Follows 1.1.5. The numbers 1.2.0 and 1.3.0 are skipped, because old stray tags
already hold them.

### Added

- Each release now lists what is inside the app (an SPDX file), and `gh attestation verify` can check that the zip was built by this repository's release workflow.
- The app restarts its engine when it dies on its own, with a delay between tries, then offers a Restart engine button (ADR-0142).
- The sidecar watches its own memory, records what was running when the heap climbs, and can write a snapshot when asked to (ADR-0140).
- "Rewind to here" on your own messages takes the chat, the files or both back to before that message, with one undo (ADR-0144). Files changed outside the tab's own turns are listed and left alone.
- Comment on lines in Review Changes, collect the comments, and send them to the tab's chat as one message.
- A new tab's worktree shares disk blocks with the main checkout: 69 MB instead of 4 GB on a 3.7 GB test repository (ADR-0143).
- Each tab gets ten ports of its own in `MARVIN_PORT_BASE`, and the project's `env` map can use them (ADR-0143).
- Browser checks leave a video and screenshots in the project's `.marvin/recordings/`, linked from the chat (ADR-0148).
- The app ships the skills its commit gate asks for, so a Homebrew install can satisfy it (ADR-0104). Your own copies still win.
- Plugins and skills install from a GitHub `/tree/<tag>` address.
- The assistant can jump to definitions, find references and see types through the language servers already on your Mac (ADR-0147). `MARVIN_CODE_NAV=off` turns it off.
- An optional macOS sandbox for shell commands, off by default: writes stay in the tab's checkout, temp folders and package caches, and common credential folders cannot be read (ADR-0150).
- Project instructions in `.claude/rules/*.md` and `CLAUDE.local.md` are now read.
- After a crash or restart, the next turn is told which commands were still running, so their result is checked before anything is run again (ADR-0146).
- `graph_lookup` tool for short symbol lookups and `graph_cycles` for import cycles.
- Skill profiles in a project's `skills.json`, and a commit check for named skills (ADR-0138).

### Changed

- Chat, Sessions, plans and the supervisor got a design pass: tool rows say what they did, the plan approval shows formatted text, errors read as sentences, narrow panes stay readable and every control is easier to hit.
- The status bar, Settings, the first-run screens, the palettes, the Skills, Plugins, Practice and Backlog views got the same pass: notifications say whether something failed, Settings has four tabs, setup asks for an API key, and errors read as sentences.
- The Agent SDK is 0.3.354. The auto-compact window now defaults to 400,000 tokens and can be set with `MARVIN_AUTO_COMPACT_WINDOW`.
- Sessions start smaller: a shorter memory block and skill list, fewer advisories, and more graph and control tools loaded only when needed.
- The built-in supervisor gets more facts from the runtime, does not send a duplicate queued message, and notes a long-idle tab with a large conversation. Its authority is unchanged.
- The prompt asks for a short plan line before the first tool call.
- Graph search ranks results by matched words first, then by how connected they are.
- The project backlog holds up to 1,000 open items.
- The release build strips debug symbols before signing.
- The workspace (files, editor, search, Source Control, diffs, Review Changes, terminal, Problems, preview, graph) has one style of empty and error state with Retry, larger click targets, a visible keyboard focus, plainer confirm sheets, and terminal colours that follow the appearance.

### Fixed

- A save that fails no longer hides your unsaved text. The editor stays, Save stays available and a strip above the text says why, with Retry, or Resolve… when the file changed on disk. Overwrite now works, and writes the file it named even if another tab is selected.
- MARVIN no longer drops unsaved editor text. Quit, project switch and Close All Editors ask first (Save All, Cancel or Discard Changes), the text survives the editor being off screen, a renamed or trashed file keeps it, a deleted file can be written back with Recreate File, and a refused save says why in one sentence.
- A tab's `env` values from `.marvin/worktree.json` now apply in its turns as they do in background jobs, instead of losing to what MARVIN inherited, such as `PORT`.
- The install script installs graphify with the extra that graph queries need.
- The command MARVIN is taught for a scripted browser check now finds Playwright.
- `marvin status` and `marvin start` show the model again instead of "unknown".
- The keyboard shortcuts sheet now says what Return does in the file tree.
- The install script no longer says MARVIN starts at login, and asks for an API key instead of a Claude login.
- Running MARVIN's own tests no longer writes into your `~/.marvin`: a run could leave folders there and replace the supervisor token, so the running app answered 403.
- Creating a tab's worktree no longer blocks every other tab.
- A turn is no longer ended while the model still has work queued.
- After an engine restart, a tab whose turn was cut off no longer reads as working, idle or done (ADR-0146).
- The graph search at the start of a turn no longer stalls every other tab.
- `MARVIN_USE_HOST_CREDENTIALS=0` now keeps MARVIN off the Claude CLI login. It did nothing before.
- `/api/health` no longer reports a problem when the optional `claude` command is missing. `binaryError` is now `binaryNote`.
- The first-launch screen no longer promises a confirmation before every change.
- The curl install and uninstall scripts use `~/Applications`.
- A dead sidecar no longer makes the app use a full CPU core.
- The Files pane no longer reloads the whole project for writes made by other tabs, and the session list asks git about a tab only when something may have changed.
- A refused graph update is retried or flagged instead of silently leaving an old graph.
- `graph_change_impact` works on very large graphs and compares a tab with its nearest base branch.
- A new turn started by a background job no longer has its first file read refused when the session already queried the graph.
- Enabled plugins are copied once per version, not on every turn, so a large plugin no longer stalls every tab or changes under a running turn. The Plugins pane lists skills, commands and agents a plugin keeps in its own folders.

### Security

- A repository's `.marvin/worktree.json` can no longer use `env` to run code (`BASH_ENV`, `ZDOTDIR`, `GIT_CONFIG_*`), redirect your connections (proxies, certificates, registries) or move git or your home folder.
- A marketplace entry whose address starts with `-` can no longer pass options to `git clone` when a plugin or skill is installed.
- A hard reset, a command that would remove the home folder or another tab's worktree, and other refused commands are now refused however they are written.
- Saved transcripts hide more kinds of secrets, including GitLab, Google, OpenAI and Stripe keys and passwords inside addresses.
- The release workflow pins every action to a commit and every tool to a version.

## [1.1.5] - 2026-12-03

### Fixed

- The backlog watcher follows a `.marvin/backlog` directory that was removed and recreated on Linux. Everything listed under 1.1.4 ships here.

## [1.1.4] - 2026-12-03

_Tagged, never released._

### Added

- The backlog treats an item as done when a commit reachable from the base branch carries `Fixes-Backlog: <slug>`, and pages closed items (ADR-0044).
- A per-project strict mode for the skills gates, and the same check on turns woken by a job (ADR-0138).

### Changed

- One machine-wide cap and a free-memory guard for graph refreshes. Very large graphs are no longer parsed inside the sidecar.
- The sidecar heap limit is 8 GB, with memory and event-loop lag lines in the log, and a crash log kept across restarts.
- Vendored engineering skills refreshed; `verification-before-completion` added.

### Fixed

- A stored `mergedInto` can no longer get a tab's unmerged branch deleted.
- Files under the system temp folder linked from a chat open in the viewer, and a refused file says why.
- Editor tabs keep a sensible width and the editor no longer slides under the title bar.

## [1.1.3] - 2026-11-25

### Added

- Tab notifications, a named confirm card, and clearer start-up screens.
- A truthful fleet view: waiting tabs show what they wait on, the status bar counts what needs you, and Go > Next Tab That Needs Me walks the queue.
- The skills a brief names are recorded and checked before a task is reported done (ADR-0138).
- One written standard for left-side panes, applied to Skills, Plugins, Practice, Sessions, Backlog, Plans and Source Control.

### Changed

- Source Control has a tab view and a project view, and names what a destructive action will change.

### Fixed

- The idle brain animation stays at 30 frames a second.

## [1.1.2] - 2026-11-24

### Changed

- graphify 0.9.118 is supported, with its worker count capped at half the cores.

### Fixed

- A tab's commit is reviewed against its own worktree, not the main checkout.

## [1.1.1] - 2026-11-24

### Added

- At the end of a task the backlog is checked: claimed items must be resolved first (ADR-0137).

### Changed

- Practice: a rule keeps the rate it was accepted at, and the nightly pass is opt-in (ADR-0136).
- The open backlog holds up to 500 items.

### Fixed

- The sidecar's git reads no longer take a checkout's index lock, which made merges fail.

### Security

- The ship-review gate no longer gives way after repeated tries on auth, credential and CI paths (ADR-0135).

## [1.1.0] - 2026-11-11

_Tagged, no GitHub release._

### Added

- Sessions show `waiting` and `done`, and a question asked in plain text raises an attention item (ADR-0130).
- A short project notice can reach every running tab (ADR-0131).
- The `go-ahead` rule, which starts in nudge mode (ADR-0132).
- An approved queue: you approve a list of briefs once and tabs open as slots free up (ADR-0133).
- A standing merge approval that merges finished tab branches behind your project's check command. It never pushes (ADR-0134).

### Changed

- Agent SDK 0.3.301.

## [1.0.0] - 2026-10-31

### Added

- A conversation with the supervisor, in its own workspace. Nothing typed there is consent; approval is a click on a card (ADR-0128).

### Changed

- Ultron voice rewritten. Tool badges are tinted by kind again.

### Fixed

- Cost is counted per turn. The panel had overstated spend about 3.8 times for resumed sessions. Plan windows expire and the plan name is shown.
- Panes no longer push the left column under the title bar.

### Security

- Commands for `git`, `gh` and `glab` are read the way those tools read them, so global options cannot hide the verb.

## [0.1.119] - 2026-10-30

### Added

- The in-app supervisor: it can watch a project's tabs, answer questions and steer them within limits you set (ADR-0127).

### Changed

- The interface was audited and repaired for accessibility, contrast, plain wording and one diff viewer. Approving a tool confirm is Command-Return.

### Fixed

- Discarding or sweeping a worktree no longer drops commits that nothing else reaches.

## [0.1.118] - 2026-10-14

### Added

- A model picker for every helper role, and Claude's server-side advisor, off by default (ADR-0125, ADR-0126).

## [0.1.117] - 2026-10-06

### Added

- A graph per worktree tab, shell file reads counted by the graph rules, and a plan outline held by the sidecar (ADR-0124).

### Changed

- A tab gets its own worktree or is refused; there is no silent fallback to the shared checkout (ADR-0122).

### Fixed

- Large files open without a long hang. Parallel tabs cannot take the same ADR or migration number or kill each other's processes (ADR-0123).

## [0.1.116] - 2026-10-01

### Fixed

- Paging through history no longer crashes. A closed output pipe no longer wedges the sidecar. Status-bar counters survive a relaunch.

## [0.1.115] - 2026-09-30

### Changed

- Much smaller base prompt and session context; procedures moved into MARVIN's own skills (ADR-0118, ADR-0119).
- A project's `CLAUDE.md` and `AGENTS.md`, including imports and subfolder files, are read.

### Fixed

- Stalled turns, lost job completions and git calls that blocked the sidecar (ADR-0120, ADR-0121).

## [0.1.114] - 2026-09-13

### Added

- A probe that names the view causing a layout loop.

## [0.1.113] - 2026-09-12

### Added

- Full auto, a third permission posture (ADR-0115).

### Changed

- Tab branches stay local; MARVIN never publishes them.

### Fixed

- Switching branches works with uncommitted changes.

## [0.1.112] - 2026-09-11

### Added

- Sync and a dry-run merge preview before integrating a tab (ADR-0111, ADR-0112, ADR-0113).

### Changed

- Closing a tab keeps only trees that hold commits. The backlog is one store that tabs claim from.

## [0.1.111] - 2026-09-10

### Fixed

- Merging when closing a tab no longer times out.

## [0.1.110] - 2026-09-09

### Added

- One git worktree per chat tab, a feed of every session's state, and per-tab permission posture (ADR-0107, ADR-0108, ADR-0109).

### Security

- A project's worktree settings cannot set `PATH`, loader variables or MARVIN's own variables.

## [0.1.109] - 2026-09-08

### Added

- A session window and a reset for the Practice loop.

## [0.1.108] - 2026-09-08

### Added

- Terminal tabs.

### Fixed

- The terminal's shell owns its terminal device.

## [0.1.107] - 2026-09-08

### Changed

- Practice loop measurements and plan snapshot handling.

## [0.1.106] - 2026-09-07

### Fixed

- Definition-of-done bullets are no longer counted as plan steps.

## [0.1.105] - 2026-09-07

### Added

- Plan milestones as thin slices through the project's own layers.

## [0.1.104] - 2026-09-03

### Added

- Practice cold start: adopt rules confirmed in other projects, and a guide.

## [0.1.103] - 2026-09-03

### Added

- Practice loop phases 2 to 6.

## [0.1.102] - 2026-09-02

### Added

- The Practice loop and a review gate at commit (ADR-0104, ADR-0105).

## [0.1.101] - 2026-09-01

### Fixed

- A plan picked up in a new session keeps its progress.

## [0.1.100] - 2026-09-01

### Added

- `/refine` proposes lessons from a session and writes nothing by itself (ADR-0101).

## [0.1.99] - 2026-09-01

### Changed

- File names mentioned in chat are links with a type icon.

## [0.1.98] - 2026-08-31

### Added

- A button to stop a session and everything it left running.

### Fixed

- Sidebar and session-switching freezes. `CLAUDE.md` was not being given to the model.

## [0.1.97] - 2026-08-31

### Fixed

- The file tree header was pushed under the title bar.

## [0.1.96] - 2026-08-31

### Fixed

- Tools panel sizing.

## [0.1.95] - 2026-08-31

### Added

- More editor parity features and menu items.

## [0.1.94] - 2026-08-31

### Fixed

- Reverted a change that crashed the app.

## [0.1.93] - 2026-08-31

### Changed

- Advisor caveats are conditions on the work, not backlog items.

## [0.1.92] - 2026-08-31

### Fixed

- Advisor consultations can no longer run in the background while work continues.

## [0.1.91] - 2026-08-31

### Fixed

- The advisor must finish before the work it reviews.

## [0.1.90] - 2026-08-31

### Fixed

- A layout loop that froze the app.

## [0.1.89] - 2026-08-31

### Fixed

- Source control, diagnostics and menu items report what they really do.

## [0.1.88] - 2026-08-30

### Fixed

- An invisible button that used a CPU core.

## [0.1.87] - 2026-08-30

### Changed

- One record for advisor caveats.

## [0.1.86] - 2026-08-30

### Fixed

- The terminal survives a project switch.

## [0.1.85] - 2026-08-30

### Changed

- Skill discovery runs on the selected model.

## [0.1.84] - 2026-08-30

### Fixed

- Skill discovery did nothing.

## [0.1.83] - 2026-08-30

### Fixed

- Skills work with OpenRouter.

## [0.1.82] - 2026-08-30

### Fixed

- The graph-first rule stopped applying after a Claude Code update.

## [0.1.81] - 2026-08-30

### Added

- Thinking blocks are shown.

## [0.1.80] - 2026-08-30

### Fixed

- The Terminal tab opened empty.

## [0.1.79] - 2026-08-30

### Fixed

- A 61-second freeze.

## [0.1.78] - 2026-08-30

### Fixed

- Verification runs against the bundled CLI and the registered skills.

## [0.1.77] - 2026-08-30

### Fixed

- The advisor's verdict is read; OpenRouter uses its own model ids.

## [0.1.76] - 2026-08-30

### Fixed

- The busy state clears when a turn completes.

## [0.1.75] - 2026-08-30

### Added

- Plan hub, graph canvas and Obsidian dashboards.

## [0.1.74] - 2026-08-29

### Changed

- Release built without functional changes since 0.1.73.

## [0.1.73] - 2026-08-30

_Tagged, no GitHub release._

### Fixed

- The newest installed Claude CLI is used, and the context window comes from the SDK.

## [0.1.72] - 2026-08-29

### Added

- Setup checks for dependencies and graph hooks, more graph tools, and an update check.

## [0.1.71] - 2026-08-29

### Changed

- The reminder to query the graph escalates when ignored.

## [0.1.70] - 2026-08-29

### Fixed

- Status-bar counts are rebuilt when history is replayed.

## [0.1.69] - 2026-08-29

### Added

- A real terminal and a bottom panel with Problems, Terminal, Preview and Graph tabs.

## [0.1.68] - 2026-08-29

### Added

- Background scouts, implementers on their own worktrees, and Claude plan usage.

### Fixed

- Terminal output, messages sent during shutdown.

## [0.1.67] - 2026-08-29

### Added

- OpenRouter support with your own key, Markdown preview and colour swatches.

## [0.1.66] - 2026-08-29

### Added

- Icon rail layout and a diff-level blast radius tool.

### Fixed

- Switching sessions no longer ends the other turn.

## [0.1.65] - 2026-08-25

### Changed

- Pane actions live in the pane. Agent SDK 0.3.245.

### Fixed

- The session list no longer reads every transcript.

## [0.1.64] - 2026-08-24

### Added

- Skills and plugins remember where they came from and can be updated (ADR-0071).

## [0.1.63] - 2026-08-22

### Changed

- Maintenance release.

## [0.1.62] - 2026-08-15

### Added

- The project can be opened as an Obsidian vault, and AI actions on selected code.

## [0.1.61] - 2026-08-14

### Added

- Backlog kinds and overlap detection, slash-command completion, rendered Markdown in chat.

## [0.1.60] - 2026-07-24

### Added

- A reminder when source reads drift away from the graph.

## [0.1.59] - 2026-07-24

### Added

- The read-only session auditor (ADR-0059).

## [0.1.58] - 2026-07-24

### Changed

- Reliability guards around plugin agents and check-backs.

### Fixed

- A file-tree crash.

## [0.1.57] - 2026-07-23

### Added

- Claude Code plugins, opt-in per project (ADR-0053). The Ultron voice.

## [0.1.56] - 2026-07-09

### Added

- Memory writes through a `remember` tool, plan and backlog panels.

### Security

- A leaked SSH key was removed and a check added to stop the mistake.

## [0.1.55] - 2026-07-02

### Changed

- The assistant verifies before claiming a fix.

## [0.1.54] - 2026-06-28

### Fixed

- A brief health failure no longer resets the app.

## [0.1.53] - 2026-06-27

### Fixed

- "Promote to plan" on a backlog item.

## [0.1.52] - 2026-06-26

### Fixed

- A crash on an empty folder.

## [0.1.51] - 2026-06-25

### Added

- The active plan is given to the model every turn.

## [0.1.50] - 2026-06-25

### Fixed

- A plan step cannot complete while a sub-task is open.

## [0.1.49] - 2026-06-24

### Fixed

- A non-plan reply can no longer replace the plan.

## [0.1.48] - 2026-06-24

### Fixed

- No completion turn for jobs stopped on purpose.

## [0.1.47] - 2026-06-24

### Changed

- When to use browser automation through MCP or the command line.

## [0.1.46] - 2026-06-24

### Fixed

- The browser automation server starts.

## [0.1.45] - 2026-06-23

### Fixed

- Continue resumes the active plan.

## [0.1.44] - 2026-06-23

### Added

- Tasks linked to plan steps, mirrored in the plan file.

## [0.1.43] - 2026-06-22

### Added

- History loads in pages.

## [0.1.42] - 2026-06-22

### Added

- Items noticed while working are captured in the backlog.

### Fixed

- Plan and checklist survive switching chats.

## [0.1.41] - 2026-06-22

### Added

- A plan that persists across turns.

## [0.1.40] - 2026-06-20

### Fixed

- Questions no longer auto-deny after five minutes.

## [0.1.39] - 2026-06-19

### Added

- Optional Playwright MCP browser server, confirm-gated.

## [0.1.38] - 2026-06-19

### Added

- A project backlog.

## [0.1.37] - 2026-06-18

### Fixed

- Turns started by the server reach an idle window.

## [0.1.34] - 2026-06-18

### Added

- A context usage panel.

### Fixed

- Stop always stops; one job cannot end another turn.

## [0.1.33] - 2026-06-17

### Fixed

- One live turn per session.

## [0.1.32] - 2026-06-14

### Changed

- Project memory holds durable facts only.

## [0.1.31] - 2026-06-14

### Fixed

- Project graph lifecycle and first-message size.

## [0.1.30] - 2026-06-14

### Added

- Clickable answers to questions.

## [0.1.29] - 2026-06-13

### Fixed

- No approve button on a finished plan.

## [0.1.28] - 2026-06-13

### Fixed

- Plan title taken from its heading.

## [0.1.27] - 2026-06-13

### Added

- Two-level to-do and plan.

## [0.1.26] - 2026-06-12

### Added

- Plan card.

### Fixed

- A sidebar crash.

## [0.1.25] - 2026-06-11

### Added

- Save a plan to a file; collapse and dismiss it.

## [0.1.24] - 2026-06-11

### Added

- Plan separately from execution.

## [0.1.23] - 2026-06-11

### Added

- Background jobs and skills fetched from git.

## [0.1.22] - 2026-06-11

### Added

- Ask, Agent and Plan modes; per-project skills.

## [0.1.21] - 2026-06-10

### Fixed

- Diff gutter and review clearing.

## [0.1.20] - 2026-06-10

### Changed

- Agent change review in its own window.

## [0.1.19] - 2026-06-10

### Fixed

- The app owns its port and reports its version.

## [0.1.18] - 2026-06-10

### Added

- Accept or reject agent edits hunk by hunk.

## [0.1.17] - 2026-06-10

### Added

- Separate reasoning effort for executor and advisor.

## [0.1.16] - 2026-06-04

### Fixed

- Scheduled wake-ups start a turn.

## [0.1.15] - 2026-06-01

### Changed

- Background Bash is refused at the gate.

## [0.1.14] - 2026-05-30

### Added

- Scheduled wake-ups, read-only workflows, effort levels, two graphs per project, project skills.

## [0.1.13] - 2026-05-21

### Fixed

- Version written into the app at build time.

## [0.1.12] - 2026-05-21

### Changed

- The app installs to ~/Applications.

## [0.1.11] - 2026-05-20

### Added

- First-launch setup screen.

## [0.1.10] - 2026-05-20

### Changed

- Release pipeline changes only.

## [0.1.9] - 2026-05-20

### Added

- Release signing with minisign.

### Security

- Third tier of audit findings fixed.

## [0.1.8] - 2026-05-20

### Security

- Second tier of audit findings fixed: environment scrubbing and redaction.

## [0.1.7] - 2026-05-20

### Added

- ANSI colour in the terminal and syntax highlighting for Python, Markdown and YAML.

### Security

- First tier of audit findings fixed.

## [0.1.6] - 2026-05-20

### Changed

- First tagged release in this series.

## Earlier

0.1.5 and before were not tagged in this series; see the
[development log](./development-log.md). The tags `v1.2.0` and `v1.3.0` are
stray early experiments and are not releases of this line. Numbers 0.1.35 and
0.1.36 were skipped.

[Unreleased]: https://github.com/RobertIlisei/MARVIN/compare/v1.4.6...HEAD
[1.4.6]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.6
[1.4.5]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.5
[1.4.4]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.4
[1.4.3]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.3
[1.4.2]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.2
[1.4.1]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.1
[1.4.0]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.4.0
[1.1.5]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.1.5
[1.1.4]: https://github.com/RobertIlisei/MARVIN/tree/v1.1.4
[1.1.3]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.1.3
[1.1.2]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.1.2
[1.1.1]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.1.1
[1.1.0]: https://github.com/RobertIlisei/MARVIN/tree/v1.1.0
[1.0.0]: https://github.com/RobertIlisei/MARVIN/releases/tag/v1.0.0
[0.1.119]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.119
[0.1.118]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.118
[0.1.117]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.117
[0.1.116]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.116
[0.1.115]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.115
[0.1.114]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.114
[0.1.113]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.113
[0.1.112]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.112
[0.1.111]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.111
[0.1.110]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.110
[0.1.109]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.109
[0.1.108]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.108
[0.1.107]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.107
[0.1.106]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.106
[0.1.105]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.105
[0.1.104]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.104
[0.1.103]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.103
[0.1.102]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.102
[0.1.101]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.101
[0.1.100]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.100
[0.1.99]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.99
[0.1.98]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.98
[0.1.97]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.97
[0.1.96]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.96
[0.1.95]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.95
[0.1.94]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.94
[0.1.93]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.93
[0.1.92]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.92
[0.1.91]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.91
[0.1.90]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.90
[0.1.89]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.89
[0.1.88]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.88
[0.1.87]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.87
[0.1.86]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.86
[0.1.85]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.85
[0.1.84]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.84
[0.1.83]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.83
[0.1.82]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.82
[0.1.81]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.81
[0.1.80]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.80
[0.1.79]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.79
[0.1.78]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.78
[0.1.77]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.77
[0.1.76]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.76
[0.1.75]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.75
[0.1.74]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.74
[0.1.73]: https://github.com/RobertIlisei/MARVIN/tree/v0.1.73
[0.1.72]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.72
[0.1.71]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.71
[0.1.70]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.70
[0.1.69]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.69
[0.1.68]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.68
[0.1.67]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.67
[0.1.66]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.66
[0.1.65]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.65
[0.1.64]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.64
[0.1.63]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.63
[0.1.62]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.62
[0.1.61]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.61
[0.1.60]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.60
[0.1.59]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.59
[0.1.58]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.58
[0.1.57]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.57
[0.1.56]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.56
[0.1.55]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.55
[0.1.54]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.54
[0.1.53]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.53
[0.1.52]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.52
[0.1.51]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.51
[0.1.50]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.50
[0.1.49]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.49
[0.1.48]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.48
[0.1.47]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.47
[0.1.46]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.46
[0.1.45]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.45
[0.1.44]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.44
[0.1.43]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.43
[0.1.42]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.42
[0.1.41]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.41
[0.1.40]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.40
[0.1.39]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.39
[0.1.38]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.38
[0.1.37]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.37
[0.1.34]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.34
[0.1.33]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.33
[0.1.32]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.32
[0.1.31]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.31
[0.1.30]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.30
[0.1.29]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.29
[0.1.28]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.28
[0.1.27]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.27
[0.1.26]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.26
[0.1.25]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.25
[0.1.24]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.24
[0.1.23]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.23
[0.1.22]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.22
[0.1.21]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.21
[0.1.20]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.20
[0.1.19]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.19
[0.1.18]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.18
[0.1.17]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.17
[0.1.16]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.16
[0.1.15]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.15
[0.1.14]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.14
[0.1.13]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.13
[0.1.12]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.12
[0.1.11]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.11
[0.1.10]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.10
[0.1.9]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.9
[0.1.8]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.8
[0.1.7]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.7
[0.1.6]: https://github.com/RobertIlisei/MARVIN/releases/tag/v0.1.6
