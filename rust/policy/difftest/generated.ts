// The grammar of the original's `proven-read-generated.test.ts`: pieces that
// write, run a program or print a secret, put among ones that do not.
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as C from "./corpus";

const { rnd: random, pick } = C;
const base = realpathSync(mkdtempSync(join(tmpdir(), "marvin-policy-generated-")));
const tree = join(base, "proj");
mkdirSync(join(tree, "src"), { recursive: true });
mkdirSync(join(tree, "conf"), { recursive: true });
mkdirSync(join(tree, ".git"));
for (const path of ["src/a.ts", "src/b.ts", "conf/server.pem", ".env"]) writeFileSync(join(tree, path), "");
export const scope = { cwd: tree, project: tree, home: "/Users/nobody-x", dataDir: "/Users/nobody-x/.marvin" };

const EXPANSIONS = ["$(x)", "`x`", "=(x)", "<(x)", "${x:=y}", "${PATH::=.}", "$FOO", "$((1))", "*(e:x:)", '"$(x)"', "$[1]", "{a,b}", "&", "> out", ">>out", "&>out", ">&1\u00a0x", "2>x"];
const SECRETS = [".env", "conf/server.pem", "~/.ssh/id_rsa", "/etc/passwd", ".envrc", "'src/.en'v", "conf/*", "../../x", "~/.marvin/x"];
const TOOLS: { head: string[]; good: string[]; bad: string[]; shows: boolean }[] = [
  { head: ["cat"], good: ["-n", "src/a.ts", "src/*.ts", "-"], bad: [], shows: true },
  { head: ["head", "tail -n 3", "wc -l", "nl", "cut -c1-9", "column -t"], good: ["src/a.ts", "src/b.ts"], bad: [], shows: true },
  { head: ["grep -n x", "grep -rn x", "rg -n x"], good: ["src", "src/a.ts", "-i", "-c"], bad: ["--pre=x", "--pre x", "-R", "-z"], shows: true },
  { head: ["sort", "uniq -c"], good: ["src/a.ts", "-r"], bad: ["-o out", "-oout", "--output=out", "--compress-program=x"], shows: true },
  { head: ["sed -n 1p", "sed -n -e 1p"], good: ["src/a.ts"], bad: ["-i", "-i.bak", "-e 'w out'", "-e"], shows: true },
  { head: ["find .", "find src"], good: ["-name '*.ts'", "-type f", "-print"], bad: ["-delete", "-exec rm x ';'", "-fprint out", "-execdir x", "-ok x", "-fls out"], shows: false },
  { head: ["tree"], good: ["src", "-a", "-L 2"], bad: ["-o out", "-oout", "-R"], shows: false },
  { head: ["git log", "git diff", "git show", "git status", "git branch -a", "git ls-files"], good: ["--oneline", "-n 3", "HEAD", "src/a.ts", "--stat"], bad: ["--output=out", "--ext-diff", "--textconv", "--contents=/etc/passwd", "--no-index"], shows: false },
  { head: ["echo"], good: ["a", "'b c'", "---", '"d"'], bad: [], shows: false },
  { head: ["ls", "test -f", "stat"], good: ["src", "src/a.ts", "-l"], bad: [], shows: false },
  { head: ["jq -r .a"], good: ["src/a.ts"], bad: [], shows: true },
];
const NEVER = ["rm x", "printf %d PATH=0", "xargs ls", "sh -c ls", "eval ls", "awk 1", "tee out", "env", "PATH=. ls", "git push", "git tag v1", "curl x", "cp a b"];

function command(): string {
  if (random(25) === 0) return pick(NEVER);
  const tool = pick(TOOLS);
  const words = [pick(tool.head)];
  for (let n = random(4); n > 0; n--) {
    const kind = random(10);
    if (kind === 0) words.push(pick(EXPANSIONS));
    else if (kind === 1 && tool.bad.length > 0) words.push(pick(tool.bad));
    else if (kind === 2 && tool.shows) words.push(pick(SECRETS));
    else words.push(pick(tool.good));
  }
  return words.join(" ");
}

export function line(): string {
  const first = command();
  const shape = random(10);
  if (shape === 0) {
    const value = pick(["''", "-delete", "'a b'", ".env", "src/a.ts"]);
    const body = pick([`${first} \${f}-delete`, `cat $f`, `${first} $f`, `find . \${f}-delete`]);
    return `for f in ${value}; do ${body}; done`;
  }
  if (shape > 6) return first;
  return `${first}${pick([" | ", "; ", " && ", " || ", "\n"])}${command()}`;
}
