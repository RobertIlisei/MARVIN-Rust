//! What the hooks say to the model. `\u{1}` marks a place that `fill` fills in.

pub(crate) const GP_PROBLEM_READ: &str = "whole-file \u{1} of \u{1} (\u{1})";
pub(crate) const GP_POINTED: &str = " — the graph did point here; read the lines it named";
pub(crate) const GP_SEARCH: &str = "\u{1} over \u{1} — no graph result this turn points into it";
pub(crate) const GP_MSG: &str = "graph-pointer (ADR-0124): \u{1}\u{1}. You have queried the graph this turn — now read what it points at, narrowly. Read a line range instead: `sed -n 'X,Yp' <file>` (≤ \u{1} lines) at the source_location the graph returned, or the Read tool with offset/limit. To find something the graph has not shown you yet, ask it: `graph_search` with words, `graph_lookup` with a name, `graph_affected` for callers — then search only the file or directory it names";
pub(crate) const GP_EXAMPLE: &str = " (e.g. `rg -n <pattern> \u{1}`)";
pub(crate) const GP_TAIL: &str = ". Tests, builds, git, logs and files you created this turn are never refused.";
pub(crate) const DRIFT_NUDGE: &str = "[graphify drift — advisory] You have opened \u{1} previously unseen source files/searches since your last graph query. If you are still LOCATING things — asking where something lives, who calls it, or what a change would touch — a `mcp__marvin-graph__` query (`graph_search` with words, `graph_lookup` with a name, `graph_affected` for callers) answers that in a few hundred tokens instead of thousands per file. Golden Rule 7.";
pub(crate) const DRIFT_DENY: &str = "graphify-drift: \u{1} previously unseen source files/searches since your last graph query, after \u{1} advisory nudge(s). Run ONE `mcp__marvin-graph__` query before continuing: `graph_search` to locate, `graph_affected` for who-calls-this, `graph_change_impact` for the blast radius of a whole branch. Any graph call clears this and re-arms the advisory budget. If you are IMPLEMENTING against files you already located, those reads are not novel and never trip this — the rule only counts files you have not opened this turn.";
pub(crate) const RETRY_NUDGE: &str = "[command retry — advisory] This exact command already failed \u{1} this turn. Re-running it unchanged will fail the same way. Read the error, change the command or the state it depends on, then run.";
pub(crate) const SEARCH_STDIN: &str = "search-stdin gate (ADR-0120): `\u{1}` here has a pattern but no path, so it reads standard input — and this shell's stdin never closes, so the command hangs until the turn is force-ended. Give it a path (`.`, a directory or a file), or feed stdin explicitly (`… | rg PATTERN`, `rg PATTERN < file`). If you meant a file list, use `rg --files`.";
pub(crate) const PRACTICE_DENY: &str = "\u{1}\n\n(Practice rule \u{1}, \u{1}. \u{1})";
pub(crate) const GP_DOCUMENT: &str = "\u{1} has \u{1} lines. `graph_lookup` with kind 'outline' and target '\u{1}' lists its headings with lines and sizes; kind 'section' with target '\u{1}' and target2 a heading or a line gives one part.";
pub(crate) const GATE_ADVISORY: &str = "[\u{1} — advisory] \u{1}";
pub(crate) const PRACTICE_OWN: &str = "written by the user";
pub(crate) const PRACTICE_FOUND: &str =
    "accepted by the user from what MARVIN found in earlier sessions";
pub(crate) const PRACTICE_SKILLS: &str = "Running \u{1} lifts it.";
pub(crate) const PRACTICE_ASK: &str = "Do what it asks for. If you cannot, stop and ask the user: only the user can change it, in the Practice pane.";
pub(crate) const PRACTICE_NUDGE: &str = "[practice rule \u{1} — advisory] \u{1}";
pub(crate) const SHIP_TOUCHES: &str = "touches \u{1}\u{1}";
pub(crate) const SHIP_MORE: &str = " and \u{1} more";
pub(crate) const SHIP_PR_REASON: &str =
    "\u{1} file\u{1}, \u{1} changed line\u{1} (threshold: >\u{1} files or >\u{1} lines)";
