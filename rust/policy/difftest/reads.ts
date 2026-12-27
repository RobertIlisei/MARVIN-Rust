// Generators for the path rules and the read-only shell rule, over a real
// scratch tree. Commands are only parsed, never run.
import { mkdirSync, mkdtempSync, realpathSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as C from "./corpus";

const { rnd, pick, chance } = C;
const many = <T>(min: number, max: number, make: () => T): T[] => Array.from({ length: min + rnd(max - min + 1) }, make);

const base = realpathSync(mkdtempSync(join(tmpdir(), "marvin-policy-reads-")));
export const PROJ = join(base, "proj");
export const WT = join(PROJ, ".marvin", "worktrees", "tab-a");
export const DATA = join(base, "data");
export const OUTSIDE = join(base, "outside");
const file = (path: string, text = "x\n") => {
  mkdirSync(join(path, ".."), { recursive: true });
  writeFileSync(path, text);
};
for (const root of [PROJ, WT]) {
  for (const name of ["src/a.ts", "src/b.ts", "src/deep/c.md", "docs/security/credentials.md", "docs/d.txt", "README.md", "package.json", "app log.txt", "é.txt", "secrets/s.txt", "config/app.yaml", "node_modules/pkg/test.pem", "build/out.key"]) {
    file(join(root, name));
  }
}
file(join(PROJ, ".env"));
file(join(PROJ, "config/.env.local"));
file(join(PROJ, "keys/server.pem"));
file(join(PROJ, ".ssh/id_rsa"));
file(join(PROJ, ".git/HEAD"));
file(join(PROJ, "vendored/repo/.git/HEAD"));
file(join(PROJ, "bare/HEAD"));
file(join(DATA, "sessions/s.jsonl"));
file(join(OUTSIDE, "o.txt"));
file(join(OUTSIDE, ".env"));
symlinkSync(OUTSIDE, join(PROJ, "out-link"));
symlinkSync(join(PROJ, "src"), join(PROJ, "src-link"));
symlinkSync(join(PROJ, ".env"), join(PROJ, "env-link"));
symlinkSync("loop", join(PROJ, "loop"));
symlinkSync(PROJ, join(WT, "up"));
symlinkSync(DATA, join(PROJ, "data-link"));

export const scope = () => ({
  cwd: pick([PROJ, PROJ, PROJ, WT, `${PROJ}/src`, `${PROJ}/docs`]),
  project: pick([PROJ, PROJ, PROJ, PROJ, `${PROJ}/`]),
  ...(chance(70) ? { home: pick([C.HOME, PROJ, base]) } : {}),
  ...(chance(70) ? { dataDir: pick([DATA, DATA, `${PROJ}/.data`, `${C.HOME}/.marvin`]) } : {}),
});

const NAMES = [
  "src", "src/a.ts", "src/b.ts", "src/deep", "docs", "docs/security/credentials.md", "README.md", "package.json", ".", "..", "./", "../..", "src/..",
  ".env", "config", "config/.env.local", "keys", "keys/server.pem", ".ssh", ".ssh/id_rsa", "secrets", "secrets/s.txt", "out-link", "out-link/o.txt", "out-link/.env",
  "src-link/a.ts", "env-link", "loop", "up/.env", "up/src", "data-link", "vendored/repo", "bare", "node_modules", "node_modules/pkg/test.pem", "build",
  "~", "~/x", "$HOME", "$HOME/x", "${HOME}/.ssh", "$PWD/src", "${PWD}/.env", "$TMPDIR/x", "$TMPDIR/..", "$OLDPWD", "$X", "/etc/passwd", "/etc", "/tmp/x", "/dev/null", "/dev/tty", "/",
  "*", "*.ts", "src/*", "src/*.ts", "*/a.ts", "*/*.pem", ".*", "**", "*.env", "?env", "[.]env", "[a-z]*", "[z-a]", "[!a]*", "*****x", "src/[ab].ts", "k*/*", "o*/*", "e*",
  "'app log.txt'", '"app log.txt"', "é.txt", "é.txt", "nope", "a\\ b", "-", "--", "=ls", "{}", "{a,b}", "'$(id)'", '"a$"', "a$", "`id`", "$(pwd)", "-delete", "SRC/A.TS", ".ENV",
];
const name = () => {
  if (chance(6)) return `${pick([PROJ, WT, OUTSIDE, DATA, base])}/${pick(NAMES)}`;
  const n = pick(NAMES);
  return chance(6) ? pick([`"${n}"`, `'${n}'`, `\\${n}`, `${n}/`, `./${n}`, `${n}//x`, `${n}/..`]) : n;
};

const READERS = ["ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "rg", "find", "sort", "uniq", "cut", "tr", "nl", "column", "diff", "comm", "stat", "file", "du", "df", "basename", "dirname", "realpath", "readlink", "pwd", "date", "which", "type", "test", "[", "true", "false", "jq", "sed", "cksum", "shasum", "md5", "md5sum", "sha256sum", "tree", "printenv", "echo", "printf", "cd", "git", "awk", "xargs", "tee", "rm", "env"];
const OPTIONS = [
  "-l", "-a", "-la", "-R", "-r", "-rn", "-n", "-i", "-v", "-c", "-h", "-L", "-s", "-f", "-F", "-o", "-u", "-e", "-x", "-U", "-d", "-t", "-k", "-m", "-A", "-B", "-C", "-E", "-q", "-z", "-0", "-1", "-20", "-.", "-g", "-uu", "-p", "-w",
  "-n5", "-n 5", "-c10", "-k1,2", "-t,", "-f1", "-d:", "-m1", "-L2", "-C3", "-ofile", "-U3", "-I x", "-P '*.ts'", "-g '*.env'", "-g!x", "-x '*.pem'", "-f src/a.ts", "-f /etc/passwd", "-eTODO", "-rf.env",
  "--recursive", "--include=*.ts", "--include '*.pem'", "--exclude=*.pem", "--exclude=.env", "--exclude='.env*'", "--exclude-dir=.ssh", "--exclude-dir node_modules", "--exclude=*", "--hidden", "--no-ignore", "--files", "--type-list", "--json", "--glob=*", "--iglob !*.env",
  "--pre=cat", "--pre cat", "--file=.env", "--output=x", "--output x", "--out=x", "--compress-program=sh", "--lines=5", "--bytes 3", "--color=auto", "--color auto", "--sort=size", "--max-depth 2", "--format=%n", "--help", "--version", "--follow", "--files0-from=x", "--", "--rawfile a x", "--slurpfile a .env", "--arg a b", "--indent 2", "--indent x",
];
const EXPRESSIONS = ["TODO", "'a|b'", "'.'", '"x y"', "'^x$'", "-name", "'*.ts'", "-type", "f", "-maxdepth", "1", "-newer", "-exec", "-delete", "-print", "-print0", "!", "\\(", "\\)", "-o", "-and", "-fprint", "-ls", "-L", "-regex", "-printf", "'%p\\n'", "-empty", "-path", "'./.ssh'"];
const SCRIPTS = ["1p", "'1,5p'", "'/x/p'", "'$p'", "'1,+3p'", "'p;p'", "'w out'", "'1e id'", "s/a/b/", "'r /etc/passwd'", "'/a\\/b/,$p'", "d", "'1p\nq'", "p"];
const FILTERS = [".", "'.a'", "-r", "-c", "'env'", "'$ENV'", "'.env'", "'import \"x\" as y; .'", "'$__loc__'", "'[.[]|.x]'"];
const GIT = ["status", "log", "diff", "show", "rev-parse", "branch", "blame", "push", "config", "grep", "cat-file"];
const GITARGS = ["--oneline", "-5", "--stat", "-p", "HEAD", "HEAD~1", "main..dev", "--", "-a", "-v", "-vv", "--list", "--merged", "--contains", "-d", "-D", "-m", "new-name", "origin/old", "--output=x", "--output", "--out", "--o", "--ext-diff", "--textconv", "--no-index", "--contents", "--show-signature", "--help", "HEAD:.env", "main:src/a.ts", "--format=%H", "--sort=-date", "--color", "--abbrev=4", "-r", "-l", "--show-current", "--no-color", "-dr", "--merged=main", "--points-at", "$HOME/x", "$X", "*.ts", "'*.env'", "../x", "/etc/passwd"];
const REDIR = [">/dev/null", "2>/dev/null", "2>&1", "&>/dev/null", ">&2", ">&-", ">/dev/null2", "> out.txt", ">>x", "< src/a.ts", "<<EOF", "<(ls)", ">| x", "<> x", "1>x", ">&x", "&>>/dev/null", "2>>/dev/null", "> /dev/null"];
const JOINS = [" | ", " && ", " || ", "; ", "\n", " |& ", " & ", " |\n", " && \n"];

function one(): string {
  const tool = pick(READERS);
  const words: string[] = [tool];
  if (tool === "git") {
    if (chance(25)) words.push(pick(["-C src", "-C vendored/repo", "-C bare", "-C /tmp", "-C ..", `-C ${OUTSIDE}`, "--no-pager", "-P", "-c a=b", "-C '*'", "-C out-link"]));
    words.push(pick(GIT), ...many(0, 3, () => (chance(75) ? pick(GITARGS) : name())));
  } else if (tool === "find") {
    words.push(...many(0, 2, name), ...many(0, 5, () => (chance(80) ? pick(EXPRESSIONS) : name())));
  } else if (tool === "sed") {
    words.push(...many(0, 2, () => pick(["-n", "-E", "-e", "--quiet", "-nE", "-i", "-r"])), pick(SCRIPTS), ...many(0, 2, name));
  } else if (tool === "jq") {
    words.push(...many(0, 2, () => (chance(60) ? pick(["-r", "-c", "-S", "-n", "-rc"]) : pick(OPTIONS))), pick(FILTERS), ...many(0, 2, name));
  } else if (tool === "test" || tool === "[") {
    words.push(pick(["-f", "-d", "-e", "-v", "-n", "-z"]), name(), ...(tool === "[" ? ["]"] : []));
  } else if (tool === "printenv") {
    words.push(...many(0, 2, () => pick(["HOME", "PATH", "ANTHROPIC_API_KEY", "USER", "-0"])));
  } else if (tool === "date") {
    words.push(...many(0, 3, () => pick(["+%s", "-u", "-R", "--utc", "-I", "-Iseconds", "-s", "0101", "--set=x", "--rfc-3339=date", "-r", "x"])));
  } else {
    if (/grep|rg/.test(tool) && chance(75)) words.push(...many(0, 2, () => pick(OPTIONS)), pick(EXPRESSIONS.slice(0, 5)));
    words.push(...many(0, 4, () => (chance(35) ? pick(OPTIONS) : name())));
  }
  if (chance(14)) words.push(pick(REDIR));
  return words.join(chance(97) ? " " : pick(["\t", "  ", " \\\n", " # c\n", "\u00a0"]));
}

export function reading(depth = 0): string {
  let out = one();
  while (chance(30)) out += pick(JOINS) + one();
  if (depth < 2 && chance(8)) {
    const variable = pick(["f", "file", "dir", "x", "path", "PATH", "fpath", "name"]);
    const list = many(0, 3, name).join(" ");
    out = `for ${variable} in ${list}; do ${reading(depth + 1).replace(/a\.ts|src\b/g, () => (chance(60) ? `$${variable}` : `"\${${variable}}"`))}; done${chance(20) ? pick([" | wc -l", " > /dev/null", " > x", "; echo $f"]) : ""}`;
  }
  return out;
}

export const readCommand = (): string => {
  const r = rnd(100);
  if (r < 80) return reading();
  if (r < 93) return C.mutate(reading());
  if (r < 96) return `${reading()}${pick(JOINS)}${C.command()}`;
  if (r < 98) return C.anyCommand();
  return (`${one()}${pick(JOINS)}`.repeat(1 + rnd(200)) + one()).slice(0, pick([7999, 8000, 8001, 9000]));
};

// ── curl, git branch, writes and the other shapes of the path rules ─────────

const CURL = ["-s", "-sS", "-I", "-L", "-f", "-v", "-k", "-q", "-4", "-N", "-g", "--compressed", "--fail-with-body", "-d", "-d @x", "--data=@.env", "--data-raw x", "-F f=@x", "-T x", "--upload-file x", "-X POST", "-X GET", "-XHEAD", "-XDELETE", "--request DELETE", "-o x", "-ox", "-o /dev/null", "-o-", "-sofile", "-O", "--remote-name", "-J", "-D h.txt", "--dump-header h", "--trace t", "--trace-ascii t", "-c jar", "-b jar", "--output-dir d", "--stderr f", "-K cfg", "--config cfg", "--next", "-:", "-H 'A: b'", "-H @x", "--header=@x", "-A u", "-e r", "-w '%{http_code}'", "-w @x", "-w '%output{x}'", "-m 5", "--max-time=5", "--max-time 5", "-r 0-10", "--retry 3", "-u a:b", "--netrc", "-x http://p", "--unix-socket s", "--", "-sSLo/dev/null", "-so", "-sm5", "--url http://x"];
const URLS = ["http://h/", "https://h/x?a=b", "HTTP://h", "h.com/x", "localhost:3030/api/health", "[::1]:80", "file:///etc/passwd", "ftp://h/", "dict://h", "scp:/x", "gopher://h", "x:/y", "h:80", "@x", "_h", "-", "$URL", "http://h/$X", '"http://h/$"', "$(id)", "a{1,2}"];
export const curlStage = (): string =>
  [pick(["curl", "curl", "curl", "\\curl", "/usr/bin/curl", "env curl", "wget", "'curl'"]), ...many(0, 4, () => pick(CURL)), ...many(0, 2, () => pick(URLS)), ...(chance(15) ? [pick(REDIR)] : [])].join(" ");

export const branchArgs = (): string[] => many(0, 4, () => pick(GITARGS));

const TARGETS = [
  "x", "src/x", "../x", "../../x", "/etc/x", "/tmp/x", "$HOME/x", "${HOME}/x", "$PWD/x", "${PWD}/../x", "$OLDPWD/x", "~/x", "~+/x", "~-/x", "~u/x", "$TMPDIR/x", "$X", "$X/y", "$(pwd)/x", "`pwd`/x", "${X:-/etc}/x", "$1", "a{..,b}/x", ".*/x", "src/.?/x",
  "out-link/x", "src-link/x", "up/x", "loop/x", "node_modules/x", "dist/x", "graphify-out/../src/a", "graphify-out/GRAPH.JSON", "graphify-out/graph.json", ".marvin/plans/p.md", ".Marvin//plans/p.md", ".marvin/./memory.md", ".marvin/x/../notices.json", "memory.md", "role-models.json", "host:/x", "/dev/null", "/dev/stdout", ".env", "é", "é", "",
];
const target = () => (chance(20) ? `${pick([PROJ, WT, OUTSIDE, PROJ.toUpperCase()])}/${pick(TARGETS)}` : chance(8) ? `"${pick(TARGETS)}"` : pick(TARGETS));
const WRITERS = ["echo x >", "echo x >>", "echo x 1>", "echo x 2>", "echo x &>", "echo x >|", "echo x <>", "echo x >", "echo x>", "cat a >&", "rm -rf", "mkdir -p", "touch", "chmod 755", "chown u", "tee -a", "cp a", "mv a", "ln -s", "rsync -a a", "scp a", "dd if=a of=", "sed -i s/a/b/", "sed -i -e x", "perl -pi -e x", "patch", "cp -t", "cp --target-directory=", "install -m 644 a", "unlink", "truncate -s0", "git -C", "make -C", "git push origin", "git push -o"];
const BEFORE = ["", "", "", "cd src && ", "cd .marvin && ", "cd /tmp; ", `cd ${OUTSIDE} && `, "cd - && ", "cd $X && ", "cd .. && ", "pushd docs; ", "popd; ", "(cd /tmp) && ", "(cd .. ; ls) ; ", "{ cd ..; }; ", "d=/etc; ", 'd="$HOME/x" && ', "d=$(mktemp -d); ", "B=main; ", "export d='../x'; ", "d=a; d=b; ", "for d in a b; do ", "for d in /etc; do ", "HOME=/x; ", "OLDPWD=$(x); ", "cd out-link && ", "R=$(git rev-parse --show-toplevel); cd \"$R\" && "];
export const writeCommand = (): string => {
  let out = many(1, 3, () => {
    const w = pick(WRITERS);
    const glue = w.endsWith("=") || (/[>]$/.test(w) && chance(40)) ? "" : " ";
    return `${pick(BEFORE)}${w}${glue}${chance(12) ? pick(['"$d"/x', "$d", '"$B"', "$(git branch --show-current)", '"$(x)"']) : target()}`;
  }).join(pick(["; ", " && ", " | ", "\n", " || "]));
  if (chance(10)) out += pick(["; make", " && cargo build", "; pnpm i", "; done", " && ls $HOME/.ssh", "; cat ~/x", "; cat $OLDPWD/x"]);
  return chance(10) ? C.mutate(out) : out;
};

export const at = () => ({
  home: pick([C.HOME, PROJ, "/home/u"]),
  cwd: pick([PROJ, WT, ".", null, "/", `${PROJ}/src`]),
  ...(chance(30) ? { oldCwd: pick([PROJ, "/etc", null]) } : {}),
});

export const aPath = (): string => {
  const head = pick([PROJ, PROJ, WT, DATA, OUTSIDE, base, "", "/", "/tmp", PROJ.toUpperCase(), "rel", "~"]);
  return [head, ...many(0, 4, () => pick(["..", ".", "", "src", "a.ts", "out-link", "src-link", "env-link", "loop", "up", "data-link", ".marvin", "worktrees", "tab-a", "SRC", "é", "é", ".env", "node_modules", "x y", "keys", "server.pem"]))].join("/");
};
export const word = (): string => (chance(50) ? pick(TARGETS) : chance(60) ? name() : C.junk(20));

// ── What the 2026-12-27 rules added ─────────────────────────────────────────

// Repositories whose config or hooks decide whether `git` may be read.
export const REPOS = [
  "[core]\n\tbare = false\n", "[core]\n\tfsmonitor = ./x", "[diff \"d\"]\n textconv = x", "[diff]\n\texternal = x", "[filter \"f\"]\n clean = x", "[core]\n pager = x",
  "[alias]\n  log = !x", "[include]\n path = x", "[core]\n worktree = /tmp/x", "[core]\n\thooksPath = .husky", "[core] hookspath = \".githooks\" # ours", "[core]\n\thooksPath = .husky/_", "[core]\n\thookspath = ~/h", "[CORE]\n\tFsMonitor=true", "[core]\n\tfsmonitor = false", "[remote \"o\"]\n url = x",
].map((config, i) => {
  const root = join(base, `repo-${i}`);
  file(join(root, ".git", "config"), `${config}\n`);
  file(join(root, ".git", "HEAD"), `ref: refs/heads/${pick(["main", "feat/x", "marvin/tab/a", "é"])}\n`);
  if (i % 3 === 0) file(join(root, ".git", "hooks", "post-index-change"), "#!/bin/sh\n");
  if (config.includes("husky")) file(join(root, ".husky", i % 2 ? "post-index-change" : "pre-commit"), "#!/bin/sh\n");
  if (config.includes(".githooks")) file(join(root, ".githooks", "post-index-change"), "#!/bin/sh\n");
  file(join(root, "a.ts"));
  return root;
});
export const repoScope = () => {
  const root = pick(REPOS);
  return { cwd: root, project: root, home: C.HOME };
};
export const gitRead = (): string => `git ${pick(["status", "diff", "diff --stat", "describe --dirty", "describe --tags", "log --oneline", "show HEAD --stat", "blame a.ts", "ls-files", "branch", "stash list", "grep x", "rev-parse HEAD", "-C . status"])}`;

// Globs against the files a secret name can hide behind.
for (const name of ["emo/\u{1F600}.pem", "emo/a.txt", "caps/Server.PEM", "names/id_rsa", "names/.npmrc", "names/token.txt", "readmit/.env", "readmit/.ignore"]) file(join(PROJ, name), name.endsWith(".ignore") ? "!.env\n" : "x\n");
export const globRead = (): string =>
  `${pick(["cat", "head", "wc -l", "grep -n x", "ls", "grep -rn x", "rg -n x", "grep -rn --include=*.txt x", "git log -p --", "git show"])} ${pick([
    "emo/*", "emo/?.pe?", "emo/?.p*", "emo/??.pem", "emo/[!a]*", "emo/[a-z]*", "emo/'\u{1F600}'*", "emo/\u{1F600}*", "emo/*.txt", "emo", "caps/[a-z]*", "caps/*.pem", "names/*", "names/id_*", "names/*.txt", "names", "readmit", ".e?v", "'.en?'", "':(glob).en?'", "':/.env'", "*/.*", "*/*", "docs/*.md", "**/*.ts", "[x]*",
  ])}`;

// ── Shell that writes, in the forms the containment rules follow ────────────

const PART = () => pick(["src", "../..", "/etc", PROJ, "$HOME", "a", "x y", "$(dirname src/a/b)", "$(dirname src//b)", "$(dirname //a)", "$(dirname a//)", "$(dirname ///a//b//)", "$(basename $f)", "$(mktemp -d)", "$(date +%s)", "${f%.ts}", "$D", "$$", "$1", "{a,b}", "{a,../../..}", "~", "*", "tab-b", "..", "é"]);
const FILE = () => many(1, 3, PART).join("/") + pick(["", "", ".ts", "/x", "/"]);
const ASSIGN = () => pick([`D=${FILE()}`, `D=\${D:-${FILE()}}`, `D=$(mktemp -d /tmp/x.XXXX)`, `D=$(pwd)`, `D="$(git rev-parse --show-toplevel)"`, `f=a; f=${FILE()}`, `export D=${FILE()}`, "D=$(date +%Y%m%d)", `D=(${FILE()} ${FILE()})`, `HOME=${FILE()}`, "read D", "local D"]);
const PUT = () => pick([
  `echo x > ${FILE()}`, `echo x >> "${FILE()}"`, `rm -rf ${FILE()}`, `touch "$D/${PART()}"`, `mkdir -p ${FILE()}`, `cp a ${FILE()}`, `mv ${FILE()} ${FILE()}`, `mv a b ${FILE()}`, `sort -o ${FILE()} a`, `sort -o${FILE()} a`, `sort --outp=${FILE()} a`, `uniq a ${FILE()}`,
  `git config ${pick(["", "--global ", "--system ", "--get ", "--file x "])}user.name ${PART()}`, `git -C ${FILE()} ${pick(["log", "commit -m x", "status"])}`, `git clone u ${FILE()}`, `git diff --output=${FILE()}`, `git worktree add ${FILE()}`,
  `sed -i '' ${pick(["s/a/b/", "-e 's/a$/b/'", "'12s/.*/`x`/'", "-e 1d -e 2d"])} ${FILE()}`, `perl ${pick(["-pi -e", "-0pi -e", "-0777pi -e", "-i.bak -pe", "-pi.orig -e", "-ne"])} 's/a/b/' ${FILE()}`, `tar -xf a.tar -C ${FILE()}`, `unzip a.zip -d ${FILE()}`, `curl -o ${FILE()} u`, `curl -sSo${FILE()} u`, `wget -O ${FILE()} u`, `ditto a ${FILE()}`,
  `make -C ${FILE()}`, `npm --prefix ${FILE()} install`, `pnpm --dir=${FILE()} test`, `cargo build --manifest-path ${FILE()}`, `find ${FILE()} -delete`, `find ${FILE()} -name x -exec rm {} \\;`, `tee -a ${pick(["~/.zshenv", "$HOME/.profile", "~/.ssh/authorized_keys", "~/Library/LaunchAgents/x.plist", "~/.config/git/config", "~/.gitconfig"])} < a`,
  `echo x >> ${pick(["~/.zshrc", "$HOME/.bash_profile", "${HOME}/.zlogin", "~/notes.txt", ".zshrc"])}`, `cat ${FILE()}`, `grep -r x ${FILE()}`, `ls ${FILE()}`, `[ -d ${FILE()} ] && echo y`, `ln -s ${FILE()} ${FILE()}`, `dd if=a of=${pick(['""', FILE()])}`, `install -d ${FILE()}`,
]);
const WRAP = (body: string): string => pick([
  () => body, () => body, () => body,
  () => `for f in ${many(1, 3, FILE).join(" ")}; do ${body}; done`,
  () => `for D in $(ls ${PART()}); do ${body}; done`,
  () => `git ls-files -d | while read -r f; do ${body}; done`,
  () => `find . -name x | while IFS= read -r D; do ${body}; done`,
  () => `if true; then ${ASSIGN()}; fi; ${body}`,
  () => `cd ${FILE()} && ${body}`,
  () => `cd "$D" && ${body}`,
  () => `pushd ${FILE()} && ${body} && popd && ${PUT()}`,
  () => `(cd ${FILE()} && ${body}); ${PUT()}`,
  () => `cat > ${pick(["run.sh", "a.sh", "t.ts"])} <<'${pick(["E", "EOF"])}'\n${body}\nEOF\n${pick(["sh run.sh", "bash a.sh", "./run.sh", ". ./a.sh", "cat run.sh", "mv run.sh b.sh; bash b.sh", "cp a.sh /tmp/y; sh /tmp/y", "find . -name a.sh -exec bash {} \\;", "cat a.sh | sh"])}\nE`,
  () => `bash <<'X'\n${body}\nX`,
  () => `mk(){ ${body}; }`,
  () => `${pick(["sh -c", "bash -lc", "zsh -c"])} '${body.replace(/'/g, "")}'`,
])();
export const shapedWrite = (): string => {
  const out = many(1, 3, () => WRAP(chance(40) ? `${ASSIGN()}; ${PUT()}` : PUT())).join(pick(["; ", " && ", "\n", " || ", " | "]));
  return chance(8) ? C.mutate(out) : out;
};
