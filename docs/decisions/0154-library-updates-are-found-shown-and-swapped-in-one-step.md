# ADR-0154 — Updates of skills and plugins are looked for, shown before they are installed, and swapped in one step

**Status:** Proposed (built and tested, the app's part against a real engine and made-up repositories) · **Date:** 2026-12-29

## Context

A skill is text that the assistant follows. An update is new instructions from outside, so nobody may get them unseen. At the same time a person should not have to ask for news by hand, and many installed items have no recorded source although other files on the same Mac prove one.

Plugins are shared with Claude Code, which has a command for updates. Checked with `claude` 2.1.358, a throwaway home folder and a local marketplace:

- `claude plugin update <plugin>` takes no commit. It installs what the source holds at that moment.
- It compares version numbers only. Content that changed under the same version is "already at the latest version".
- It does not find a plugin whose marketplace is not registered with it, and MARVIN can install such plugins.
- It leaves the folder of the replaced version in place with a file `.orphaned_at` in it.

## Decision

**Finding**

1. **A found source is a proposal.** MARVIN looks at the marketplace that a plugin's registry key names, at the skills lock file `~/.agents/.skill-lock.json`, at the Git remote of a skill's own folder, and at an identical copy inside an installed plugin. The user can also name a repository to compare with. Nothing is recorded until the user confirms, one by one or all at once. MARVIN ships no list of repositories. Without a source a skill is "yours, no source" and is left alone.
2. **A quiet look once a day,** in the background, at low priority, with limits on time and size. It is on by default; one switch turns it off. It asks each recorded address for its newest commit, fetches only what moved, and sends nothing but the Git request. Skills inside a project are looked at only when the user asks, because their record is a file of that repository, and a repository must not choose what MARVIN contacts.
3. **No answer is a quiet state.** What was known stays on screen, and nothing raises an alarm.

**Showing**

4. **An update is shown before it is installed:** from and to, the changed files, the difference in the text, and apart from them what deserves attention: new or changed scripts, programs, MCP servers, hooks, commands, agents and settings, a wider tool list, new addresses, links, hidden characters, and text too long to show. New addresses are named by site, with their number and whether the installed version names that site already. The names of the well-known XML vocabularies are not addresses in this sense, and neither are the links of the well-known licence texts in a licence file, compared by host and by how the path starts. Any other address in a licence file is reported, because the assistant can read that file too. What is left out does not make an address known either.
5. **What is installed is the copy that was shown.** The preview names a digest of the whole tree: paths, contents, executable bits and links. Installing takes that digest and that copy. When the copy, the installed version or the newest known version is another one, nothing is installed and the change is shown again.

**Installing**

6. **One step, and a way back.** The new copy is made beside the installed one, checked against the digest, and the two folders are exchanged by one system call. A note is written first, so that the next start completes or drops a swap that was cut off. The unfinished copy of an install that was cut off is cleared away at the same moment, once it is an hour old. The last two versions are kept. Going back also skips the version that was left.
7. **Changes the user made are never overwritten silently.** The user keeps them, takes the new version, or cancels. Adding a skill whose folder is there already is refused with the code `exists` and points to its update. Where MARVIN has no record of the content that was fetched, it says that it cannot tell.
8. **MARVIN writes the plugin registry itself,** because of the facts above: with the program's command, what is shown would not be what is installed. MARVIN changes the entries of that one plugin, keeps every field it does not know, replaces the file by one rename, reads it again before and after, and repeats when another program wrote in between. A replaced folder is marked as Claude Code marks it. A plugin that Claude Code updated counts as unchanged by the user.
9. **Nothing updates silently.** "Update by itself" is off for every item, and the user switches it on per item. It never installs an update that has attention points or meets changes the user made, never one of a project's own skills, and the row says when it happened. "Update all" leaves the same items out and names them. "Skip this version" and "Stay on this version" exist per item.

**Who and what is trusted**

10. **Only the user, in the app.** Every local program may read the state, `GET /api/library/updates`. The other `/api/library/` routes, `POST /api/skills/add` and `POST /api/plugins/install` need the user's own hand in an engine that has the app's key. Without a key "Update by itself" cannot be switched on. A tab is refused these routes and MARVIN's folder with fetched and kept copies.
11. **A repository is untrusted.** An address goes behind `--`; only `https`, `http`, `ssh`, `git` and `file` are allowed. No hooks, submodules, templates, file filters or prompts. The number and size of files are read before anything is written out. A marketplace entry that names a commit is fetched at that commit; one that names a command is refused. Nothing from a repository runs.

**The review**

12. **When something needs a look, there is one review and no "Update all".** The sheet lists everything that waits, says what is new in plain words, and has the whole difference behind a fold. Its groups have a tick each: text and links are ticked at the start; scripts, programs, hooks, MCP servers, settings, hidden characters and everything else are not; what was changed on this Mac is decided for each item and never by a group. One button installs what is ticked, one after another. Before each, the version is fetched again and goes in only when its digest, its attention points and the copy here are the ones that the sheet showed. A tick is for that version only.
13. **A source that has an item no more is said once.** The installed copy keeps working. "Stop asking" keeps it and does not contact that source again. "Remove" asks first: a skill's folder goes to the Trash, and a plugin leaves the list that MARVIN shares with Claude Code, its folder marked as in rule 8. The engine removes only what its source has no more.

## Consequences

- An installed version can be older than the newest one, when the source moved after it was shown. The next look says so.
- The kept versions use disk space, at most two copies per item.
- "Update all" and a ticked row of the review install content whose text the user may not have opened. They take only versions that were on screen, and the review says what each brings.
- A new version counts at the latest from a tab's next message, because every turn builds its skills and plugins anew. A running turn keeps the text it has read; a skill it opens later may be the new one.
- Another program's write to the registry can be lost only between two readings of the file. The second reading notices it.
- To install a skill anew, the user deletes its folder first. Of a marketplace plugin with several skills nothing is installed while one of them is there.

## Where it is enforced

- `rust/settings/src/library/`: `source.rs` (1, 4), `mod.rs` (2, 3, 5, 7, 9, 13), `review.rs` (4), `swap.rs` (6, 8, 13), `tree.rs` (5), `store.rs`. `rust/settings/src/skill_installer.rs`: `refuse_existing` (7). `rust/settings/src/git.rs` (11), `rust/settings/src/registry.rs` (8).
- `rust/app/src/settings.rs`: `only_the_user`, `look_for_updates`. `rust/policy/src/supervisor_boundary.rs` (10).
- `macos/MARVINLogic/LibraryUpdates.swift`, `macos/MARVINLogic/LibraryReview.swift` (12, 13); `macos/MARVIN/LibraryUpdatesModel.swift`, `macos/MARVIN/LibraryUpdatesUI.swift`, `macos/MARVIN/LibraryReviewSheet.swift` (12).
- Tests: `rust/settings/tests/library.rs`, `rust/settings/tests/install.rs`, `rust/app/tests/routes/user_key.rs`; `macos/MARVIN/LiveCheckLibrary.swift` presses the panes' buttons against a real engine.

## Alternatives not taken

- **`claude plugin update` for plugins:** one program would write the registry. It cannot install a named commit and does not see a change under the same version number.
- **Install the newest commit and show it afterwards:** the assistant could follow the text before the user has read it.
- **A list of well-known repositories to search:** it would put other people's projects into MARVIN.
- **Merge the user's changes with the new version:** a wrong merge of instructions is hard to see. Two versions side by side are clearer.
