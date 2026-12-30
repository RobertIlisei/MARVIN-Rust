# ADR-0148 — A check in the browser leaves a recording

**Status:** Accepted · **Date:** 2026-12-27

## Context

A tab that changed a page says that it checked the page in a browser. The user sees only that sentence. To believe it, the user has to start the project and click through the same steps.

## Decision

1. **The skill `marvin:browser` brings a script, `record.mjs`,** and tells MARVIN to end the check of a page with a recorded run and to put the paths into the final message.
2. **The call is `node record.mjs <url> [steps.json]`.** The browser runs without a window. The steps are a small fixed set: `goto`, `click`, `fill`, `press`, `select`, `hover`, `wait`, `expect` and `screenshot`, at most 50. Only `http` and `https` are opened, and `goto` stays on the same origin.
3. **It is an ordinary shell command,** with the address in plain sight, and passes the gate as such ([ADR-0004](./0004-structural-confirm-gate.md)).
4. **The result is a folder:** `.marvin/recordings/<session>/<time>/` with the video, the screenshots, a manifest and an index. It lies in the project folder also when the check ran in a worktree, so it stays when the worktree is removed. A failed run is kept as well.
5. **Git does not see it.** The folder goes into the clone's own exclude file and never into the project's `.gitignore`.
6. **Old runs are removed:** the newest 20 stay, and at most 500 MB. Only folders with the script's own mark and only files that it made are touched, and never the run just written.
7. **Secrets are kept out of the text.** Typed and selected values are never written. A user name and a password in the address, parameters with a secret-looking name, and fragments that carry values are blanked. There is no trace of the browser, because a trace contains headers and typed values.
8. **It writes only below the project.** It refuses the home folder and folders that are links.
9. **It installs nothing.** When no browser fits, it says which command installs one.
10. **In the app a link to a video opens outside the editor,** in the program that the system uses for it. Pictures open in the editor.

## Consequences

- A change of a page can be reviewed by opening a link.
- The video and the pictures show what was on the screen, also a secret. The skill says so.
- **Limit:** this is a rule in a skill and not a gate. MARVIN can check a page without recording it.
- What the fixed steps cannot do needs a script of its own or the browser server of [ADR-0045](./0045-playwright-mcp-gated.md). Those leave no recording.
- A run that was killed leaves a folder that says "incomplete". It is removed under rule 6 like the others.

## Where it is enforced

- `rust/context/src/texts/record.mjs`: the script. `rust/context/src/core_skills.rs`: written beside the skill. `rust/context/src/texts.rs`: the text of the skill.
- `rust/runner/src/options.rs`: `MARVIN_PROJECT_DIR` and `MARVIN_SESSION_ID`, which tell the script where to write.
- `macos/MARVINLogic/ChatMarkdown.swift`: `isVideo`. `macos/MARVIN/Bridge.swift`: opens it. Tests in `macos/MARVINTests/main.swift`.

## Alternatives not taken

- Record through the browser server: it is off by default, and it would record everything and not the check.
- A trace of Playwright: more detail, with headers and typed values in it.
- Convert the video to another format: it needs one more program, and every browser plays this one.