pub(crate) const SHIP_CALL: &str =
    "    tool_use Skill:\n      skill: \"\u{1}\"\n    — because the diff \u{1}";
pub(crate) const SHIP_DENY: &str = "ship-review gate (ADR-0104): this commit seals \u{1} file\u{1} / \u{1} changed lines, and \u{1} has not run for this tree since the last commit. The review is required before this commit, not a suggestion. Run it now:\n\n\u{1}\n\nthen act on its findings and re-run the commit. A review this turn covers every commit this turn; one from an earlier turn holds until the next commit. Docs-only and lockfile-only commits are exempt. ";
pub(crate) const SHIP_PAST_CAP: &str = "This diff touches a security boundary, so the refusal does not lift by repetition. If the review skill cannot run, stop and tell the user: they can run the review, commit themselves, or lower this gate in the Practice pane.";
pub(crate) const SHIP_BOUNDARY: &str = "This diff touches a security boundary: the review is the only way through, however many times the commit is retried.";
pub(crate) const SHIP_MERGE_OWN: &str = "A merge of `\u{1}` is open: \u{1} file\u{1} of it \u{1} not counted, because what the commit takes is already on `\u{1}`. What counts is what this tab changed and the conflicts it resolved. ";
pub(crate) const SHIP_MERGE_FULL: &str =
    "A merge is open and every file of it counts, because \u{1}. ";
pub(crate) const SPINE_DENY: &str = "plan-spine gate (ADR-0124): this tab has committed since its plan last moved — \u{1} seeded step\u{1} still open (\u{1}\u{1}). Update the plan: TodoWrite with every step's `[N]` tag — mark what this work completed, add `[N.M]` sub-steps for what you found, mark a step superseded if it no longer applies — then retry the commit.";
pub(crate) const SKILL_CALL: &str = "`Skill { skill: \"\u{1}\" }`";
pub(crate) const FIRST_DENY: &str = "skills-first gate (ADR-0138): the brief marks \u{1} to run before the first change, and \u{1} would be that change. Run \u{1} now, act on what \u{1}, then retry: \u{1}. Reads, searches and the graph are not affected.";
pub(crate) const FIRST_STRICT: &str = "(Strict mode, .marvin/skills.json: no brake. Only the user can override: lower or switch off the `builtin:skills-first` row in the Practice pane, or set strict to false.)";
pub(crate) const PROFILE_DENY: &str = "skill profile gate (ADR-0138): \u{1} needs \u{1} this project's .marvin/skills.json requires for these files: \u{1}. Run \u{1}, act on what \u{1}, then retry. Every listed skill is required, not any of them. Reads, searches and the graph are not affected.";
pub(crate) const PROFILE_STALE: &str =
    "`\u{1}` ran before your last edit at \u{1}; run it again (\u{1})";
