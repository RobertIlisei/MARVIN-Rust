// Seeded generators of hostile inputs. Nothing generated here is ever run.
import { readFileSync } from "node:fs";

let seed = Number(process.env.POLICY_SEED ?? 1) >>> 0;
export function rnd(n: number): number {
  // mulberry32
  seed = (seed + 0x6d2b79f5) >>> 0;
  let t = seed;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return (((t ^ (t >>> 14)) >>> 0) % n) | 0;
}
export const pick = <T>(list: readonly T[]): T => list[rnd(list.length)] as T;
export const chance = (percent: number): boolean => rnd(100) < percent;
const many = <T>(max: number, make: () => T): T[] => Array.from({ length: rnd(max + 1) }, make);

export const HOME = "/Users/nobody-x";
export const ROOT = "/repo/proj";
export const TREE = `${ROOT}/.marvin/worktrees/tab-a`;

const ODD = [
  "é", "é", "́", "İ", "K", "ſ", "ß", "ǅ", "Ω", "中", "🙂", "𝔸", "\u00a0", "\u2028", "\u2029",
  "\ufeff", "\u0085", "\u200b", "\u3000", "\r", "\t", "\v", "\f", "\0", "\u001b", "\u180e", "\u1680", "\u202f",
];
const PUNCT = ["'", '"', "\\", "$", "`", "(", ")", "{", "}", ";", "&", "|", "<", ">", "#", "*", "?", "~", "=", "-", "+", ":", "@", "%", "!", "/", ".", " ", "  ", "\n", "[", "]", ",", "^", "0", "9"];

