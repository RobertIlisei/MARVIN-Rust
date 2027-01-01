# marvin-settings

Models, sign-in, Honeycomb, skills, plugins and slash commands. The routes are in
`rust/app/src/settings.rs`. Environment, home folder, keychain and network are handed in
through `Ctx`, so a test touches none of the real ones.

What to keep in mind:

- `SKILL.md` over 4 MiB, or not a regular file, is skipped. Walking and hashing have
  limits.
- A value in `honeycomb.json` that is no text reads as not configured.
- A stored settings file that cannot be read is moved beside itself
  (`.unreadable-<time>`) before a new one is written.
- A stored file holding something that JSON cannot carry (`1e400`, a lone surrogate) is
  not rewritten.
- Writes run one at a time.
- `safety.rs` decides what an installer may fetch and where it may write. Changes to it
  need a security review.
