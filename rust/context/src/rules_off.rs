//! The prompt without the text of the working rules that are off (ADR-0158).
//!
//! The texts are written with every rule on. Each entry names a passage by its
//! first and last words and what stands there without the rule. With no rule
//! off the text is not touched.

/// What is left out when all of `rules` are off: from `from` to the end of
/// `to`, or `from` alone when `to` is empty.
struct Cut {
    rules: &'static [&'static str],
    from: &'static str,
    to: &'static str,
    by: &'static str,
}

const fn cut(rules: &'static [&'static str], from: &'static str, to: &'static str) -> Cut {
    swap(rules, from, to, "")
}

const fn swap(
    rules: &'static [&'static str],
    from: &'static str,
    to: &'static str,
    by: &'static str,
) -> Cut {
    Cut {
        rules,
        from,
        to,
        by,
    }
}

const GRAPH_FIRST: &str = "builtin:graphify-first";
const IMPACT: &str = "builtin:ship-impact";
const ADVISOR: &str = "builtin:advisor-on-adr";
const VERDICT: &str = "builtin:advisor-verdict";
const REVIEW: &str = "builtin:ship-review";
const UPKEEP: &str = "builtin:plan-upkeep";
const SCOPE: &str = "builtin:scope-met";
const GO: &str = "builtin:go-ahead";
const BACKLOG: &str = "builtin:backlog-care";
const PLAN: &str = "builtin:plan-first";
const DECISIONS: &str = "builtin:decisions";
const SKILLS: &str = "builtin:skill-moments";
const CODE: &str = "builtin:simple-code";
const WORDING: &str = "builtin:wording";
pub(crate) const PROJECT: &str = "builtin:project-upkeep";

/// Of the rules every turn has.
const RULES: &[Cut] = &[
    swap(&[ADVISOR], "These four rules", "", "These rules"),
    swap(&[PLAN], "These four rules", "", "These rules"),
    swap(
        &[GRAPH_FIRST],
        "1. **Graph first.**",
        "has the full reference.",
        "1. **The code graph.** When the project has one, the `mcp__marvin-graph__*` tools answer questions about its structure. When an `LSP` tool is offered, it gives the exact definition, references or type of a symbol. The `marvin:graph-tools` skill has the full reference.",
    ),
    cut(
        &[ADVISOR],
        "2. **Advisor on hard calls.**",
        "did with that.\n",
    ),
    cut(&[PLAN], "3. **A plan before", "saying so in one line.\n"),
    cut(
        &[ADVISOR],
        "\n\nThe user pays for a stronger",
        "defeats that design.",
    ),
    // How you work
    cut(&[PLAN], "1. **Understand.**", "one targeted question.\n"),
    cut(
        &[DECISIONS],
        "2. **Discover.** Graph first. Past",
        "about to touch.\n",
    ),
    cut(&[GRAPH_FIRST], "Graph first. ", ""),
    cut(&[IMPACT], "3. **Impact.**", "semantic review, or break.\n"),
    cut(&[DECISIONS], "4. **Decide.**", "wait for approval.\n"),
    cut(&[ADVISOR], "have the advisor read it cold, ", ""),
    cut(&[PLAN], "5. **Plan.**", "wait for the go-ahead.\n"),
    cut(&[PLAN], "6. **Implement.**", "get past it.\n"),
    cut(&[PLAN], "7. **Verify against", "close it, and ask.\n"),
    cut(
        &[REVIEW],
        "Run `pr-review` before",
        "the commit otherwise. ",
    ),
    cut(&[PROJECT], "Record a durable fact", "with `remember`. "),
    cut(
        &[BACKLOG],
        "When a commit completes a backlog item",
        "closes nothing. ",
    ),
    cut(
        &[PLAN],
        " If you opened or pushed to a pull request",
        "cycles per turn.",
    ),
    // Scope boundaries
    cut(
        &[UPKEEP, SCOPE],
        "### Scope boundaries",
        "continue or stop\n\n",
    ),
    cut(
        &[BACKLOG],
        " If the step you finished",
        "with the evidence.",
    ),
    cut(
        &[UPKEEP],
        "An approved plan is standing",
        "inside the plan.",
    ),
    cut(&[UPKEEP], "\n\n**Stop and hand off**", "restate it.\n\n"),
    cut(
        &[SCOPE],
        "Before handing off, reconcile",
        "at a continue boundary.\n\n",
    ),
    cut(&[UPKEEP], "bring `TodoWrite` to its true state and ", ""),
    // Questions
    cut(
        &[GO],
        " Before asking anything",
        "instruction already gave.",
    ),
    // Plans and task lists
    cut(
        &[UPKEEP],
        "- For work with three or more steps",
        "swapping it in.\n",
    ),
    swap(
        &[UPKEEP],
        "- While executing a plan",
        "never as done.\n",
        "- When you keep a `TodoWrite` list while a plan is active, tag an item of step N with `[N]`: the app ticks the step by that tag.\n",
    ),
    cut(&[UPKEEP], "- After a compaction, read", "closes nothing.\n"),
    // Writing code
    swap(
        &[CODE],
        "## Writing code",
        "Prefer editing existing files. ",
        "## Acts with consequences\n\n",
    ),
    // Subagents
    swap(
        &[ADVISOR],
        "Consult it for a new ADR",
        "single-file changes. ",
        "Consult it when the user asks for a second opinion. ",
    ),
    cut(&[VERDICT], " One consult, one answer", "overriding it."),
    // The backlog
    swap(
        &[BACKLOG],
        "Capture it the moment",
        "provisional: true`",
        "Add to it with `backlog_add`",
    ),
    cut(&[BACKLOG], "Never park a consequence", "keep or dismiss. "),
    // Skills
    swap(
        &[SKILLS],
        "A skill's procedure beats",
        "doing the work yourself:",
        "The `Skill` tool loads a skill:",
    ),
    cut(
        &[SKILLS],
        "- A failing test, a broken build",
        "look for the cause.\n",
    ),
    cut(&[SKILLS], "- Implementing a feature", "write the code.\n"),
    cut(&[REVIEW], "- `pr-review` — before", "at `git commit`.\n"),
    cut(&[SKILLS], "- `frontend-design`", "latitude.\n"),
    cut(&[DECISIONS], "`marvin:adr` (when", "template), "),
    cut(&[PROJECT], "`marvin:skill-audit` and", "in your context), "),
    cut(&[PLAN], "`marvin:greenfield` (", "repository), "),
    cut(&[WORDING], "\n\n## Responding", "slow is launched."),
];