pub(crate) const PROFILE_MISSING: &str = "`\u{1}` has not run (\u{1})";
pub(crate) const IMPACT_DENY: &str = "ship-impact gate (ADR-0121): this commit seals \u{1} file\u{1} / \u{1} changed lines, and `graph_change_impact` has not run this turn. Run it now:\n\n    tool_use mcp__marvin-graph__graph_change_impact: {}\n\nThen act on BOTH lists before committing: every external caller, and every cross-layer reference (a spec enum, a route string, a file a script mounts). A consumer your change breaks is part of this change — update it here, whatever your write set says, or name it in the commit message as knowingly left and why. One run covers every commit this turn.";
pub(crate) const GRAPH_FIRST: &str = "graphify-first: \u{1} on `\u{1}` would be the first structural search of this turn, and the graph hasn't been queried yet. Call `mcp__marvin-graph__graph_search` FIRST — it is already loaded, call it directly, do NOT ToolSearch for it (try `graph_search({ query: \"\u{1}\" })`) — then come back with the file the graph points at. The graph comes before Read / Grep / Glob for finding code. If its answer does not have what you need, say so in a word and search the text: one honest question to the graph is enough.";
pub(crate) const RECONSULT: &str = "advisor re-consult: an advisor already returned \"\u{1}\" this turn. One consult, one answer — re-running it until the verdict is friendlier is precisely what a second opinion exists to prevent, and the first answer is the one on the record.\n\nIf you disagree with it, say so in your reply and proceed — that is the user's call to make, in the open. If this consult is about a genuinely different question, say in its prompt what is different and ask again.";
pub(crate) const ADVISOR_REJECT: &str = "advisor verdict: REJECT. The advisor you consulted this turn rejected this approach, and you are about to write to a \"\u{1}\" trigger path anyway. The decision is the user's, not the advisor's.\n\nChange the approach, or say plainly, in your reply, that the advisor rejected this and why you go on against it. Its caveats are parked in the backlog (ADR-0095); do not silently drop them. Do NOT re-run the advisor to get a better answer.";
pub(crate) const ADVISOR_ADR: &str = "advisor-on-ADR-trigger: the target path matches the \"\u{1}\" ADR trigger pattern, and no advisor consult has fired this turn. Spawn the registered advisor first:\n\n    tool_use Agent:\n      subagent_type: \"\u{1}\"\n      description:    \"advisor: <one-line topic>\"\n      prompt: |\n        <the full plan / diff / decision, and what you want judged>\n\nThe registered agent (ADR-0033) already carries its own model, reasoning effort, read-only tool policy and turn cap — do NOT spawn `general-purpose` with a model hint, and do not restate its system prompt. It starts with a FRESH context and cannot see this conversation, so the prompt must carry the whole situation. It returns Risks / Alternatives / Pushback / Verdict (go|go-with-caveats|reject).\n\nThen cite the advisor's substantive input in your reply and apply the edit. The advisor rule requires this for ADR-trigger paths.";
pub(crate) const NUMBERED_DENY: &str = "After this commit these numbered files would share a number with another file in the same directory:\n\u{1}\n\nParallel tabs each pick the next number from their own checkout, so they collide at merge (duplicate migration versions fail to apply; two ADRs share a number). Renumber the file named first in each line, which is yours — file name and every reference to it — and leave the other as it is; then commit again. If the other file is the same change, merge its branch first instead.";
pub(crate) const NUMBERED_LINE: &str =
    "  - `\u{1}` uses the same number as `\u{1}` (\u{1}) — next free: `\u{1}`";
pub(crate) const NUMBERED_HEAD: &str = "already on this branch";
pub(crate) const NUMBERED_MERGED: &str = "in the branch being merged";
pub(crate) const NUMBERED_TREE: &str = "in worktree \u{1}";
pub(crate) const BACKLOG_CLAIMED: &str = "backlog check (ADR-0137): this turn claims scope met while this session still holds \u{1} claimed backlog item\u{1}: \u{1}. For each one: if this work finished it, call `backlog_resolve` with the evidence (the commit and the test that proves it); if it did not, release it back to open with a note saying exactly what remains. Do not resolve an item on the strength of this message.";
pub(crate) const BACKLOG_RELATED: &str = "backlog check (ADR-0137): \u{1} open backlog item\u{1} nobody holds name\u{1} a file this turn edited: \u{1}. Read each one. Resolve it only if this work really finished it, with the evidence; otherwise leave it exactly as it is and say in one line why it is not covered. This is a suggestion, not a finding.";
pub(crate) const SEEDED_CLOSE: &str = "plan-spine gate (ADR-0124): this turn claims scope met, but \u{1} step\u{1} of the plan seeded from the brief \u{1} still open (\u{1}\u{1}). Either finish them, or reconcile the plan honestly: TodoWrite with each `[N]` marked completed (only if it is), or superseded with the reason — then close. If the scope is NOT met, say what remains instead of the scope-met line.";
pub(crate) const SKILLS_CLOSE: &str = "skills gate (ADR-0138): this turn claims scope met, but \u{1}. Run \u{1} and act on what \u{1}, then close. ";
pub(crate) const SKILLS_STRICT: &str = "This project runs skills in strict mode (.marvin/skills.json): the close is refused every time until they ran, with no brake, and `Skill not used:` only discharges skills the project lists as optional\u{1}\u{1}. Only the user can override: lower or switch off the `builtin:skills-named` row in the Practice pane, or set strict to false in .marvin/skills.json. ";
pub(crate) const SKILLS_WAIVE: &str = "If one genuinely does not apply, say so in your final message, one line per skill: `Skill not used: <name> — <reason>`. That is accepted, and it is logged. ";
pub(crate) const SKILLS_NOT_MET: &str =
    "If the scope is NOT met, say what remains instead of the scope-met line.";
