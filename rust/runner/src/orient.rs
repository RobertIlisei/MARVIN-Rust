//! `graph-orientation.ts`: the turn's first graph call, run by the runtime.

use marvin_graph::SearchHit;

const STOPWORDS: &str = "the a an and or but of to in on at for with from by as is are was were be \
    been being it its this that these those i you we they he she me my your our their can could \
    should would will shall may might must do does did done have has had not no yes please now then \
    than so if when where which who whom what why how also just only into onto about over under \
    again more most some any all each every both few many much very too here there again let lets us \
    make made need needs want wants like new old same other another via per using use used continue \
    proceed go ok okay fix add remove update change check look see run show tell give get set put \
    try still yet";

/// The words to search for, or nothing when the message is not a task.
pub fn query(message: &str) -> Option<String> {
    let text = marvin_base::js::trim(message);
    if text.is_empty() || text.starts_with('/') || text.starts_with('[') {
        return None;
    }
    let drop = regex::Regex::new(r"`[^`]*`|https?://\S+|@\S+").ok()?;
    let split = regex::Regex::new(r"[^A-Za-z0-9_./-]+").ok()?;
    let text = drop.replace_all(text, " ");
    let words: Vec<&str> = split
        .split(&text)
        .map(|w| w.trim_matches(['.', '/', '-']))
        .filter(|w| {
            w.len() >= 3
                && !STOPWORDS
                    .split_whitespace()
                    .any(|s| s == w.to_ascii_lowercase())
                && !w.bytes().all(|b| b.is_ascii_digit())
        })
        .collect();
    if words.len() < 2 {
        return None;
    }
    let mut terms: Vec<String> = Vec::new();
    for word in words {
        let word = word.to_ascii_lowercase();
        if !terms.contains(&word) && terms.len() < 12 {
            terms.push(word);
        }
    }
    Some(terms.join(" "))
}

/// The reminder, or nothing when there is nothing to say.
pub fn format(query: &str, hits: &[SearchHit]) -> Option<String> {
    let lines: Vec<String> = hits
        .iter()
        .take(8)
        .map(|h| {
            let place = h
                .source_file
                .as_deref()
                .filter(|f| !f.is_empty())
                .map_or_else(String::new, |f| format!(" — `{f}`"));
            let edges = if h.degree == 1 { "edge" } else { "edges" };
            format!("- **{}**{place} ({} {edges})", h.label, h.degree)
        })
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "Graph orientation (run by the runtime before this turn; it counts as your first graph call). \
             `graph_search` for `{query}` — the best matches:\n{}\n\
             Start from these. `graph_affected` on a symbol before you change it; `graph_search` with a narrower \
             query if none of these is the thing. The graph tools are loaded — call them directly, no ToolSearch.",
            lines.join("\n")
        )
    })
}
