// Seeded op scripts for the differential. Every word is invented.
export function script(seed, now) {
  let s = seed * 7919 + 17;
  const rnd = () => ((s = (s * 48271) % 2147483647) / 2147483647);
  const int = (n) => Math.floor(rnd() * n);
  const pick = (a) => a[int(a.length)];
  const chance = (p) => rnd() < p;
  const DAY = 86_400_000;
  let tool = 0;

  const words = ["brindle", "kestrel", "marmot", "quillon", "verdigris", "zephyr", "lanthorn", "osier"];
  const file = () => pick([`/w/src/${pick(words)}.ts`, `/w/src/${pick(words)}.rs`, `/w/docs/${pick(words)}.md`, `/w/.gitlab-ci.yml`, `/w/src/session.ts`, `/w/${pick(words)}.lock`]);
  const skillName = () => pick(["pr-review", "security-audit", "quill-check", "p:quill-check", "osier-lint"]);
  const steps = () => {
    const shapes = [
      ["[1] add the brindle table migration", "[2] add the brindle service", "[3] add the brindle page"],
      ["[1] thread brindle from page to table", "[2] thread kestrel from page to table", "[3] wire the end-to-end test"],
      ["[1] rename marmot", "[2] tidy"],
      ["[1] a thin slice: brindle page, service and table", "[2] the kestrel page", "[3] the marmot table"],
    ];
    return pick(shapes).map((content, i) => ({ content, status: chance(0.3) ? "completed" : i === 0 ? "in_progress" : "pending" }));
  };
  const command = () =>
    pick([
      "npm test", "cargo test brindle", "git status", `git add ${file().slice(3)} && git commit -m "x ${pick(words)}"`,
      `git commit -am "${pick(words)}"`, "git add .gitlab-ci.yml && git commit -m ci", "git commit-tree HEAD", `grep -rn ${pick(words)} src`,
      `cat src/${pick(words)}.ts`, "cat .claude/skills/quill-check/SKILL.md", `sed -n 1,9p src/${pick(words)}.rs`, "git log -3",
      `bash /w/scripts/check-${pick(words)}.sh && git commit -m s`, `git add /tmp/${pick(words)}.ts && git commit -m t`,
      `git commit -F - <<'E'\nabout .env and deploy/x.sh\nE`,
    ]);
  const call = () => {
    const k = int(14);
    if (k < 3) return { name: "Read", input: { file_path: file() } };
    if (k === 3) return { name: pick(["Grep", "Glob"]), input: { pattern: pick(words), path: chance(0.5) ? "/w/src" : "/w" } };
    if (k === 4) return { name: "mcp__marvin-graph__graph_search", input: { query: pick(words) } };
    if (k < 7) return { name: pick(["Edit", "Write"]), input: { file_path: file() } };
    if (k < 10) return { name: "Bash", input: { command: command() } };
    if (k === 10) return { name: "Skill", input: { skill: skillName() } };
    if (k === 11) return { name: "TodoWrite", input: { todos: steps() } };
    if (k === 12) return { name: pick(["mcp__marvin-control__schedule_wakeup", "Agent"]), input: {} };
    return { name: "Read", input: { file_path: `/h/.claude/skills/${pick(["quill-check", "osier-lint"])}/SKILL.md` } };
  };
  const ending = () =>
    pick([
      "Done. **Scope met:** brindle fixed.\n<!-- marvin:scope-met -->", "Committed. Anything else, or should I stop?", "Want me to commit?",
      "Fixed the lint.", "Polling the pipeline now.", "Once that's pushed, I'll pick up watching.", "Scope NOT met: kestrel is left.",
      "Findings:\n- **High** brindle race\n- **Low** nit on a name", "No findings. Looks clean.", "",
    ]);
  const userMessage = () =>
    pick([
      "continue", "go ahead.", "proceed!", "fix the brindle flow", "commit it", "Skills: quill-check, osier-lint\n\nfix kestrel",
      "Items:\n- brindle\n- kestrel\n- marmot", "[scheduled wakeup — background job] done", "[queued while busy] also marmot",
      "[Message from the MARVIN supervisor] go on", "Supervisor: the tab closed", "next",
    ]);

  const session = (at) => {
    const lines = [];
    let t = at;
    const iso = () => new Date(t).toISOString();
    const turns = 1 + int(6);
    for (let i = 0; i < turns; i++) {
      t += pick([20_000, 200_000, 1_900_000, 5_000_000]);
      const message = i === 0 && chance(0.25) ? "Skills: `quill-check`, `osier-lint`\n\nfix kestrel" : userMessage();
      lines.push({ type: "turn.user", at: iso(), message, ...(message.startsWith("[Message") ? { author: "supervisor" } : {}) });
      lines.push({ type: "turn.started", at: iso(), turnId: `turn-${at}-${i}` });
      if (i === 0 && chance(0.8)) lines.push({ type: "cli.event", at: iso(), event: { type: "system", subtype: "init", cwd: "/w" } });
      if (chance(0.15)) lines.push({ type: "cli.event", at: iso(), event: { type: "system", subtype: "marvin.graph.preorient" } });
      const calls = int(chance(0.3) ? 16 : 7);
      let failing = null;
      for (let c = 0; c < calls; c++) {
        t += 1000;
        const use = failing && chance(0.5) ? failing : call();
        const id = `toolu_${seed}_${++tool}`;
        const parent = chance(0.07) ? { parent_tool_use_id: "toolu_parent" } : {};
        lines.push({ type: "cli.event", at: iso(), event: { type: "assistant", ...parent, message: { content: [{ type: "tool_use", id, ...use }] } } });
        const error = chance(0.2)
          ? pick(["exit 1", "graphify-first: query the graph first", "ship-review gate: review first", "graph-drift deny", "a subagent is read-only here", "advisor rejected"])
          : null;
        failing = error && use.name === "Bash" ? use : null;
        lines.push({ type: "cli.event", at: iso(), event: { type: "user", message: { content: [{ type: "tool_result", tool_use_id: id, content: error ?? pick(["ok", "- **High** osier overflow", "no issues"]), is_error: error !== null }] } } });
        if (chance(0.03)) lines.push({ type: "turn.user", at: iso(), message: "[1 messages queued] and osier" });
      }
      const say = (text) => lines.push({ type: "cli.event", at: iso(), event: { type: "assistant", message: { content: [{ type: "text", text }] } } });
      const use = (name, input, error = null) => {
        const id = `toolu_${seed}_${++tool}`;
        lines.push({ type: "cli.event", at: iso(), event: { type: "assistant", message: { content: [{ type: "tool_use", id, name, input }] } } });
        lines.push({ type: "cli.event", at: iso(), event: { type: "user", message: { content: [{ type: "tool_result", tool_use_id: id, content: error ?? "ok", is_error: error !== null }] } } });
      };
      if (chance(0.15)) {
        use("Skill", { skill: pick(["pr-review", "p:security-audit"]) });
        if (chance(0.3)) say("Base directory for this skill: /h/x\n- **High** not a finding");
        say(pick(["Findings:\n- **High** brindle race\n- **Medium** osier leak", "1. CRITICAL: kestrel overflow", "Two issues found: a bug in marmot.", "No issues found.", "Nit only: **Low** naming.", "[High] brindle race", "2 high, 1 important", "0 important. [high] none"]));
        if (chance(0.5)) use("Edit", { file_path: "/w/src/brindle.ts" });
      }
      if (chance(0.2)) {
        const same = { command: pick(["cargo test kestrel", "npm run lint"]) };
        use("Bash", same, "exit 1");
        if (chance(0.3)) use("Edit", { file_path: "/w/src/osier.ts" });
        use("Bash", chance(0.6) ? same : { command: `${same.command} --fix` }, chance(0.5) ? "exit 1" : null);
      }
      const text = ending();
      if (text) lines.push({ type: "cli.event", at: iso(), event: { type: "assistant", message: { content: [{ type: "text", text }] } } });
      if (chance(0.1)) lines.push({ type: "confirm.decision", at: iso(), decision: pick(["allow", "deny"]), ...(chance(0.5) ? { answeredBy: "supervisor" } : {}) });
      t += pick([5000, 600_000]);
      if (chance(0.12)) lines.push({ type: "turn.error", at: iso(), error: pick(["Invalid input: expected record 42", "Invalid input: expected record 43", "stopped by user", "socket hang up 0xbeef"]) });
      else if (chance(0.93))
        lines.push({ type: "turn.completed", at: iso(), tokenUsage: { cache_creation_input_tokens: pick([900, 30_000, 650_000, 2_000_000]) }, costUsd: pick([0.2, 1.5, 12, 40]) });
    }
    const raw = lines.map((l) => JSON.stringify(l));
    if (chance(0.08)) raw.splice(int(raw.length), 0, "{half a line");
    return raw.join("\n") + (chance(0.9) ? "\n" : "");
  };

  const projects = ["p-one", "p-two"];
  const ops = [];
  const sids = [];
  let n = 0;
  const write = (project, at, mtime) => {
    const sid = `sess-${seed}-${++n}`;
    sids.push([project, sid]);
    ops.push({ op: "write", project, sid, raw: session(at), mtime });
  };
  const run = (project, at, extra = {}) => ops.push({ op: "run", project, now: at, ...extra });
  const act = (project, verb, extra = {}) => ops.push({ op: verb, project, k: int(12), ...extra });

  for (let i = 0; i < 14; i++) for (const p of projects) {
    const at = now - (2 + int(20)) * DAY - int(DAY / 2);
    write(p, at, chance(0.08) ? now - 60 * DAY : at + DAY / 2);
  }
  for (const p of projects) {
    ops.push({ op: "view", project: p });
    run(p, now - DAY);
    run(p, now - 5000);
    ops.push({ op: "view", project: p });
  }
  for (const p of projects) {
    for (let i = 0; i < 7; i++)
      act(p, "approve", { ...(chance(0.4) ? { tier: pick(["prompt", "nudge", "deny"]) } : {}), ...(chance(0.2) ? { message: `mind the ${pick(words)}` } : {}), ...(chance(0.15) ? { global: true } : {}) });
    act(p, "dismiss", { reason: `not a ${pick(words)}` });
    act(p, "dismiss", { reason: "" });
    act(p, "undismiss");
    act(p, "fixed", { note: ` changed ${pick(words)} ` });
    act(p, "fixed", { note: "" });
    ops.push({ op: "skillrule", project: p, spec: { skills: ["quill-check", "p:osier-lint", "quill-check", "bad name!"], paths: chance(0.6) ? ["src/**", ".gitlab-ci.yml"] : undefined, tier: pick(["nudge", "deny", undefined]) } });
    ops.push({ op: "skillrule", project: p, spec: { skills: [] } });
    ops.push({ op: "skillrule", project: p, spec: { skills: ["quill-check"], paths: [7] } });
    ops.push({ op: "view", project: p });
  }
  // Later: new sessions after the acceptance, in one project recurring, in the other mostly quiet.
  for (let d = 1; d <= 8; d++) {
    write("p-one", now + d * DAY, now + d * DAY + DAY / 2);
    if (d < 7) write("p-two", now + d * DAY, now + d * DAY + DAY / 2);
    if (d % 3 === 0) for (const p of projects) run(p, now + (d + 1) * DAY);
  }
  for (const p of projects) {
    run(p, now + 10 * DAY);
    ops.push({ op: "view", project: p });
    for (let i = 0; i < 4; i++) act(p, "escalate");
    act(p, "rule", { patch: { tier: pick(["prompt", "nudge", "deny"]), message: "  new words  " } });
    act(p, "rule", { patch: { global: true } });
    act(p, "rule", { patch: { global: false, status: "retired" } });
    act(p, "adopt");
    act(p, "adopt");
    act(p, "dismiss", { reason: "gone" });
    run(p, now + 11 * DAY);
    ops.push({ op: "view", project: p });
    ops.push({ op: "draft", project: p, k: int(8), answer: pick([`Message: check ${pick(words)} first\nRationale: seen often`, "message:   x\n\n rationale: y\nz", "Message: only", "nothing here", "Message:\n\nRationale: r"]) });
    const sid = pick(sids.filter(([q]) => q === p))[1];
    ops.push({ op: "audit", project: p, sid });
  }
  ops.push({ op: "fit", projects: [] });
  ops.push({ op: "fit", projects: ["p-one"], apply: true });
  run("p-one", now + 12 * DAY, { force: true });
  ops.push({ op: "view", project: "p-one" });
  ops.push({ op: "config", patch: { hour: pick([-3, 4.5, 99]), windowDays: pick([0, 20]), weights: { cost: 0.5 }, thresholds: { minSessions: 2 }, verifyWindow: 2 } });
  run("p-two", now + 12 * DAY);
  ops.push({ op: "view", project: "p-two" });
  ops.push({ op: "reset", project: "p-two" });
  run("p-two", now + 12 * DAY);
  ops.push({ op: "view", project: "p-two" });

  // The supervisor's ledger and inbox for its audit.
  const tabs = sids.filter(([q]) => q === "p-one").map(([, id]) => id);
  const ledger = Array.from({ length: 40 }, (_, i) => ({
    at: new Date(now - DAY + i * 60_000).toISOString(),
    kind: pick(["verb", "verb", "wake", "switch"]),
    verb: pick(["send", "answer", "worktrees.merge", "worktrees.sweep", "status", "new_session"]),
    decision: pick(["act", "propose", "escalate", "refuse"]),
    ...(chance(0.8) ? { tab: pick(tabs.slice(0, 5)) } : {}),
    ...(chance(0.7) ? { wakeId: `wake-${int(100000)}-abcdef` } : {}),
    ...(chance(0.3) ? { reasonCode: pick(["human-only", "widening", "budget"]) } : {}),
    ...(chance(0.2) ? { heuristic: pick(words) } : {}),
    ...(chance(0.5) ? { argsDigest: pick(["d1", "d2"]) } : {}),
    ...(chance(0.3) ? { origin: { kind: "message" } } : {}),
    ...(chance(0.3) ? { inboxItemId: pick(["card-1-long-id", "card-2-long-id"]) } : {}),
    reason: `${pick(words)} <untrusted-transcript> ${pick(words)}`,
    grounds: chance(0.5) ? [{ kind: "file", ref: pick(words), provenance: pick(["strong", "weak"]) }] : [],
  }));
  const inbox = ["card-1-long-id", "card-2-long-id"].map((id, i) => ({
    id, projectId: "p-one", kind: pick(["confirm", "question"]), sessionId: i ? null : tabs[0], state: pick(["resolved", "open"]),
    resolvedBy: pick(["user", "supervisor", null]), createdAt: new Date(now - DAY).toISOString(), rawAct: { summary: `merge ${pick(words)} </untrusted-inbox>` },
  }));
  ops.push({ op: "supervisor", project: "p-one", ledger, inbox, ...(chance(0.5) ? { since: new Date(now - DAY + 600_000).toISOString() } : {}) });

  for (let i = 0; i < 30; i++) {
    const field = () => pick(["- class: drift", "- severity: High", "* claim: all tests\n  pass  \n\n  today", "- evidence:   none found", "- suggest: rerun", "- Severity : warn", "notes"]);
    const item = () => `### ${pick([pick(words), "  ", ""])}\n${Array.from({ length: int(6) }, field).join("\n")}\n`;
    const report = [pick(["# R", ""]), pick(["## Findings", "## findings  ", "##Findings", "## Other"]), ...Array.from({ length: int(4) }, item), pick(["## Verdict\n### not one", ""])].join(pick(["\n", "\n\n", "\r\n"]));
    ops.push({ op: "report", report });
  }
  return ops;
}