pub(crate) const SKILLS_NEVER: &str =
    "the brief named \u{1} that never ran in this session: \u{1}\u{1}";
pub(crate) const SKILLS_STALE: &str = "\u{1} ran before your last edit at \u{1}; run it again (this project sets `after_last_edit` in .marvin/skills.json, so a run that came before the last edit does not count)\u{1}";
pub(crate) const SKILLS_VIA: &str = "`\u{1}` is required by \u{1}";
pub(crate) const SKILLS_NONE: &str = " (none are)";
pub(crate) const SKILLS_LOCKED: &str = ", and never one a profile or the close list requires (your line is recorded as a request the user and supervisor can see)";
pub(crate) const GO_AHEAD: &str = "go-ahead rule (ADR-0132): this turn ends by asking whether to start, but the brief IS the plan — \u{1} seeded step\u{1} remain (first: \u{1}). ADR-0067: permission the plan already granted is not asked for. Continue with the first open seeded step in this turn. Steps you said you will leave out stay open on the spine — do not mark them done. Stop only at the plan's end, on a real trade-off, or when genuinely blocked, and then ask with AskUserQuestion.";
pub(crate) const SCOPE_MISSING: &str = "This turn made \u{1} edit\u{1} and is ending without the handoff. Before you stop: state what you verified against the Definition of Done, then end with `**Scope met:** <the DoD, past tense>. Anything else, or should I stop?` and the sentinel `<!-- marvin:scope-met -->` on its own line. If the scope is NOT met, say exactly what remains instead — never claim it to clear this.";
pub(crate) const PLAN_STALE: &str = "This turn made \u{1} edits under an approved plan with \u{1} open step\u{1} (\u{1}\u{1}) and never updated the checklist. Before you stop, write the TodoWrite snapshot with the steps this work completed marked done and the next one in_progress — the plan spine is what the next session resumes from.";
pub(crate) const PLAN_OPEN: &str = "\u{1} step\u{1} of the approved plan remain (\u{1}\u{1}) and this turn is ending with no question asked. ADR-0067: an approved plan is standing authorization — CONTINUE with the next step in this turn. Stop only at the plan's end, on a real trade-off, or when genuinely blocked, and then END WITH THE QUESTION.";
pub(crate) const R_TODOS: &str = "- Plan items still open (not completed): \u{1}";
pub(crate) const R_ADRS: &str = "- ADR(s) whose `## Scope of Done` is entirely unmarked: \u{1}";
pub(crate) const R_CONDITIONS: &str = "- Advisor condition(s) with no stated outcome: ";
pub(crate) const R_OWN: &str = "- Backlog item(s) you parked about your OWN changes: ";
pub(crate) const R_UNTAGGED: &str = "\n\nYour closing `TodoWrite` carried no `[N]` step tags, so none of it could be joined to the plan — the ordinal IS the join key (ADR-0049), and text alone does not close a step. Re-read the active plan file, re-emit the FULL list with each row prefixed by its `[N]` tag, and use the plan's own step wording. If a compaction lost the plan, read it back from `.marvin/plans/` before you re-state it.";
pub(crate) const R_CONDITION_HOW: &str = "\n\nFor each advisor condition, state `met`, `not met`, or `waived, because …`. Then park ONLY the not-met and waived ones with `backlog_add`, quoting the condition and naming the advisor as its source. A condition you met needs no backlog item — parking it is the noise that buried the real ones (ADR-0095's own measurement: 12 parked, 10 dismissed, 2 kept). Do NOT claim a condition met to clear this check; an honest \"not met\" is the useful answer.";
pub(crate) const R_OWN_HOW: &str = "\n\nEach of those items names a file, ADR or branch your own changes touched. For each, decide honestly:\n  (a) your change CAUSED it (a broken caller, a contract a consumer no longer matches, an incomplete change): fix it now, in this tab, whatever the write set said, then `backlog_resolve … done` with the commit and test;\n  (b) it is PRE-EXISTING or independent of your change: `backlog_resolve … keep` with a one-line note saying why your change did not cause it;\n  (c) you caused it but it is not yours to fix here (another tab or the supervisor took it, or it needs a person): end your final message with one line `Handed over: <item-id> to <who> — <reason>`. The item stays provisional with a dated note for the user to review, and the question ends;\n  (d) you caused it, could fix it and have not: leave it provisional, say so plainly, and do NOT claim scope met.\nDo not call a break pre-existing to clear this check; a known break shipped as \"done\" is the failure this exists to stop.";
pub(crate) const R_REASON_OWN: &str =
    "auto: own-change consequences parked at scope-met (ADR-0121)";
