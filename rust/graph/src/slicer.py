
import json, os, sys
graph_path, root, files_path, out_path = sys.argv[1:5]
changed = set(json.load(open(files_path)))
g = json.load(open(graph_path))
nodes = g.get("nodes") or []
links = g.get("links") or g.get("edges") or []
def rel(p):
    return os.path.relpath(p, root) if os.path.isabs(p) else p
def sym(label):
    s = label.strip()
    return s[:-2].strip() if s.endswith("()") else s
byid = {n["id"]: n for n in nodes if isinstance(n.get("id"), str)}
keep = {}
names = set()
for n in nodes:
    sf = n.get("source_file")
    if isinstance(n.get("id"), str) and isinstance(sf, str) and sf and rel(sf) in changed:
        keep[n["id"]] = n
        label = n.get("label")
        if (n.get("file_type") or "code") == "code" and isinstance(label, str) and label != os.path.basename(sf):
            names.add(sym(label).rsplit(".", 1)[-1])
degree = {}
for l in links:
    for end in (l.get("source"), l.get("target")):
        if isinstance(end, str):
            degree[end] = degree.get(end, 0) + 1
god_ids = [i for i, _ in sorted(degree.items(), key=lambda kv: -kv[1])[:10]]
out_links = []
for l in links:
    if l.get("relation") != "calls":
        continue
    site = l.get("source_file")
    s, t = l.get("source"), l.get("target")
    if not isinstance(site, str) or not site or not isinstance(s, str) or not isinstance(t, str):
        continue
    sn, tn = byid.get(s), byid.get(t)
    reversed_ = (sn or {}).get("source_file") != site and (tn or {}).get("source_file") == site
    def wanted(callee):
        cl = (callee or {}).get("label")
        return bool(callee) and sym(cl if isinstance(cl, str) else callee["id"]).rsplit(".", 1)[-1].lstrip(".") in names
    # Two that call each other share one link: either may be the changed one.
    back = l.get("reverse_call")
    if not wanted(byid.get(s if reversed_ else t)) and not (back and wanted(byid.get(t if reversed_ else s))):
        continue
    out_links.append({k: l[k] for k in ("source", "target", "relation", "confidence", "source_file",
                                        "source_location", "also_seen", "reverse_call") if k in l})
    for i in (s, t):
        if i in byid:
            keep.setdefault(i, byid[i])
for l in links:
    if l.get("relation") == "method" and l.get("target") in keep and l.get("source") in byid:
        keep.setdefault(l["source"], byid[l["source"]])
        out_links.append({"source": l["source"], "target": l["target"], "relation": "method"})
# How many definitions share a changed name: more than one, and text proves nothing.
defined = {}
for n in nodes:
    sf, label = n.get("source_file"), n.get("label")
    if isinstance(sf, str) and sf and isinstance(label, str) and (n.get("file_type") or "code") == "code" and label != os.path.basename(sf):
        name = sym(label).rsplit(".", 1)[-1]
        if name in names:
            defined[name] = defined.get(name, 0) + 1
fields = ("id", "label", "source_file", "source_location", "file_type", "community", "community_name")
slim = [{k: n[k] for k in fields if k in n} for n in keep.values()]
json.dump({"nodes": slim, "links": out_links, "god_ids": god_ids, "defined": defined,
           "total_nodes": len(nodes)}, open(out_path, "w"))
