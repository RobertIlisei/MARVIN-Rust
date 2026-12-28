# ADR-0144 — Rewind to a message

Date: 2026-12-27. Status: accepted, shipped in 1.4.0.

## Context

MARVIN could only accept or reject a session's file changes (ADR-0034). A turn
that went wrong left the user with a conversation the model kept reasoning from
and files to sort out by hand.

## Decision

From any earlier message of the user's: **conversation and files**,
**conversation only**, or **files only**, with one undo.

### Files: hidden git snapshots, not SDK file checkpointing

| | SDK `enableFileCheckpointing` + `rewindFiles` | Hidden git trees per turn |
|---|---|---|
| Edits by Bash, formatters, code generators | not tracked | captured |
| When it can run | needs a live query of that session | any time |
| Someone else's later edit to the same file | not detected | detected between turns, left alone |
| Undo | none | a snapshot taken before restoring |
| Cost | in the SDK | two snapshots per turn; needs git |

The SDK's way would restore an incomplete set without saying so, and write over
later edits. Both are unsafe for "put my files back".

`rewind-git.ts` writes each checkout state as a **tree object** through a
private copy of the index, pinned under `refs/marvin/rewind/<session>/`. A ref
to a tree is in no log and no branch listing, is not pushed by a normal push,
and leaves HEAD, branches and the user's index alone. Git hooks are disabled
for these calls. Never captured: ignored files, secret-named files (`.env*`,
keys, credential files), files over 5 MB, nested repositories, `.marvin/`,
`graphify-out/`. A capture stops at 15 s, 5,000 changed files or 100 MB. The
last 50 turns of a session are kept; closing the tab deletes them.

**How long a turn waits** (amended 2026-12-27: with 3 s awaited before the SDK
query, about one turn in five on a busy Mac had no file rewind). The turn starts
at once and the first snapshot is taken beside it, with 15 s. Only a call that
can change the checkout waits for it, after the gate allowed it: what the
read-only rule would refuse, except an implementer and the creation of its tree.
Every such call waits on the same snapshot. Past the limit it goes ahead and the
snapshot is never recorded; a stopped turn ends the wait. The user's own hooks
can write without any call the gate holds, so with one configured the turn waits
at start, 3 s at most. The closing snapshot is not awaited by the turn's
end: the next turn's first snapshot waits for it (or gives it up), and a rewind
waits for it. A message with no snapshot says why.

A checkout whose index stat data is stale made every snapshot re-read those
files, because the private index was thrown away. The refreshed copy is now
kept in the checkout's git dir (`marvin-rewind-index.<identity of the real
index>`), used only while the real index is that same file. It holds the real
index's entries (a refresh changes stat data only); the user's index is never
written. On a synthetic repository (30,000 text files, 900 MB of binaries,
all touched): 2.9 to 3.8 s once, then 0.2 to 0.3 s. A capture that runs out of
time refreshes the kept index in the background.

**Attribution.** A file is restored only if every change to it since the
message happened inside this session's own turns (or an earlier rewind of its
own). Anything that moved between turns, a file saved in MARVIN's editor while
a turn ran, and everything from a turn that overlapped another session's turn
or background job in the same checkout is listed as left alone. A file is also
left alone when the disk no longer matches the snapshot just taken, or when a
folder above it has become a link.

**Refused** while the tab has a turn or a background job; when HEAD moved since
the message (restoring would half-undo commits); in a shared checkout while
another session there is working; and when the file list changed after it was
shown.

### Conversation: fork, never cut

The SDK session is forked (`forkSession`, `upToMessageId`) at the last entry
before the message and the next turn resumes the fork; the first message gets a
fresh session. The original SDK session and the JSONL transcript keep every
line. A `turn.rewound` record names the session to resume (so it survives a
restart) and `applyRewinds` hides the rewound lines from
`GET /api/sessions/[sessionId]`; the chat shows "Rewound here".

Checked live on SDK 0.3.354 (2026-12-27, Haiku, scratch directory): a stream
entry's `uuid` is in `getSessionMessages`; forking at the first reply left the
original with 4 messages and the fork with 2; the resumed fork knew only the
first turn.

### What follows the conversation, and what stays

- Forgotten: scope-met and attention marks, skills recorded as run after the
  message, the person's or a tab's wakeups armed after it. Said once to the
  model on its next turn: what was rewound and which files stay changed.
- Files restored: `lastEditAt` moves, so reviews must run again.
- Stays: the plan spine, project memory, backlog, costs, background work
  already finished, and anything outside the checkout (databases, containers,
  pushed commits).

### Only the user

`POST /api/sessions/rewind` needs the client header and the per-boot capability
token (ADR-0127), and `/api/sessions` is a path the gate refuses every tab. No
tool, skill or supervisor verb reaches it.

## Limits

- An edit made outside MARVIN's editor (another editor, a terminal, MARVIN's
  own file tree operations) **while a turn is running** looks like the turn's
  own. The file list is shown before anything is changed, and undo restores it.
- A message steered into a running turn opens no turn and cannot be rewound to.
- `git push --mirror` would push the hidden refs.
- A checkout too large to snapshot in 15 s holds the first change of every turn
  that long and has no file rewind.
- Change detection is git's own: a file rewritten at the same size with its old
  modification time, within the same second, looks unchanged, as to `git status`.
- Forking at a message from before an SDK compaction is untested.
- Session summaries, the practice loop, the auditor and the supervisor read the
  raw transcript and still see rewound turns.
- Undo ends at the next message. It does not re-arm cancelled wakeups.

## Scope of Done

- [ ] A user message offers "Rewind to here" on hover and in its context menu,
      and a sheet lists the exact files before anything changes.
- [ ] Each of the three choices does what it says; shell-made changes are
      restored; outside changes are listed and left.
- [ ] HEAD, branches and the index are unchanged; the refs show in no log or
      branch listing and are deleted on close.
- [ ] After a reload and a restart the chat and the model agree, with a marker.
- [ ] One undo brings both back.
- [ ] A tab cannot call the route.
