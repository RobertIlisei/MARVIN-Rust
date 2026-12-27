# MARVIN Rust

The engine of [MARVIN](https://github.com/RobertIlisei/MARVIN), a pair-programming
assistant for the Mac, rewritten in Rust. **In development: there is no release yet.**

MARVIN Rust runs beside the normal MARVIN and shares nothing with it but the
Claude login: its own port (3130), its own data folder (`~/.marvin-rust`) and,
when it is finished, its own app.

## What is here

| Folder | Content |
|---|---|
| `rust/` | The engine, one crate per area. [`rust/MAP.md`](rust/MAP.md) lists what each crate covers and how it was checked |
| `rust/DECISIONS.md` | Where the Rust version differs from the original on purpose |
| `macos/` | The Mac app (SwiftUI) |
| `docs/` | MARVIN's guides and design decisions; many still describe the original engine |

The original engine (TypeScript) is not in this repository. The comparison
programs in the `difftest` folders and `rust/bench` need it beside this code, so
they only run in the development checkout.

## Build and test

```bash
cd rust
cargo build --release -p marvin-engine
cargo test --workspace
```

Real turns with Claude are off unless `MARVIN_RUST_ALLOW_TURNS=1` is set. No test
starts the real Claude.

## License

See [LICENSE](LICENSE).
