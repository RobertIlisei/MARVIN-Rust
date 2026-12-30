## What and why

<!-- What this changes, why, and the issue or decision record it relates to. -->

## Done when

<!-- 3 to 5 checkable statements (docs/development/definition-of-done.md). -->

- [ ]

## How it was checked

- [ ] In `rust/`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
- [ ] In `macos/`: `swift build` and `swift run MARVINTests` (if Swift changed)
- [ ] Screenshots attached (if the interface changed), without personal paths or other projects

## Review points (REVIEW.md)

- [ ] No change to the permission gate, the tool policy or credential handling, or a decision record covers it
- [ ] New or changed routes are in `docs/reference/api.md`
- [ ] Documents, roadmap and changelog are updated where this affects them