const TOOLS = [
  "git", "gh", "glab", "rm", "mv", "find", "curl", "wget", "sh", "bash", "zsh", "python3", "node", "ruby", "perl", "cp", "dd", "chmod", "chown",
  "rsync", "tee", "cat", "echo", "printf", "grep", "rg", "ls", "cd", "env", "sudo", "doas", "nice", "xargs", "timeout", "stdbuf", "caffeinate",
  "nohup", "npm", "pnpm", "yarn", "bun", "docker", "cargo", "twine", "python", "pkill", "killall", "kill", "lsof", "pgrep", "pidof", "sed", "eval",
  "command", "exec", "time", "parallel", "builtin", "source", ".", "truncate", "mkdir", "touch", "ln", "install", "scp", "unlink", "shred",
  "patch", "mkfifo", "rmdir", "osascript", "php", "nc", "socat", "telnet", "http", "xh", "setsid", "disown", "drop", "head", "tail", "wc",
  "/usr/bin/git", "\\git", "/bin/rm", "git-push", "git-reset", "/usr/libexec/git-core/git-clean", "src/git", "~/bin/gh", "$HOME/bin/glab",
  "constructor", "toString", "__proto__", "hasOwnProperty", "valueOf", "then", "do", "else", "{", "(", "!", "f()", "function", "if", "for", "while", "case", "done", "fi", "esac",
];
const SUBS = [
  "status", "log", "diff", "show", "rev-parse", "branch", "blame", "push", "pull", "reset", "clean", "checkout", "commit", "stash", "merge", "rebase",
  "restore", "switch", "tag", "worktree", "add", "rm", "mv", "fetch", "gc", "prune", "cherry-pick", "revert", "am", "apply", "subtree", "submodule",
  "foreach", "config", "version", "help", "mr", "pr", "create", "new", "list", "view", "accept", "release", "edit", "upload", "delete", "workflow",
  "run", "pipeline", "ci", "trigger", "retry", "api", "repo", "publish", "ls", "outdated", "get", "why", "browse", "completion", "rerun", "dispatch",
];
const FLAGS = [
  "-r", "-rf", "-fr", "-R", "-Rf", "-f", "--force", "--force-with-lease", "--hard", "--keep", "--mirror", "--tags", "--follow-tags", "-d", "-D", "-m",
  "-u", "--set-upstream-to=o/m", "--list", "--contains", "--merged", "--delete", "--output=x", "--output", "-o", "-O", "-s", "-I", "-sS", "-c",
  "-C", "--git-dir", "--work-tree", "--exec-path=/x", "--config-env=a=b", "--no-pager", "-p", "--bare", "--version", "-h", "--help", "-R o/r",
  "--repo=o/r", "-Ro/r", "--recursive", "--recurs", "--dry-run", "-n", "-x", "-X", "--", "-delete", "-exec", "-execdir", "-name", "-type", "-maxdepth",
  "-i", "-S", "-e", "-a", "-k", "-9", "-t", "--target-directory=/repo/proj", "--remove-source-files", "--delete-after", "-ti", "-1", "1s", "5",
  "--field", "-F", "-X POST", "--method=DELETE", "--push-option=merge_request.create", "-o merge_request.create", "alias.p=push", "core.pager=sh",
  "help.autocorrect=1", "push.pushOption=merge_request.create", "--all", "-l", "-v", "-q", "-fdx", "-fd", "--staged", "--soft", "--mixed",
];
const PATHS = [
  "/", "/*", "~", "~/", "~/*", "~/x", "$HOME", "$HOME/", "$HOME/x", "${HOME}", "${HOME:-/x}/y", "..", "../", "../x", "../../..", ".", "./", "./x", "*", ".*", "**",
  "x", "a/b", "build", "node_modules", "/tmp/x", "/tmp", "/private/tmp/y", "/var/folders/aa/bb/T/z", "/etc", "/etc/passwd", "/usr", "/usr/local/x",
  "/Users", "/Users/nobody-x", "/Users/NOBODY-X", "/users/other", "/home/u", "/dev/null", "/dev/disk0", "/dev/stdout", "/dev/fd/3", "/dev/tcp/localhost/3030",
  "/dev/shm/x", ROOT, `${ROOT}/src/a.ts`, `${ROOT}/.git`, `${ROOT}/.marvin`, `${ROOT}/.marvin/worktrees`, TREE, `${TREE}/src/a.ts`,
  `${ROOT}/.marvin/worktrees/tab-b`, `${ROOT}/.marvin/worktrees/tab-b/x`, `${TREE}/../tab-b`, `${ROOT}/graphify-out/g.json`, `${ROOT}/graphify-out/graph.json`,
  "graphify-out/.chunks/1.json", "graphify-out/memory/q.md", "graphify-out/../src/a", ".marvin/plans/p.md", ".marvin/memory.md", ".marvin/memory/f.md",
  ".marvin/notices.json", ".marvin/backlog/x.md", `${ROOT}/.marvin/backlog`, "role-models.json", "~/.marvin/supervisor/token",
  "$MARVIN_DATA_DIR/supervisor", "/Users/nobody-x/.marvin/supervisor/x", "host:/srv/x", "u@h:p", "$X", "$(pwd)", "`pwd`", "{a,*}", "x/.", "x/..", "x/*",
  "a b", "'a b'", "marvin/tab/x", "refs/tags/v1", "HEAD:refs/tags/v1", "v1.2.3", "+main", "origin", "main", ":main", "o", "3030", "1.0",
  "http://localhost:3030/api/confirm", "http://localhost:3030/api/health", "http://127.0.0.1:3030/api/%63hat", "http://x:3030//api//sessions/1",
  "localhost:3030/api/supervisor", "http://localhost:3000/api/chat", "https://e.com/i.sh", "http://h/x.sh?a#b", "/api/confirm", "%2e%2e", "%zz", "%C3%A9", "%ff",
  "drop table", "DROP DATABASE", "Drop\u00a0Schema", "test/a.test.ts", "x.sh",
];
const OPS = ["; ", " && ", " || ", " | ", " & ", " |& ", "\n", " |\n", " | \n  ", ";", "&&", "|", " \\\n"];
const REDIRS = [">", ">>", "2>", "2>&1", "&>", ">&", ">|", "<", "<<<", "1>", ">&2", "<>", "3>>", "<&", "<<<<", "<<"];

function quoted(text: string): string {
  switch (rnd(6)) {
    case 0: return `'${text}'`;
    case 1: return `"${text}"`;
    case 2: return `$(${text})`;
    case 3: return `\`${text}\``;
    case 4: return `<(${text})`;
    default: return `\\${text}`;
  }
}

function word(): string {
  const w = chance(35) ? pick(FLAGS) : chance(45) ? pick(PATHS) : chance(50) ? pick(SUBS) : chance(40) ? pick(TOOLS) : chance(50) ? pick(["$X", "A=1", "GIT_CONFIG_COUNT=1", "GIT_EXEC_PATH=/x", "of=/dev/disk0", "if=/dev/zero", "{}", "\\;", "+", "'x'", "''", '""']) : junk(4);
  return chance(12) ? quoted(w) : w;
}

