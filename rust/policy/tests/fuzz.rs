//! No input may panic: seeded random text and JSON through every entry point.
//! `POLICY_FUZZ=1000000 cargo test --release --test fuzz` for a long run.

#![allow(clippy::unwrap_used)] // Tests: a failed unwrap is a failed test.

#[path = "../difftest/dispatch.rs"]
mod dispatch;

use serde_json::{Value, json};

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }
}

const PIECES: &[&str] = &[
    "git",
    " ",
    " ",
    " ",
    "push",
    "rm",
    "-rf",
    "-r",
    "mv",
    "cd",
    "find",
    "xargs",
    "sh",
    "-c",
    "bash",
    "curl",
    "|",
    "&",
    ";",
    "&&",
    "\n",
    "\\",
    "'",
    "\"",
    "`",
    "$(",
    "<(",
    "(",
    ")",
    "{",
    "}",
    "<",
    ">",
    "<<",
    "<<<",
    "<<-",
    "EOF",
    "#",
    "=",
    "-",
    "--",
    "/",
    "..",
    "~",
    "$HOME",
    "${HOME",
    "*",
    "?",
    ".",
    ":",
    "%",
    "%c3",
    "%a9",
    "é",
    "\u{301}",
    "İ",
    "K",
    "🙂",
    "𝔸",
    "\0",
    "\r",
    "\t",
    "\u{a0}",
    "\u{2028}",
    "\u{feff}",
    "\u{85}",
    "1",
    "9",
    "a",
    "x",
    "env",
    "sudo",
    "constructor",
    "__proto__",
    "marvin/",
    ".marvin/",
    "backlog",
    "plans/",
    "graphify-out/",
    "localhost:3030/api/chat",
    "eval",
    "dd",
    "of=",
    "sed",
    "-i",
    "node",
    "-e",
    "open(",
    "gh",
    "glab",
    "mr",
    "create",
    "-o",
    "merge_request.create",
    "alias.",
    "${",
    "$((",
    "[",
    "]",
    "ls",
    "cat",
    "grep",
    "-r",
    "rg",
    "diff",
    "jq",
    "for",
    " in ",
    " do ",
    "done",
    "$f",
    "$PWD",
    "$TMPDIR",
    "$OLDPWD",
    "/dev/null",
    "2>&1",
    ".env",
    "src",
    "git log",
    "git branch",
    "--output",
    "--exclude=",
    "-sS",
    "http://",
    "[a-",
    "!",
];

fn text(rng: &mut Rng) -> String {
    let n = match rng.below(100) {
        0 => 2_000,
        _ => rng.below(30),
    };
    (0..n)
        .map(|_| {
            if rng.below(8) == 0 {
                char::from_u32(rng.below(0x11_0000) as u32).map_or_else(String::new, String::from)
            } else {
                (*rng.pick(PIECES)).to_string()
            }
        })
        .collect()
}

fn value(rng: &mut Rng, depth: usize) -> Value {
    const KEYS: &[&str] = &[
        "command",
        "file_path",
        "notebook_path",
        "path",
        "url",
        "pattern",
        "glob",
        "old_string",
        "new_string",
        "content",
        "subagent_type",
        "run_in_background",
        "prompt",
        "description",
        "kind",
        "paths",
        "from",
        "to",
        "name",
        "mode",
        "message",
        "branch",
        "remote",
        "action",
        "force",
        "strategy",
        "home",
        "cwd",
        "worktree",
        "workDir",
        "agentID",
        "readOnly",
        "mcpServer",
        "source",
    ];
    match rng.below(if depth > 2 { 5 } else { 8 }) {
        0 => Value::Null,
        1 => json!(rng.below(2) == 0),
        2 => json!(rng.below(10)),
        3 | 4 => json!(text(rng)),
        5 => Value::Array((0..rng.below(4)).map(|_| value(rng, depth + 1)).collect()),
        _ => Value::Object(
            (0..rng.below(8))
                .map(|_| ((*rng.pick(KEYS)).to_string(), value(rng, depth + 1)))
                .collect(),
        ),
    }
}

