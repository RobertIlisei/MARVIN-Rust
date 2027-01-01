# Map of the engine

`rust/` is one Cargo workspace. What each crate does is in
[Architecture](../docs/getting-started/architecture.md#the-engines-crates). Start with
`app/src/routes.rs` for a request and `runner/src/run.rs` for a turn.

| Read this | For |
|---|---|
| [DECISIONS.md](DECISIONS.md) | the rules that comments cite as `RUST-NNN` |
| [GLOSSARY.md](GLOSSARY.md) | words in the code |
| [REPLACE.md](REPLACE.md) | the engine inside MARVIN.app: environment, port, lock |
| [claude-cli/PROTOCOL.md](claude-cli/PROTOCOL.md) | how the engine speaks with the `claude` program |
| [policy/README.md](policy/README.md) | the safety rules: how to call them, limits, tests |
| [settings/README.md](settings/README.md) | models, sign-in, skills, plugins: what to keep in mind |
| [bench/README.md](bench/README.md) | whole invented turns, load and the graph tools on a large project |
| [Testing](../docs/development/testing.md) | how to run the tests |

No test starts the real `claude`. In a test binary `claude-cli/src/test_net.rs` stops
the test for any program but a stand-in, and `guard/` puts stand-ins in front of the
programs that write to outside services.
