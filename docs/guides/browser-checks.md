# Browser checks and their recordings

When MARVIN verifies UI work in a browser, it records the run. The final message
of the turn lists the files; click one to review the check without rerunning it.

- `video.webm` plays in your default browser.
- The `.png` screenshots open in MARVIN's editor. `failed.png` is the page at the
  step that failed, `final.png` the page at the end of a passing run.
- `index.md` lists the URL, the steps, the result and the files.

## Where they are

`<project>/.marvin/recordings/<session>/<timestamp>/` (times are UTC), also for
tabs working in their own worktree. The folder is ignored by git through the
clone's `.git/info/exclude`. MARVIN keeps the newest 20 runs and at most 500 MB
per project and removes the oldest; to keep one, copy it elsewhere.

## Setup

Playwright and its Chromium must already be on the machine:

```bash
npx playwright install chromium
```

MARVIN never installs them itself. If they are missing, or the browser is older
than the Playwright that would drive it, the check says so.

## What a recording contains

Everything that was visible on the page. Typed values are left out of the text
files, and password fields are masked by the browser, but any other data on
screen is in the pictures. Use test data.

## Running one yourself

```bash
node ~/.marvin/core-skills/skills/browser/record.mjs http://127.0.0.1:5173/ steps.json
```

Run it from the project folder. The steps file and its actions are described in
the `marvin:browser` skill. See [ADR-0148](../decisions/0148-browser-checks-leave-a-recording.md).
