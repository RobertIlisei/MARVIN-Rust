//! The original's cases for the project context and the instruction files
//! (`breakdown`, `context-index`, `instruction-files`, `instruction-rules`).

mod common;

use common::{age, context, dir, section};
use marvin_context::approx_tokens;
use marvin_context::instructions::{
    Role, resolve_instruction_files, resolve_instructions, rule_matches,
};

#[tokio::test]
async fn breakdown_reflects_the_text() {
    let wd = dir();
    wd.put("README.md", &format!("# Demo\n\n{}", "x ".repeat(400)));
    wd.put(
        ".marvin/memory.md",
        &format!("# Memory\n\n- [fact](f.md) — {}", "y ".repeat(300)),
    );
    let found = context(&wd).await;
    assert!(found.text.contains("# Project context"));
    assert!(found.text.contains("## README.md"));
    let labels: Vec<&str> = found.breakdown.iter().map(|s| s.label).collect();
    assert!(labels.contains(&"Project docs") && labels.contains(&"Project memory"));
    assert!(found.breakdown.iter().all(|s| s.approx_tokens > 0));
    let sum: usize = found.breakdown.iter().map(|s| s.approx_tokens).sum();
    let whole = approx_tokens(&found.text);
    assert!(sum <= whole && sum * 2 > whole);
}

#[tokio::test]
async fn instruction_files_lead_the_documents() {
    let wd = dir();
    wd.put("CLAUDE.md", "SHARED-RULE");
    wd.put("CLAUDE.local.md", "LOCAL-RULE");
    wd.put("README.md", "READ-ME");
    wd.put(".claude/rules/always.md", "ALWAYS-RULE");
    wd.put(
        ".claude/rules/scoped.md",
        "---\npaths:\n  - src/**\n---\nSCOPED-RULE",
    );
    let text = context(&wd).await.text;
    let at = |needle| text.find(needle).expect(needle);
    assert!(at("SHARED-RULE") < at("LOCAL-RULE"));
    assert!(at("ALWAYS-RULE") < at("READ-ME"));
    assert!(!text.contains("SCOPED-RULE"));
}

#[tokio::test]
async fn nothing_to_inject() {
    let wd = dir();
    let found = context(&wd).await;
    assert_eq!(found.text, "");
    assert!(found.breakdown.is_empty());
}

#[tokio::test]
async fn decisions_are_the_recent_slice() {
    let wd = dir();
    for i in 1..=30_u64 {
        let path = wd.put(
            &format!("docs/adr/{i:04}-decision-{i}.md"),
            &format!("# ADR-{i:04}: Decision number {i}\n"),
        );
        age(&path, 1_700_000_000 + i);
    }
    let block = section(&context(&wd).await.text, "## Architecture Decision Records");
    for needle in [
        "30",
        "Decision number 30",
        "Decision number 11",
        "scope:\"knowledge\"",
    ] {
        assert!(block.contains(needle), "{needle}");
    }
    assert!(!block.contains("Decision number 10\n"));
}

#[tokio::test]
async fn memory_index_short_whole_long_by_date() {
    let short = dir();
    short.put(
        ".marvin/memory.md",
        "# Memory\n\n- [a](a.md) — fact A\n- [b](b.md) — fact B\n",
    );
    let block = section(&context(&short).await.text, "## Project memory");
    assert!(block.contains("fact A") && block.contains("fact B"));
    assert!(!block.contains("recent tail"));

    let long = dir();
    let lines: Vec<String> = (0..120)
        .map(|i| format!("- [[memory/fact-{i:03}]] — durable fact {i} about the system, long enough to fill the index"))
        .collect();
    long.put(
        ".marvin/memory.md",
        &format!("# Memory\n\n{}\n", lines.join("\n")),
    );
    for i in 0..120_u64 {
        let slug = format!("fact-{i:03}");
        let path = long.put(
            &format!(".marvin/memory/{slug}.md"),
            &format!("---\nname: {slug}\ndescription: hook of {slug}\n---\n\nbody\n"),
        );
        age(&path, 1_767_000_000 + i * 60);
    }
    let block = section(&context(&long).await.text, "## Project memory");
    for needle in ["120 facts", "`recall`", "fact-119", "fact-115"] {
        assert!(block.contains(needle), "{needle}");
    }
    assert!(!block.contains("fact-114") && !block.contains("fact-000"));
    assert!(approx_tokens(&block) < 450);
}

#[tokio::test]
async fn memory_index_without_fact_files_counts_lines() {
    let wd = dir();
    let lines: Vec<String> = (0..80)
        .map(|i| format!("- [f{i}](f{i}.md) — durable fact number {i} about the system"))
        .collect();
    wd.put(
        ".marvin/memory.md",
        &format!("# Memory\n\n{}\n", lines.join("\n")),
    );
    let block = section(&context(&wd).await.text, "## Project memory");
    assert!(block.contains("80 facts") && block.contains("`recall`"));
    assert!(!block.contains("durable fact number 3 "));
}

