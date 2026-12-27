// The commit reader alone: what it reads and what work it counts, on generated
// commands, ordinary and hostile. Commands are only read, never run.
//   HOOKS_RUN=commit.run sh rust/hooks/difftest/run.sh <seed> 1 <thousands>
import { spawn } from "node:child_process";
import { createInterface } from "node:readline";
import { isDeepStrictEqual } from "node:util";

import { test } from "vitest";

const { parseCommitCommand } = await import("../../../sidecar/packages/runtime/src/commit-command");
const { classifying, workDone } = await import("../../../sidecar/packages/tools/src/work");

const SEED = Number(process.env.HOOKS_SEED ?? 1);
const COUNT = Number(process.env.HOOKS_HISTORIES ?? 20) * 1000;
let state = SEED * 2654435761;
const rnd = (n: number) => {
  state = (state + 0x6d2b79f5) | 0;
  let t = Math.imul(state ^ (state >>> 15), 1 | state);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return (((t ^ (t >>> 14)) >>> 0) % n) | 0;
};
const pick = <T>(xs: readonly T[]): T => xs[rnd(xs.length)]!;
const many = (n: number, f: () => string, join = " ") => Array.from({ length: n }, f).join(join);

const BITS = ["git", "git", "commit", "commit", "add", "-C", "/r", "sub", "-am", "-a", "--all", "-A", ".", "-m", "-c", "u=v", "--git-dir=/r/.git", "--work-tree", "/w", "a.ts", "~", "~/r", '"', '"', "'", "'", "\\", "\n", "\r\n", "\u2028", " ", "#", "&&", "||", ";", "|", "(", ")", "{", "}", "$(", "`", "<(", ">", ">>", "2>&1", "<", "<<", "<<<", "1", "EOF", "<<'EOF'", "bash", "-c", "-lc", "eval", "trap", "find", "-exec", "\\;", "+", "xargs", "env", "--chdir", "command", "-v", "-p", "sudo", "if", "then", "case", "in", "x)", "f()", "cd", "pushd", "which", "rev-parse", "--show-toplevel", "git-commit", "/usr/bin/git", "$HOME/git", "FOO=1", "é", "😀"];
const PIECES = ["cd d; ", "cd ddddddddd && ", "( ", "(", ") ", "{ ", '"\\', '"', "'", "`a` ", "$(x) ", "$(", "`", "# ", "\n", "<<a ", "<<a\nx\n", "> f ", "2>&1 ", "find . -exec ", "env -C d ", "command -p ", "eval ", "bash -c ", "sudo ", "git -C d ", "git add f; ", "a; ", "| ", "é ", "🙂 ", "\\", "x ", "if ", "case x in ", "git commit -m x; "];
const COMMITS = ["git commit -m x", "git add . && git commit -am y", "cd sub; git -C a commit f", "bash -c 'git commit -a'"];

function command(): string {
  if (rnd(100) < 85) return many(rnd(rnd(10) === 0 ? 80 : 18), () => pick(BITS), pick([" ", " ", ""]));
  const tail = pick([...COMMITS, ...COMMITS, "commit", '"commit', ""]);
  const head = pick(["", "", "git commit -m x && ", "cd /r && "]);
  switch (rnd(5)) {
    case 0: // Either side of 6,000,000 steps.
      return `${head}echo ${"w".repeat(pick([1_000_000, 1_500_000, 2_000_000, 3_000_000, 6_000_000]) + rnd(81) - 40)} ; ${tail}`;
    case 1: // Either side of 200,000 kept, and many substitutions.
      return `${head}echo ${many(pick([3_000, 12_500, 25_000, 33_000]) + rnd(21), () => pick(["`a`", "$(a)", "$()", "x"]))} ; ${tail}`;
    case 2: // Directories joined onto directories.
      return `${head}${pick(["cd dddddddd; ", "cd a && ", "(cd b; ", "git -C d commit -m x; "]).repeat(pick([50, 500, 1_200, 1_500, 4_000]) + rnd(9))}${tail}`;
    default: {
      const piece = pick(PIECES);
      const other = rnd(3) === 0 ? pick(PIECES) : "";
      const size = pick([200, 2_000, 20_000, 100_000, 300_000]);
      return head + (piece + other).repeat(Math.ceil(size / (piece.length + other.length))) + tail;
    }
  }
}

const port = spawn(process.env.HOOKS_BIN!, [], { stdio: ["pipe", "pipe", "inherit"] });
const answers = createInterface({ input: port.stdout })[Symbol.asyncIterator]();

test(`commit reader, seed ${SEED}`, { timeout: 3_600_000 }, async () => {
  let differences = 0;
  let unread = 0;
  let commits = 0;
  let worst = { ms: 0, length: 0, start: "" };
  for (let n = 0; n < COUNT; n++) {
    const c = command();
    const want = classifying(() => ({ read: parseCommitCommand(c), work: workDone() }));
    port.stdin.write(`${JSON.stringify({ op: "pure", fn: "parseCommitCommandWork", args: [c] })}\n`);
    const line = await answers.next();
    if (line.done) throw new Error(`the port stopped on seed ${SEED} input ${n}`);
    const reply = JSON.parse(line.value);
    const got = reply.output;
    const expected = JSON.parse(JSON.stringify(want));
    expected.read = expected.read ? JSON.parse(JSON.stringify(expected.read).toWellFormed()) : expected.read;
    if (expected.read) commits++;
    if (expected.read?.unread) unread++;
    if (got.ms > worst.ms) worst = { ms: got.ms, length: c.length, start: c.slice(0, 80) };
    if (!isDeepStrictEqual({ read: got.read, work: got.work }, expected) && differences++ < 5)
      process.stdout.write(`DIFF ${JSON.stringify({ c: c.slice(0, 400), length: c.length, want: expected, got }).slice(0, 900)}\n`);
  }
  process.stdout.write(`seed ${SEED}: ${COUNT} commands, ${commits} commits, ${unread} unread, ${differences} differences, port worst ${Math.round(worst.ms)} ms at ${worst.length} chars ${JSON.stringify(worst.start)}\n`);
});