/// Of the block about the project's graph.
const GRAPH: &[Cut] = &[swap(
    &[GRAPH_FIRST],
    "**Ask the graph BEFORE",
    "Its MCP tools:",
    "Its MCP tools:",
)];

/// MARVIN's own skills that belong to a rule.
const OWN_SKILLS: [(&str, &str); 4] = [
    ("adr", DECISIONS),
    ("greenfield", PLAN),
    ("skill-audit", PROJECT),
    ("workflow-audit", PROJECT),
];

pub(crate) fn is_off(off: &[String], rule: &str) -> bool {
    off.iter().any(|id| id == rule)
}

fn span(text: &str, cut: &Cut) -> Option<(usize, usize)> {
    let start = text.find(cut.from)?;
    let after = start + cut.from.len();
    let end = after + text.get(after..)?.find(cut.to)? + cut.to.len();
    Some((start, end))
}

fn without(text: &str, cuts: &[Cut], off: &[String]) -> String {
    let mut out = text.to_string();
    for cut in cuts {
        // A passage can already be gone with a larger one.
        if cut.rules.iter().all(|r| is_off(off, r))
            && let Some((start, end)) = span(&out, cut)
        {
            out.replace_range(start..end, cut.by);
        }
    }
    out
}

/// The lists count on when a point of theirs went out.
fn numbered_again(text: &str) -> String {
    let mut at = 0;
    let lines = text.split('\n').map(|line| {
        if line.starts_with('#') {
            at = 0;
        }
        match line.split_once(". **") {
            Some((n, rest)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                at += 1;
                format!("{at}. **{rest}")
            }
            _ => line.to_string(),
        }
    });
    lines.collect::<Vec<_>>().join("\n")
}

pub(crate) fn rules(text: &str, off: &[String]) -> String {
    if off.is_empty() {
        return text.to_string();
    }
    numbered_again(&without(text, RULES, off))
}

pub(crate) fn graph(text: &str, off: &[String]) -> String {
    without(text, GRAPH, off)
}

/// The skills of MARVIN's own that go out with their rule.
pub(crate) fn own_skills(off: &[String]) -> Vec<&'static str> {
    OWN_SKILLS
        .into_iter()
        .filter(|(_, rule)| is_off(off, rule))
        .map(|(name, _)| name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texts;

    #[test]
    fn every_passage_is_there_once() {
        let all = format!("{}{}", texts::GROUND_TRUTH, texts::CORE_BEHAVIOR);
        for (text, cuts) in [(all.as_str(), RULES), (texts::GRAPH, GRAPH)] {
            for cut in cuts {
                assert_eq!(text.matches(cut.from).count(), 1, "{}", cut.from);
                assert!(span(text, cut).is_some(), "{} … {}", cut.from, cut.to);
                assert!(cut.rules.iter().all(|r| {
                    marvin_practice::sets::WORKING_RULES
                        .iter()
                        .any(|w| w.id == *r)
                }));
            }
        }
    }

    /// Advice is a level of the rules that have words here, and of no other:
    /// without them it would do nothing.
    #[test]
    fn advice_has_words() {
        for w in marvin_practice::sets::WORKING_RULES {
            let cuts = RULES.iter().chain(GRAPH);
            let words = cuts.flat_map(|c| c.rules).any(|r| *r == w.id);
            let advice = marvin_practice::sets::levels(w.id).contains(&"prompt");
            assert_eq!(words, advice, "{}", w.id);
        }
    }

    #[test]
    fn with_every_rule_on_nothing_moves() {
        assert_eq!(rules(texts::CORE_BEHAVIOR, &[]), texts::CORE_BEHAVIOR);
        let other = ["builtin:command-retry".to_string()];
        assert_eq!(rules(texts::CORE_BEHAVIOR, &other), texts::CORE_BEHAVIOR);
        assert_eq!(rules(texts::GROUND_TRUTH, &other), texts::GROUND_TRUTH);
        assert_eq!(graph(texts::GRAPH, &other), texts::GRAPH);
    }

    /// One rule off alone leaves whole sentences and a list that counts.
    #[test]
    fn a_rule_alone_leaves_a_readable_text() {
        for w in marvin_practice::sets::WORKING_RULES {
            let off = [w.id.to_string()];
            for text in [texts::GROUND_TRUTH, texts::CORE_BEHAVIOR] {
                let out = rules(text, &off);
                assert!(!out.contains("  "), "{}: a double space", w.id);
                assert!(!out.contains("\n\n\n"), "{}: a hole", w.id);
                let mut expected = 0;
                for line in out.lines() {
                    if line.starts_with('#') {
                        expected = 0;
                    }
                    let Some((n, _)) = line.split_once(". **") else {
                        continue;
                    };
                    if let Ok(n) = n.parse::<u32>() {
                        expected += 1;
                        assert_eq!(n, expected, "{}: {line}", w.id);
                    }
                }
            }
        }
    }
}