#[tokio::test]
async fn long_backlog_keeps_its_newest_end() {
    let wd = dir();
    let items: Vec<String> = (0..200)
        .map(|i| format!("- [item {i}](backlog/i{i}.md) — follow-up work item {i}"))
        .collect();
    wd.put(
        ".marvin/backlog.md",
        &format!("# Backlog\n\n{}\n", items.join("\n")),
    );
    let block = section(&context(&wd).await.text, "## Project backlog");
    assert!(block.contains("follow-up work item 199") && block.contains("`backlog_list`"));
    assert!(approx_tokens(&block) < 1600);
}

#[tokio::test]
async fn instructions_in_the_context() {
    let alone = dir();
    alone.put("AGENTS.md", "# Agents\nRun make check before committing.\n");
    let text = context(&alone).await.text;
    assert!(text.contains("## AGENTS.md") && text.contains("Run make check before committing."));

    let imports = dir();
    imports.put("CLAUDE.md", "@AGENTS.md\n\nClaude-only line.\n");
    imports.put("AGENTS.md", "Shared rule.\n");
    let text = context(&imports).await.text;
    assert!(text.contains("## CLAUDE.md (imports AGENTS.md)") && text.contains("Shared rule."));
    assert!(!text.contains("\n@AGENTS.md\n"));

    let copy = dir();
    let rules: Vec<String> = (0..12).map(|i| format!("- rule {i}")).collect();
    copy.put("CLAUDE.md", &rules.join("\n"));
    copy.put("AGENTS.md", &format!("{}\n- one more", rules.join("\n")));
    let text = context(&copy).await.text;
    assert!(text.contains("`marvin:instruction-files`"));
    assert_eq!(text.matches("- rule 11").count(), 1);
}

fn files(wd: &common::Dir) -> (String, Vec<(String, Role)>) {
    let found = resolve_instructions(wd.str(), wd.str()).expect("readable");
    let text: Vec<&str> = found.sections.iter().map(|s| s.text.as_str()).collect();
    let prefix = format!("{}/", wd.str());
    let roles = found
        .files
        .iter()
        .map(|(path, role)| (path.replacen(&prefix, "", 1), *role))
        .collect();
    (text.join("\n"), roles)
}

fn named(list: &[(&str, Role)]) -> Vec<(String, Role)> {
    list.iter().map(|(p, r)| (p.to_string(), *r)).collect()
}

#[test]
fn which_instruction_file() {
    let wd = dir();
    wd.put("AGENTS.md", "# Agents\nUse pnpm.");
    let (text, roles) = files(&wd);
    assert!(text.contains("Use pnpm."));
    assert_eq!(roles, named(&[("AGENTS.md", Role::Loaded)]));

    let both = dir();
    both.put("CLAUDE.md", "root rules");
    both.put(".claude/CLAUDE.md", "dot rules");
    both.put("CLAUDE.local.md", "personal rules");
    let text = files(&both).0;
    let at = |needle| text.find(needle).expect(needle);
    assert!(at("root rules") < at("dot rules") && at("root rules") < at("personal rules"));

    let never = dir();
    never.put("AGENTS.local.md", "local");
    never.put("AGENTS.override.md", "override");
    never.put(".agents/AGENTS.md", "dot agents");
    assert!(resolve_instruction_files(never.str(), never.str()).is_empty());
}

#[test]
fn imported_copied_and_distinct_agents_files() {
    let wd = dir();
    wd.put("CLAUDE.md", "@AGENTS.md\n\nClaude-only: use the graph.");
    wd.put("AGENTS.md", "Shared: run make check.");
    let (text, roles) = files(&wd);
    assert_eq!(text.matches("run make check").count(), 1);
    assert!(text.contains("Claude-only: use the graph.") && !text.contains("@AGENTS.md"));
    assert_eq!(
        roles,
        named(&[("CLAUDE.md", Role::Loaded), ("AGENTS.md", Role::Imported)])
    );

    let rules: Vec<String> = (0..20)
        .map(|i| format!("- rule {i}: keep behaviour {i} stable"))
        .collect();
    let distinct = dir();
    distinct.put("CLAUDE.md", &rules.join("\n"));
    let notes: Vec<String> = (0..20).map(|i| format!("- codex note {i}")).collect();
    distinct.put("AGENTS.md", &notes.join("\n"));
    let (text, roles) = files(&distinct);
    assert!(text.contains("codex note 19"));
    assert_eq!(
        roles,
        named(&[("CLAUDE.md", Role::Loaded), ("AGENTS.md", Role::Loaded)])
    );

    let copy = dir();
    copy.put("CLAUDE.md", &rules.join("\n"));
    copy.put(
        "AGENTS.md",
        &format!("{}\n- extra a\n- extra b", rules[..15].join("\n")),
    );
    let (text, roles) = files(&copy);
    assert!(!text.contains("extra a"));
    assert_eq!(
        roles,
        named(&[("CLAUDE.md", Role::Loaded), ("AGENTS.md", Role::Duplicate)])
    );
}

