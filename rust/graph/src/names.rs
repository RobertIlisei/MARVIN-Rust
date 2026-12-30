//! Graph tools that are no longer offered, and what answers in their place. A
//! resumed session, an old transcript and a rule of the user's may name them.

/// A tool from before.
pub struct Former {
    pub name: &'static str,
    /// The tool and the argument that give its answer now; nothing when no
    /// tool does.
    pub now: Option<Now>,
}

pub struct Now {
    pub tool: &'static str,
    pub key: &'static str,
    /// Nothing: whatever the call names.
    pub value: Option<&'static str>,
}

const fn now(
    name: &'static str,
    tool: &'static str,
    key: &'static str,
    value: Option<&'static str>,
) -> Former {
    Former {
        name,
        now: Some(Now { tool, key, value }),
    }
}

const fn gone(name: &'static str) -> Former {
    Former { name, now: None }
}

pub static FORMER: [Former; 10] = [
    now("graph_neighbors", "graph_lookup", "kind", Some("neighbors")),
    now("graph_explain", "graph_lookup", "kind", Some("neighbors")),
    now("graph_community", "graph_summary", "community", None),
    now("graph_god_nodes", "graph_summary", "show", Some("hubs")),
    now("graph_cycles", "graph_summary", "show", Some("cycles")),
    now(
        "graph_diagnose",
        "graph_summary",
        "show",
        Some("duplicates"),
    ),
    gone("graph_save_result"),
    gone("graph_reflect"),
    gone("graph_benchmark"),
    gone("graph_export_callflow"),
];

/// The names a call of `tool` with `args` had before.
pub fn before<'a>(
    tool: &'a str,
    args: &'a serde_json::Value,
) -> impl Iterator<Item = &'static str> + 'a {
    FORMER.iter().filter_map(move |f| {
        let now = f.now.as_ref()?;
        let held = args.get(now.key)?;
        let same = match now.value {
            Some(value) => held.as_str() == Some(value),
            None => !held.is_null(),
        };
        (now.tool == tool && same).then_some(f.name)
    })
}

/// What a text that names such a tool needs beside it, or nothing.
pub fn explained(text: &str) -> Option<String> {
    let named = |name: &str| {
        text.match_indices(name).any(|(at, _)| {
            !text[at + name.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_')
        })
    };
    let said: Vec<String> = FORMER
        .iter()
        .filter(|f| named(f.name))
        .map(|f| match &f.now {
            Some(Now {
                tool,
                key,
                value: Some(value),
            }) => format!("`{}` is now `{tool}` with `{key}: \"{value}\"`.", f.name),
            Some(Now { tool, key, .. }) => {
                format!("`{}` is now `{tool}` with `{key}`.", f.name)
            }
            None => format!("`{}` is gone: leave that step out.", f.name),
        })
        .collect();
    (!said.is_empty()).then(|| said.join(" "))
}
