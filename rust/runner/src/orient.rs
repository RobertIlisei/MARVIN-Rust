//! The turn's first graph call, made by the engine.

use marvin_graph::SearchHit;

/// What the message asks for, or nothing when it is not a task.
pub fn query(message: &str) -> Option<String> {
    let text = marvin_base::js::trim(message);
    if text.is_empty() || text.starts_with('/') || text.starts_with('[') {
        return None;
    }
    let asked = marvin_graph::search::asked(text);
    if asked.names.is_empty() && asked.words.len() < 2 {
        return None;
    }
    let mut terms = asked.names;
    for word in asked.words {
        if !terms.contains(&word) {
            terms.push(word);
        }
    }
    terms.truncate(12);
    Some(terms.join(" "))
}

/// Which working rules the reminder may speak for.
#[derive(Debug, Clone, Copy)]
pub struct Habits {
    pub graph_first: bool,
    pub reach_first: bool,
}

/// The reminder, or nothing when there is nothing to say.
pub fn format(query: &str, hits: &[SearchHit], habits: &Habits) -> Option<String> {
    let lines: Vec<String> = hits
        .iter()
        .take(8)
        .map(|h| {
            let place = h.place().map_or_else(String::new, |p| format!(" — `{p}`"));
            let edges = if h.degree == 1 { "edge" } else { "edges" };
            format!("- **{}**{place} ({} {edges})", h.label, h.degree)
        })
        .collect();
    let first = if habits.graph_first {
        "; it counts as your first graph call"
    } else {
        ""
    };
    let reach = if habits.reach_first {
        "`graph_affected` on a symbol before you change it. "
    } else {
        ""
    };
    (!lines.is_empty()).then(|| {
        format!(
            "Graph orientation (run by the runtime before this turn{first}). \
             `graph_search` for `{query}` — the best matches:\n{}\n\
             They are matches by name, not by meaning: check that one of them is the thing, and search again with \
             other words if none is. {reach}The graph tools are loaded — call them directly, no ToolSearch.",
            lines.join("\n")
        )
    })
}
