//! Import circles that a changed file is in, from the graph in memory.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use crate::callers::rel;
use crate::doc::{Link, Node};

/// Longer circles say little about one change.
const LONGEST: usize = 5;

/// The shortest circle through each changed file, each circle once. Imports
/// that run later or only carry types make none.
pub fn through(
    nodes: &[Node],
    links: &[Link],
    root: &str,
    changed: &HashSet<&str>,
) -> Vec<Vec<String>> {
    let imports = |l: &&Link| {
        matches!(l.relation.as_deref(), Some("imports_from" | "re_exports"))
            && (!l.no_cycle || l.reverse_import)
    };
    if !links.iter().any(|l| imports(&l)) {
        return Vec::new();
    }
    let file_of: HashMap<&str, &str> = nodes
        .iter()
        .filter_map(|n| Some((n.id.as_deref()?, n.file()?)))
        .collect();
    let mut next: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for link in links.iter().filter(imports) {
        let end = |id: &Option<std::sync::Arc<str>>| {
            id.as_deref().and_then(|id| file_of.get(id)).copied()
        };
        let Some(from) = link.source_file.as_deref().filter(|f| !f.is_empty()) else {
            continue;
        };
        // The stored ends have no direction: the statement stands in `from`.
        let (source, target) = (end(&link.source), end(&link.target));
        let to = if source == Some(from) { target } else { source };
        let Some(to) = to.filter(|to| *to != from) else {
            continue;
        };
        if !link.no_cycle {
            next.entry(from).or_default().insert(to);
        }
        if link.reverse_import {
            next.entry(to).or_default().insert(from);
        }
    }
    let mut found: BTreeSet<(usize, Vec<String>)> = BTreeSet::new();
    for start in next
        .keys()
        .filter(|f| changed.contains(rel(root, f).as_str()))
    {
        if let Some(mut circle) = shortest(&next, start) {
            let first = (0..circle.len()).min_by_key(|i| circle[*i]).unwrap_or(0);
            circle.rotate_left(first);
            let circle: Vec<String> = circle.iter().map(|f| rel(root, f)).collect();
            found.insert((circle.len(), circle));
        }
    }
    found.into_iter().map(|(_, circle)| circle).collect()
}

fn shortest<'a>(
    next: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    start: &'a str,
) -> Option<Vec<&'a str>> {
    let mut before: HashMap<&str, &str> = HashMap::new();
    let mut open = VecDeque::from([(start, 1)]);
    while let Some((file, length)) = open.pop_front() {
        for to in next.get(file).into_iter().flatten() {
            if *to == start {
                let mut circle = vec![file];
                let mut at = file;
                while let Some(from) = before.get(at) {
                    circle.push(*from);
                    at = *from;
                }
                circle.reverse();
                return Some(circle);
            }
            if length < LONGEST && !before.contains_key(to) {
                before.insert(*to, file);
                open.push_back((*to, length + 1));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_circles_with_a_changed_file_and_each_once() {
        let node = |f: &str| json!({"id": f, "label": f, "source_file": f});
        let link = |a: &str, b: &str| json!({"source": a, "target": b, "relation": "imports_from", "source_file": a});
        let mut late = link("e", "a");
        late["deferred"] = json!(true);
        let mut types = link("f", "a");
        types["type_only"] = json!(true);
        let mut both = link("g", "h");
        both["reverse_import"] = json!(true);
        // The ends are stored the other way round.
        let turned =
            json!({"source": "a", "target": "c", "relation": "re_exports", "source_file": "c"});
        let graph = json!({
            "nodes": (["a", "b", "c", "d", "e", "f", "g", "h"].map(node)),
            "links": [link("a", "b"), link("b", "c"), turned, link("c", "d"), link("d", "c"),
                link("a", "e"), late, link("a", "f"), types, both],
        });
        let doc = crate::doc::parse(&graph.to_string()).expect("a graph");
        let of = |changed: &[&str]| -> Vec<String> {
            let changed: HashSet<&str> = changed.iter().copied().collect();
            let found = through(&doc.nodes, &doc.links, "/p", &changed);
            found.iter().map(|c| c.join(">")).collect()
        };
        assert_eq!(of(&["a", "b"]), ["a>b>c"]);
        assert_eq!(of(&["d", "b"]), ["c>d", "a>b>c"]);
        assert_eq!(of(&["h"]), ["g>h"]);
        assert!(of(&["e", "f", "none"]).is_empty());
    }
}