pub(crate) const R_REASON_CONDITIONS: &str =
    "auto: reconcile plan/ADR/advisor conditions before scope-met (ADR-0057, ADR-0100)";
pub(crate) const R_REASON_PLAIN: &str = "auto: reconcile plan/ADR before scope-met (ADR-0057)";
pub(crate) const R_PROMPT: &str = "You closed the last turn with the scope-met marker, but the workflow isn't reconciled:\n\u{1}\n\nReconcile HONESTLY now: in TodoWrite, mark `completed` ONLY what is genuinely done; tick the ADR `## Scope of Done` bullets that genuinely happened. For anything NOT actually done, leave it open, say so plainly, and do NOT claim scope met. Do NOT mark or tick anything merely to clear this check — a false \"done\" is a worse failure than an unmarked box.";
pub(crate) const ASYNC_PENDING: &str = "That advisor dispatch was backgrounded, so it returned a launch receipt, not a verdict — no advice has been received and the consult gate is NOT discharged. Re-dispatch the advisor WITHOUT run_in_background and wait for the critique before doing the gated work. Do not end the turn with that work undone.";
pub(crate) const AV_GO: &str =
    "\u{1} No caveats raised. Proceed, and cite the advisor's substantive input in your reply.";
pub(crate) const AV_RECORDED: &str = "\u{1} caveat(s) recorded in .marvin/advisor-caveats.md — durable, so they survive a compaction.";
pub(crate) const AV_NOT_WRITTEN: &str = "The caveat record could NOT be written. \u{1} caveat(s) exist ONLY in this context window: act on them in this turn or restate them to the user now.";
pub(crate) const AV_CONDITIONS: &str = "They are conditions on THIS scope. State `met` / `not met` / `waived, because …` for each at the scope-met handoff; only the unmet and waived ones become backlog items there.";
pub(crate) const AV_REFUSED: &str = "The backlog REFUSED the summary item (\u{1})";
pub(crate) const AV_OUTSIDE: &str =
    ", so the caveats are in the file but outside the review flow — tell the user.";
pub(crate) const AV_NOWHERE: &str = " and nothing was recorded anywhere.";
pub(crate) const AV_ACT: &str =
    "Act on them in THIS turn where they apply; the record is a safety net, not a substitute.";
pub(crate) const AV_REJECTED: &str = "\u{1} The advisor rejected this. \u{1} Your next mutation of a trigger path will be blocked once so the verdict is read, then it proceeds — the decision is the user's, not the advisor's. State plainly whether you are overriding, and why.";
pub(crate) const AV_FALLBACK_TITLE: &str = "Advisor caveats on \u{1}";
pub(crate) const GOV_SAVED: &str =
    "Full output: \u{1} — Read or grep it ONLY if the elided part matters.";
pub(crate) const GOV_UNSAVED: &str = "Full output could not be saved to disk; re-run with a narrower command if the elided part matters.";
pub(crate) const GOV_MARKER: &str = "\n\n[MARVIN output governor: \u{1} lines (\u{1} chars) elided from the middle of this output. \u{1}]\n\n";
pub(crate) const NESTED_DIR: &str =
    "[Instructions for `\u{1}/` from `\u{1}` — they apply to work in this directory]\n\n\u{1}";
pub(crate) const NESTED_RULE: &str = "[Rule `\u{1}` — it applies to files matching \u{1}]\n\n\u{1}";
pub(crate) const FAIL_CLOSED: &str = "MARVIN's \u{1} failed (\u{1}), so this call was not run. This is a fault in MARVIN, not a refusal of what you asked for: do not work around it, tell the user.";