const FUNCTIONS: &[&str] = &[
    "toolPolicy",
    "mcpToolPolicy",
    "looksLikeSubagentDispatch",
    "supervisorBoundaryDenial",
    "vcsInvocations",
    "gitArgs",
    "takeHeredocs",
    "takeSubstitutions",
    "commandIndex",
    "cleanArg",
    "splitStages",
    "stageWords",
    "readShell",
    "resolvePath",
    "canonicalForms",
    "protectedPathDenial",
    "siblingTreeDenial",
    "hasDenySegment",
    "isSecretFileName",
    "fsWritePolicy",
    "normaliseRel",
    "isInsideLane",
    "laneVerdict",
    "describeLane",
    "classifyMeteredCiRisk",
    "classifySharedTreeRisk",
    "isSafeRef",
    "isSafePathspec",
    "isSafeRemote",
    "isSafeCommitMessage",
    "containsForbiddenFlag",
    "gitWritePolicy",
    "parsePorcelainV2",
    "classifyToolCall",
    "writesUnderGraphOut",
    "remapGraphExtractionDispatch",
    "isMutatingToolCall",
    "isInsideWorktree",
    "implementerWorktreePolicy",
    "sessionWorktreePolicy",
    "mainTreeRedirect",
    "localOnlyIntegrationPolicy",
    "isProvenRead",
    "isPlainFetch",
    "branchOnlyLists",
    "expandWord",
    "expandPath",
    "shellPlaces",
    "unprovenPart",
    "harmlessLook",
    "tooLongToFollow",
    "isReservedWorktreeEnvName",
    "asShellCall",
    "shellWrites",
    "shellBuilds",
    "shellHomeReferences",
    "lexicalPath",
    "physicalPath",
    "foldName",
    "namings",
    "within",
    "mayBeWithin",
];
const TOOLS: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "NotebookEdit",
    "Read",
    "Grep",
    "Task",
    "Agent",
    "Monitor",
    "Workflow",
    "mcp__x__y",
    "",
];

#[test]
fn no_input_panics() {
    let count: usize = std::env::var("POLICY_FUZZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20_000);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // A small tree for the rules that look at the disk: the only folder they
    // are pointed at.
    let tree = std::env::temp_dir().join(format!("marvin-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(tree.join("src/a")).unwrap();
    std::fs::write(tree.join("src/x.ts"), "").unwrap();
    std::fs::write(tree.join(".env"), "").unwrap();
    let tree = std::fs::canonicalize(&tree).unwrap();
    let tree = tree.to_str().unwrap();
    let scope =
        json!({ "cwd": tree, "project": tree, "home": "/home/u", "dataDir": "/home/u/.marvin" });
    let env =
        json!({ "home": "/home/u", "cwd": "/repo", "port": "3030", "dataDir": "/home/u/.marvin" });
    for _ in 0..count {
        let name = *rng.pick(FUNCTIONS);
        let first = match name {
            "toolPolicy"
            | "classifyToolCall"
            | "supervisorBoundaryDenial"
            | "implementerWorktreePolicy"
            | "sessionWorktreePolicy"
            | "localOnlyIntegrationPolicy"
            | "looksLikeSubagentDispatch"
            | "isMutatingToolCall"
            | "writesUnderGraphOut"
            | "remapGraphExtractionDispatch" => json!(rng.pick(TOOLS)),
            "gitArgs"
            | "commandIndex"
            | "containsForbiddenFlag"
            | "describeLane"
            | "branchOnlyLists" => {
                Value::Array((0..rng.below(8)).map(|_| json!(text(&mut rng))).collect())
            }
            "gitWritePolicy" | "fsWritePolicy" => value(&mut rng, 0),
            _ => json!(text(&mut rng)),
        };
        let mut second = value(&mut rng, 0);
        if rng.below(2) == 0 {
            second = json!({ "command": text(&mut rng), "file_path": text(&mut rng), "home": text(&mut rng), "cwd": text(&mut rng), "worktree": text(&mut rng), "workDir": text(&mut rng), "subagent_type": "general-purpose" });
        }
        if matches!(name, "isProvenRead") {
            second = scope.clone();
        }
        let mut third = if rng.below(2) == 0 {
            json!(text(&mut rng))
        } else {
            value(&mut rng, 0)
        };
        if name == "toolPolicy" {
            third = scope.clone();
        }
        let fourth = json!(text(&mut rng));
        let request =
            json!({ "fn": name, "env": env, "args": [first, second, third, fourth], "exists": {} });
        let answer = dispatch::dispatch(&request);
        assert!(
            answer.get("ret").is_some() || answer["throw"] == true,
            "{request}"
        );
    }
    let _ = std::fs::remove_dir_all(tree);
}
