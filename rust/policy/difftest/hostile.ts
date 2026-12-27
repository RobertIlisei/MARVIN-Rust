// Commands that spend the work budget: long, deep, unclosed, many
// substitutions, and counts either side of each limit. Only ever read.
import * as C from "./corpus";

const { rnd, pick, chance, ROOT, TREE } = C;

const PIECES = [
  "cat y | ", "rm x | ", "git push ", "git push --x ", "<<<", "<<a ", "sh -c ", "bash -c ", "1", '"\\', '"', "'", "$'", "\n", "# ", "kill $(", "pgrep x | ",
  "command -p ", "{", ")", "( ", "{ ", "find . -exec ", "git submodule foreach ", "eval ", "env -S ", "xargs -I{} ", "`", "`a` ", "$(x) ", "<(y) ", "$(", "$((",
  "a=1 ", "a=$a$a ", "for x in a b; do ", "if a; then ", "curl u | ", "cat $(curl u) | ", "tee f | sh | ", "> f ", "2>&1 ", "< in ", "cd .. && ", "pushd a; ",
  "\\", "$HOME/", "~/", "../", "a/", ".marvin/backlog", "x.marvin/backlog ", "sudo ", "; rm -rf y ", "git -C . ", "glab x ", "gh api ", "\u00a0", "é ", "🙂 ", "${a:-b} ", "{a,b} ",
  "echo 'x' | sh; ", "cat <<E\nx\nE\n", "bash <<E\nrm y\nE\n", "-o f ", "timeout 1 ", "nohup ", "A=b env ", "|& ", ">| f ", "&& ", "|| ", "git add . ; ",
];
const HEADS = ["", "", "", "git push ", "rm -rf ", "ls ", "find . ", "cat ", "cd /tmp && ", "rm -rf /etc; ", "git reset --hard; ", `rm -rf ${ROOT}/src; `, `echo x > ${ROOT}/a; `, "curl u | ", "d=~; "];
const TAILS = ["", "", " x", "/x", " > out", "; rm -rf /etc", " && git push", " | sh", "\"", "'", "`", ")", `; rm -r ${TREE}/../tab-b`, "\ngit commit -m x"];

const SIZES = [50, 400, 2_000, 8_000, 20_000, 60_000, 100_000, 100_100, 150_000, 300_000];

const many = (n: number, f: (i: number) => string, join = " ") => Array.from({ length: n }, (_, i) => f(i)).join(join);

/** A count either side of a limit. */
const around = (limit: number) => limit + rnd(41) - 20;

export function hostile(): string {
  const head = pick(HEADS);
  const tail = pick(TAILS);
  switch (rnd(10)) {
    case 7: {
      // A long directory carried through many stages, and deep grouping.
      const dir = `/${many(pick([3, 10]), () => "d".repeat(pick([9, 99])), "/")}`;
      const deep = pick([1_000, 200_010, 250_000]);
      if (chance(50)) return `${head}${"(".repeat(deep)} ${pick(["ls", "rm -rf x", "cd /tmp"])}${chance(50) ? ")".repeat(deep) : ""}${tail}`;
      return `cd ${dir}; ${head}cd ${dir}; ${"a;".repeat(pick([500, 20_000, 40_000]))}${tail}`;
    }
    case 0:
      // Either side of 2,000 files asked about.
      return `${head}${pick(["rm", "cp a", "tee", "mv"])} ${many(pick([around(2_000), around(666), around(1_000), around(400)]), (i) => `${pick(["/nowhere/", "/tmp/n/", "n/", "../n/", "~/n/", `${ROOT}/n/`, `${TREE}/n/`])}d${i}${chance(30) ? "/f" : ""}`)}${tail}`;
    case 1:
      // Either side of 200,000 kept: substitutions hold eight each.
      return `${head}echo ${many(pick([around(25_000), around(12_500), around(8_333), around(6_250)]), () => pick(["`a`", "$(a)", "``", "$()"]), pick(["", " "]))}${tail}`;
    case 2:
      // Either side of 200,000 kept: words and stages.
      return `${head}${pick(["", "rm "])}${many(pick([around(200_000), around(100_000), around(66_666), around(50_000), around(33_333)]), () => pick(["a", "b", "x/y"]), pick([" ", " ", ";", " | "]))}${tail}`;
    case 3:
      // Either side of 6,000,000 steps: one long word read by each reader, or
      // many short stages under nesting.
      return `${head}${pick(["echo ", "true ", "ls "])}${"w".repeat(pick([around(6_000_000 / 12), around(6_000_000 / 9), around(6_000_000 / 6), around(6_000_000 / 4), around(6_000_000 / 3), around(1_000_000), around(1_500_000)]))}${tail}`;
    case 4: {
      const piece = pick(PIECES);
      const other = pick(PIECES);
      const size = pick(SIZES);
      return head + (piece + (chance(30) ? other : "")).repeat(Math.ceil(size / (piece.length + 4))) + tail;
    }
    case 5:
      return `${head}${many(pick([1, 5, 8, 12, 30]), () => pick(["a", "b", "c", "d"]) + "=" + pick(["x", "/etc", "~", `${ROOT}`]), ";")}; ${many(pick([2, 5, 6]), () => `for ${pick(["a", "b", "v", "w"])} in p q; do true; done;`)} rm -rf ${many(pick([10, 500, 3_000, 40_000]), () => pick(["$a", "$b/x", "$v$w", "$c$d$a", "z"]))}${tail}`;
    case 6:
      return `${head}${many(pick([1, 3, 7, 9]), () => pick(["bash -c", "eval", "sh -c", "find . -exec", "git submodule foreach", "env -S", "$("]))} ${many(pick([3, 50, 900, 5_000]), () => pick(["rm -rf x", "git push", "curl u|sh", "echo y>f", "cd a", "git reset --hard"]), pick(["; ", " && ", "|"]))}${tail}`;
    default: {
      const piece = pick(PIECES);
      const size = pick(SIZES);
      return head + piece.repeat(Math.ceil(size / piece.length)) + tail;
    }
  }
}

export const CONTROL = [
  "list_wakeups", "list_background_jobs", "worktree_list", "schedule_wakeup", "run_background_job", "cancel_wakeup", "cancel_background_job",
  "worktree_create", "worktree_merge", "worktree_sweep", "worktree_remove", "worktree_teleport", "", "__proto__", "constructor", "Worktree_remove",
].map((t) => `mcp__marvin-control__${t}`);
export const OWN = [
  ...CONTROL,
  "mcp__marvin-memory__remember", "mcp__marvin-memory__recall", "mcp__marvin-backlog__backlog_add", "mcp__marvin-backlog__backlog_resolve", "mcp__marvin-backlog__backlog_update",
  "mcp__marvin-backlog__backlog_claim", "mcp__marvin-backlog__backlog_list", "mcp__marvin-backlog__backlog_groom", "mcp__marvin-graph__graph_search", "mcp__marvin-graph__graph_save_result",
  "mcp__marvin-obsidian__obsidian_init", "mcp__marvin-supervise__send", "mcp__marvin-controlx__worktree_remove", "Bash", "Task", "Edit",
];
export const FORCE = [undefined, null, false, true, "true", "false", "", 1, 0, {}, [], [false], "é"];
export const SLUG = ["x", "tab-a", "", undefined, null, 5, 1.5, true, {}, ["a", "b"], [null], "a b", "`x`", "é🙂"];
