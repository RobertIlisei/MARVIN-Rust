# Words

| Word | Meaning | In the code |
|---|---|---|
| engine | The program behind the window | `rust/app`, `marvin-engine` |
| turn | One user message and everything until the answer ends | `rust/turns`, `rust/runner` |
| gate | The check that every tool call passes before it runs | `rust/runner/src/gate.rs`, `rust/policy` |
| session meta | The small file beside a transcript: tree, posture, last outcome | `rust/sessions` |
| program | In comments, the `claude` program that runs a turn | `rust/claude-cli` |
| the original | In comments and test names, the expected behaviour that the recorded test cases hold | `*/tests/fixtures` |
