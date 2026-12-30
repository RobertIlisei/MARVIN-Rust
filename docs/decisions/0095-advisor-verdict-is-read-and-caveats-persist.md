# ADR-0095 — The advisor's verdict is read, and its caveats are written down

**Status:** Accepted · **Date:** 2026-08-30

## Context

That a consult took place says nothing about what it answered. A `reject` would open the same gate as a `go`. The caveats of the answer are only in the context window, where a compaction can drop them, and the main model is left to remember them.

## Decision

1. **The answer is read.** When an advisor dispatch returns, the engine reads the verdict: `go`, `go-with-caveats` or `reject`. The advisor ends its reply with a fenced `marvin-verdict` block that holds `verdict:` and `caveats:`. If the block is missing, the "Verdict" section of the text is read instead. An answer without a verdict is `unparsed`: it is logged and nothing else happens. The log also holds the advisor's model and whether the block was there, so a model that does not follow the format can be found.
2. **Caveats are written to disk at once.** For `go-with-caveats` and `reject`, up to 10 caveats are added to `<project>/.marvin/advisor-caveats.md`; when none can be told apart, the whole verdict text is. The file is only added to. They also become conditions on the open work ([ADR-0100](./0100-advisor-caveats-are-conditions-not-backlog.md)).
3. **The model is told what happened.** The result of the dispatch gets a line with the verdict, the number of caveats and where they are. If the file could not be written, the line says that the caveats exist only in the context window and must be acted on or told to the user now. A failed write is never silent.
4. **A `reject` stops the next edit once.** The next `Edit` or `Write` on a path of the advisor rule ([ADR-0094](./0094-advisor-dispatch-uses-the-registered-agent.md)) is refused one time, so that the verdict is read. After that it goes through. The main session has to say that it overrides the advisor, and why. The decision is the user's, not the advisor's.
5. **A second consult in the same turn is refused once.** After a verdict was read, the next advisor dispatch of the turn is refused one time: one consult gives one answer, and the first answer has to be dealt with. A further attempt goes through. An `unparsed` answer does not count as a verdict.
6. **A background receipt is not an answer.** If a dispatch returns only the note that it was started, the engine says that the consult has not been done.

## Consequences

- A rejection cannot pass unnoticed, and cannot block the work for good either.
- The caveats survive a compaction and the end of the session, in a file that nothing trims.
- A caveat after the tenth is not listed by itself. The chat holds the full answer.
- The reading of free text is a guess. An answer without the block can be read wrongly.
- A receipt of a background start counts as a verdict for rule 5, although its message asks for a new dispatch, so the first new dispatch is refused once. The gate refuses a registered advisor in the background, so this happens only with a general agent used as an advisor.
- The advisor's prompt and the message of rule 4 still say that caveats go to the backlog. The code does not do that ([ADR-0100](./0100-advisor-caveats-are-conditions-not-backlog.md)).

## Where it is enforced

- `rust/hooks/src/advisor.rs`: `read_verdict`, `extract_verdict_section`, `classify_verdict`. Tests: `rust/hooks/tests/advisor.rs`.
- `rust/hooks/src/design.rs`: `check_advisor_reject`, `check_advisor_reconsult`. Tests: `rust/hooks/tests/design.rs`.
- `rust/hooks/src/texts.rs`: the messages. `rust/runner/src/agents.json`: the format the advisor is asked for.

## Alternatives not taken

- **Block until the advisor says `go`:** the advisor would decide instead of the user.
- **Check that a caveat was carried out:** a hook cannot judge that, and the judgement is the user's.
- **Keep only the serious caveats:** the reader compares text and cannot tell which one matters.
- **Ask the main model to save the caveats:** it forgets, and that is the failure this record is about.
