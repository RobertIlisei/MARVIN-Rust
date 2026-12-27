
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
    callee = byid.get(s if reversed_ else t)
    if not callee:
        continue
    cl = callee.get("label")
    if sym(cl if isinstance(cl, str) else callee["id"]) not in names:
        continue
    out_links.append({"source": s, "target": t, "relation": "calls", "source_file": site,
                      "source_location": l.get("source_location", "")})
    for i in (s, t):
        if i in byid:
            keep.setdefault(i, byid[i])
fields = ("id", "label", "source_file", "file_type", "community", "community_name")
slim = [{k: n[k] for k in fields if k in n} for n in keep.values()]
json.dump({"nodes": slim, "links": out_links, "god_ids": god_ids,
           "total_nodes": len(nodes)}, open(out_path, "w"))
