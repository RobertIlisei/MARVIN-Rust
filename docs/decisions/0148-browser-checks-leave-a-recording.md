# ADR-0148 — Browser checks leave a recording

- Status: accepted
- Date: 2026-12-27

## Context

A tab that changed UI reports that it checked the page in a browser. All the user
could see of that check was the sentence, and at best a screenshot in `/tmp`.
Reviewing the tab meant starting the app and clicking through it again.

## Decision

**`marvin:browser` ships a script, `record.mjs`, and tells the model to end its
visual verification with a recorded run whose paths it puts in the final
message.**

- `node record.mjs <url> [steps.json]`: headless Chromium, a small fixed set of
  actions, a video (`video.webm`), named screenshots, `manifest.json` and
  `index.md` under `<project>/.marvin/recordings/<session or name>/<timestamp>/`.
- The URL is a command-line argument, so the permission gate reads it as it
  reads `npx playwright screenshot <url>`. The gate is unchanged: the command is
  `confirm` in `gated` mode like any Playwright shell use, and a subagent cannot
  run it.
- The script is JavaScript held in `browser-record-script.ts`, written beside
  the skill's `SKILL.md`, so it matches the running version (ADR-0118).
- The sidecar sets `MARVIN_PROJECT_DIR` and `MARVIN_SESSION_ID` on each turn.
  A recording made from a tab worktree lands in the project root and survives
  the worktree's removal (ADR-0107); the command never names the main checkout,
  so containment does not ask.
- `**/.marvin/recordings/` goes into the clone's `info/exclude`, never the
  project's `.gitignore`.
- Retention per project: the newest 20 runs and at most 500 MB. Only run
  folders whose manifest carries the script's marker are touched, and only the
  files the script made. The run just written is never removed.
- Secrets: typed and selected values are never written (manifest, index, error
  text); URL credentials, secret-looking query values and fragments holding
  values are redacted; no storage state, no headers, no Playwright trace (a
  trace holds both). The pictures show what was on screen, and the skill says so.
- The script downloads and installs nothing. It uses a Playwright already on the
  machine; with none that matches an installed browser it says to run
  `npx playwright install chromium`.
- In the app, a chat link to a video opens outside the editor: `.webm` in the
  default browser (AVKit and QuickTime cannot play it), `.mp4`/`.mov`/`.m4v` in
  their default app. PNGs already open in the editor's image preview.

## Consequences

- Positive: a UI tab can be reviewed by clicking two links.
- Negative / trade-offs: recording is a rule in a skill, not a gate; a model can
  still verify without recording. The steps cover ordinary flows only; anything
  else still needs a scripted check or the MCP, which leave no recording. The
  browser loads whatever the page under test loads. A killed run can leave a
  folder that only the retention removes.
- Follow-ups: whether tabs record often enough to need a close-time check; a
  list of a session's recordings in the app.

## Alternatives considered

- Recording through the Playwright MCP: it is off by default (ADR-0045) and its
  video flags would record every turn's browsing, not the check.
- A Playwright trace: richer, but it stores request headers and typed values,
  and needs the trace viewer to open.
- Converting to mp4: depends on an ffmpeg with an H.264 encoder being installed,
  for a format the browser already plays.

## Scope of Done

- [x] `record.mjs` is written with the core skills and one real run produced a video, screenshots, manifest and index.
- [x] Tests cover the manifest, retention, path safety and redaction.
- [x] The skill text tells the model to record, to link plain paths, and what the video shows.
- [x] The gate treats the command like the existing Playwright shell use.
- [ ] Clicking a recording link in the installed app plays it (built and unit-tested; not run in an installed app).

## Related

- `sidecar/packages/runtime/src/browser-record-script.ts`, `core-skills.ts`, `sdk-runner.ts`
- `macos/MARVINLogic/ChatMarkdown.swift`, `macos/MARVIN/Bridge.swift`
- ADR-0045, ADR-0107, ADR-0118; guide `docs/guides/browser-checks.md`