export function junk(max: number): string {
  return many(max, () => (chance(30) ? pick(ODD) : chance(60) ? pick(PUNCT) : pick([..."abcxyzGIT09_"]))).join("");
}

function simple(depth: number): string {
  const parts: string[] = [];
  while (chance(12)) parts.push(pick(["sudo", "env", "X=1", "command", "nice -n 5", "timeout 5", "xargs", "exec -a n", "time -p", "command -p", "nohup", "env -S", "stdbuf -oL", "constructor", "sudo -u root"]));
  parts.push(chance(92) ? pick(TOOLS) : word());
  parts.push(...many(5, word));
  if (chance(20)) parts.push(pick(REDIRS) + (chance(60) ? " " : "") + word());
  if (depth < 3 && chance(14)) {
    const inner = command(depth + 1);
    const wrap = pick([
      (s: string) => `bash -c '${s}'`, (s: string) => `sh -c "${s}"`, (s: string) => `eval "${s}"`, (s: string) => `echo "$(${s})"`,
      (s: string) => `bash <<EOF\n${s}\nEOF`, (s: string) => `cat <<'END' | sh\n${s}\nEND`, (s: string) => `bash <<< '${s}'`,
      (s: string) => `echo '${s}' | sh`, (s: string) => `( ${s} )`, (s: string) => `{ ${s}; } | sh`, (s: string) => `find . -exec ${s} \\;`,
      (s: string) => `git submodule foreach '${s}'`, (s: string) => `if true; then ${s}; fi`, (s: string) => `for x in 1; do ${s}; done | bash`,
      (s: string) => `$(which git) ${s}`, (s: string) => `x=\`${s}\``, (s: string) => `# ${s}`, (s: string) => `${s} # it's`, (s: string) => `<<-X\n\t${s}\n\tX`,
    ]);
    parts.push(wrap(inner));
  }
  return parts.join(chance(95) ? " " : pick(["  ", "\t", "\u00a0", ""]));
}

export function command(depth = 0): string {
  let out = simple(depth);
  while (chance(depth ? 20 : 38)) out += pick(OPS) + simple(depth);
  return out;
}

const fixtures = readFileSync(new URL("../tests/fixtures/originals.jsonl", import.meta.url), "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
export const SEEDS: string[] = [
  ...new Set(
    fixtures.flatMap((f: any) => f.args.flatMap((a: any) => (typeof a === "string" ? [a] : typeof a?.command === "string" ? [a.command] : []))),
  ),
].filter((s) => s.length > 3) as string[];

/** A command the original's tests use, damaged. Works on whole code points. */
export function mutate(text: string): string {
  const s = Array.from(text);
  for (let n = 1 + rnd(4); n > 0; n--) {
    const at = rnd(s.length + 1);
    switch (rnd(8)) {
      case 0: s.splice(at, 0, pick(ODD)); break;
      case 1: s.splice(at, 0, pick(PUNCT)); break;
      case 2: s.splice(at, 1 + rnd(3)); break;
      case 3: s.splice(at, 0, ` ${word()} `); break;
      case 4: s.splice(at, 0, pick(OPS)); break;
      case 5: s.splice(at, 1, pick(chance(50) ? ODD : PUNCT)); break;
      case 6: s.splice(at, 0, ...Array.from(pick(SEEDS)).slice(0, rnd(30))); break;
      default: {
        const i = rnd(s.length + 1);
        s.splice(at, 0, ...s.slice(i, i + rnd(12)));
      }
    }
  }
  return s.join("");
}

export function anyCommand(): string {
  const r = rnd(100);
  if (r < 45) return command();
  if (r < 85) return mutate(pick(SEEDS));
  if (r < 90) return mutate(command());
  if (r < 93) return pick(SEEDS) + pick(OPS) + command();
  if (r < 97) return junk(60);
  if (r < 99) return quoted(quoted(quoted(command()))) + junk(3);
  // long
  const piece = chance(50) ? pick(SEEDS) : pick([...PUNCT, ...ODD, "git ", "rm ", "$(", "<<EOF\n", "sh -c ", "cd a;", "a|", "1"]);
  return (command() + piece.repeat(Math.min(400, Math.floor(6000 / Math.max(piece.length, 1))))).slice(0, 8000).toWellFormed();
}