#[test]
fn imports_follow_code_blocks_mentions_cycles_and_depth() {
    let wd = dir();
    wd.put("CLAUDE.md", "@docs/a.md");
    wd.put("docs/a.md", "A then @b.md");
    wd.put("docs/b.md", "B text");
    assert!(files(&wd).0.contains("B text"));

    let code = dir();
    let written = "Write `@AGENTS.md` to import.\n```\n@AGENTS.md\n```";
    code.put("CLAUDE.md", written);
    code.put("AGENTS.md", "SECRET-SHARED");
    let found = resolve_instructions(code.str(), code.str()).expect("readable");
    let first = &found.sections[0].text;
    assert!(first.contains(written) && !first.contains("SECRET-SHARED"));

    let mention = dir();
    mention.put("CLAUDE.md", "Ask @robert before deploying.");
    assert!(files(&mention).0.contains("Ask @robert before deploying."));

    let cycle = dir();
    cycle.put("CLAUDE.md", "@a.md");
    cycle.put("a.md", "A @b.md");
    cycle.put("b.md", "B @a.md @c.md");
    cycle.put("c.md", "C @d.md");
    cycle.put("d.md", "D @e.md");
    cycle.put("e.md", "E-TOO-DEEP");
    let text = files(&cycle).0;
    assert!(text.contains('D') && !text.contains("E-TOO-DEEP"));
    assert_eq!(text.matches("A ").count(), 1);
}

#[test]
fn imports_never_leave_the_project() {
    let outside = dir();
    let evil = outside.put("evil.md", "OUTSIDE-TEXT");
    let wd = dir();
    let name = outside.path.file_name().expect("name").to_string_lossy();
    wd.put("CLAUDE.md", &format!("@../{name}/evil.md\n@link.md"));
    wd.link("link.md", &evil);
    let text = files(&wd).0;
    assert!(!text.contains("OUTSIDE-TEXT") && text.contains("outside the project"));
}

#[test]
fn rule_patterns() {
    let matches = |pattern: &str, rel: &str| rule_matches(&[pattern.to_string()], rel);
    for (pattern, rel, want) in [
        ("**/*.ts", "a/b/c.ts", true),
        ("**/*.ts", "c.ts", true),
        ("src/**/*", "src/a/b.go", true),
        ("src/**/*", "lib/a.go", false),
        ("*.md", "docs/deep/x.md", true),
        ("/*.md", "README.md", true),
        ("/*.md", "docs/x.md", false),
        ("src/components/*.tsx", "src/components/a.tsx", true),
        ("src/components/*.tsx", "src/components/x/a.tsx", false),
        ("src/**/*.{ts,tsx}", "src/a/b.tsx", true),
        ("src/**/*.{ts,tsx}", "src/a/b.js", false),
        ("a?.ts", "ab.ts", true),
        ("../**", "a", false),
        ("a/../b", "b", false),
        ("**", "../etc/passwd", false),
        ("**", "/etc/passwd", false),
        ("photos [2024/**", "photos [2024/a", false),
        ("a/{x}/{b,c}", "a/{x}/c", true),
        ("{{a,b}}", "{b}", true),
    ] {
        assert_eq!(matches(pattern, rel), want, "{pattern} {rel}");
    }
    let two = ["photos [2024/**".to_string(), "docs/**".to_string()];
    assert!(rule_matches(&two, "docs/a"));
    // Over the budget a pattern stays literal; many braces take one pass.
    let huge = "{a,b,c,d}".repeat(12);
    assert!(!matches(&huge, &"a".repeat(12)));
    assert!(!matches(&"{".repeat(200_000), "a"));
}

#[tokio::test]
async fn broken_rule_frontmatter_is_skipped_and_named() {
    let wd = dir();
    wd.put(".claude/rules/bad.md", "---\npaths: [a\n---\nBAD-RULE");
    wd.put(".claude/rules/sub/good.md", "---\ntitle: x\n---\nGOOD-RULE");
    wd.put(
        ".claude/rules/garbage.md",
        "---\n\0\u{1}: [\n---\nGARBAGE-RULE",
    );
    let text = context(&wd).await.text;
    assert!(text.contains("GOOD-RULE") && !text.contains("BAD-RULE"));
    assert!(text.contains("not closed") && text.contains("bad.md"));
}
