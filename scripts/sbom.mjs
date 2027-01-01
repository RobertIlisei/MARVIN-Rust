#!/usr/bin/env node
// sbom.mjs — SPDX 2.3 list of what ships in MARVIN.app, attached to each release.
//
//   node scripts/sbom.mjs --version 1.2.3 --swift <Package.resolved> \
//     --bundle <MARVIN.app/Contents/Resources> --out <file.spdx.json>
//
// npm: the production dependency closure of the sidecar in pnpm-lock.yaml for
// macOS arm64 (Next compiles much of it into its chunks, so the bundle's
// node_modules alone would under-report), plus anything else found there.
// Swift: the Package.resolved the build wrote, and the vendored grammars.
// Node: the pin in fetch-node.sh. No dependencies of its own; any input it
// cannot read is an error, and nothing is written.

import { randomUUID } from "node:crypto";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { parseArgs } from "node:util";

const { values: args } = parseArgs({
  options: {
    root: { type: "string", default: new URL("..", import.meta.url).pathname },
    version: { type: "string" },
    swift: { type: "string" },
    bundle: { type: "string" },
    out: { type: "string" },
  },
});
for (const k of ["version", "swift", "bundle", "out"]) if (!args[k]) throw new Error(`sbom: --${k} is required`);
const read = (p) => readFileSync(join(args.root, p), "utf-8");

// The lockfile is nested "key:" / "key: value" lines; lists are not needed.
function parseLock(text) {
  const top = {};
  const stack = [{ indent: -1, node: top }];
  for (const line of text.split("\n")) {
    const m = /^( *)(?:'((?:[^']|'')*)'|([^\s#-][^:]*(?::(?! |$)[^:]*)*)):(?: (.*))?$/.exec(line);
    if (!m) continue;
    const indent = m[1].length;
    const key = m[2] ?? m[3];
    while (stack.at(-1).indent >= indent) stack.pop();
    if (m[4] === undefined) {
      stack.push({ indent, node: (stack.at(-1).node[key] = {}) });
    } else {
      stack.at(-1).node[key] = m[4] === "{}" ? {} : m[4].replace(/^'(.*)'$/, "$1");
    }
  }
  return top;
}

const fits = (list, want) => {
  if (!list) return true;
  const items = list.replace(/[[\]' ]/g, "").split(",");
  if (items.includes(`!${want}`)) return false;
  return items.every((i) => i.startsWith("!")) || items.includes(want);
};

/** "name@version(peers)" or a store directory's "name@version_peers". */
const split = (key) => {
  const at = key.indexOf("@", 1);
  return { name: key.slice(0, at), version: key.slice(at + 1).split(/[(_]/)[0] };
};

function npmPackages() {
  const lock = parseLock(read("pnpm-lock.yaml"));
  const found = new Map();
  const seen = new Set();
  const add = (name, version) => {
    const id = `${name}@${version}`;
    const sha = /^sha512-(.+)$/.exec(lock.packages[id]?.resolution?.match(/integrity: ([^,}]+)/)?.[1] ?? "")?.[1];
    found.set(id, {
      name,
      versionInfo: version,
      downloadLocation: `https://registry.npmjs.org/${name}/-/${name.split("/").pop()}-${version}.tgz`,
      purl: `pkg:npm/${name.replace("@", "%40")}@${version}`,
      ...(sha && { checksums: [{ algorithm: "SHA512", checksumValue: Buffer.from(sha, "base64").toString("hex") }] }),
    });
  };
  const visit = (deps, from) => {
    for (const [dep, value] of Object.entries(deps ?? {})) {
      const ref = typeof value === "string" ? value : value.version;
      if (ref.startsWith("link:")) {
        importer(join(from, ref.slice("link:".length)));
        continue;
      }
      // An aliased dependency is written as "realname@version".
      const key = lock.snapshots[ref] ? ref : `${dep}@${ref}`;
      if (!lock.snapshots[key]) throw new Error(`sbom: ${key} is not in pnpm-lock.yaml`);
      if (seen.has(key)) continue;
      seen.add(key);
      const { name, version } = split(key);
      const meta = lock.packages[`${name}@${version}`];
      if (!meta) throw new Error(`sbom: ${name}@${version} is not in pnpm-lock.yaml`);
      if (!fits(meta.os, "darwin") || !fits(meta.cpu, "arm64")) continue;
      add(name, version);
      visit(lock.snapshots[key].dependencies, from);
      visit(lock.snapshots[key].optionalDependencies, from);
    }
  };
  const importer = (path) => {
    const entry = lock.importers[path];
    if (!entry) throw new Error(`sbom: no importer ${path} in pnpm-lock.yaml`);
    if (seen.has(path)) return;
    seen.add(path);
    visit(entry.dependencies, path);
    visit(entry.optionalDependencies, path);
  };
  importer("sidecar");

  for (const dir of readdirSync(join(args.bundle, "sidecar/node_modules/.pnpm"))) {
    if (dir.indexOf("@", 1) < 0) continue;
    const { name, version } = split(dir);
    const real = name.replaceAll("+", "/");
    if (!found.has(`${real}@${version}`)) add(real, version);
  }
  return [...found.keys()].sort().map((k) => found.get(k));
}

function swiftPackages() {
  const { pins } = JSON.parse(readFileSync(args.swift, "utf-8"));
  if (!pins?.length) throw new Error("sbom: no pins in Package.resolved");
  return pins.map(({ identity, location, state }) => ({
    name: identity,
    versionInfo: state.version ?? state.revision,
    downloadLocation: `git+${location}@${state.revision}`,
    purl: `pkg:swift/${location.replace(/^https:\/\/|\.git$/g, "")}@${state.version ?? state.revision}`,
  }));
}

function vendoredPackages() {
  return readdirSync(join(args.root, "macos/Vendored")).filter((d) => !d.startsWith(".")).map((name) => {
    const source = read(`macos/Vendored/${name}/SOURCE.md`);
    const url = /^Upstream:\s+(\S+)/m.exec(source)?.[1];
    const ref = /^(?:Commit|Tag):\s+(\S+)/m.exec(source)?.[1];
    if (!url || !ref) throw new Error(`sbom: ${name}/SOURCE.md names no upstream and commit`);
    return { name, versionInfo: ref, downloadLocation: `git+${url}@${ref}` };
  });
}

function nodeRuntime() {
  const script = read("scripts/fetch-node.sh");
  const version = /^NODE_VERSION="([\d.]+)"/m.exec(script)?.[1];
  const sha = /arm64\)[\s\S]*?SHA256="([0-9a-f]+)"/.exec(script)?.[1];
  if (!version || !sha) throw new Error("sbom: no Node pin in scripts/fetch-node.sh");
  return {
    name: "node",
    versionInfo: version,
    downloadLocation: `https://nodejs.org/dist/v${version}/node-v${version}-darwin-arm64.tar.gz`,
    purl: `pkg:generic/node@${version}`,
    checksums: [{ algorithm: "SHA256", checksumValue: sha }],
  };
}

const app = { name: "MARVIN", versionInfo: args.version, downloadLocation: "https://github.com/RobertIlisei/MARVIN-Rust" };
const packages = [app, nodeRuntime(), ...swiftPackages(), ...vendoredPackages(), ...npmPackages()].map(({ purl, ...p }, i) => ({
  SPDXID: `SPDXRef-${i}-${p.name.replace(/[^A-Za-z0-9.-]+/g, "-")}`,
  ...p,
  filesAnalyzed: false,
  ...(purl && { externalRefs: [{ referenceCategory: "PACKAGE-MANAGER", referenceType: "purl", referenceLocator: purl }] }),
}));
const root = packages[0].SPDXID;

writeFileSync(
  args.out,
  `${JSON.stringify(
    {
      spdxVersion: "SPDX-2.3",
      dataLicense: "CC0-1.0",
      SPDXID: "SPDXRef-DOCUMENT",
      name: `MARVIN-${args.version}-arm64`,
      documentNamespace: `${app.downloadLocation}/sbom/${args.version}/${randomUUID()}`,
      creationInfo: { created: new Date().toISOString().replace(/\.\d+Z$/, "Z"), creators: ["Tool: scripts/sbom.mjs"] },
      packages,
      relationships: [
        { spdxElementId: "SPDXRef-DOCUMENT", relationshipType: "DESCRIBES", relatedSpdxElement: root },
        ...packages.slice(1).map((p) => ({ spdxElementId: root, relationshipType: "CONTAINS", relatedSpdxElement: p.SPDXID })),
      ],
    },
    null,
    2,
  )}\n`,
);
console.log(`sbom: ${packages.length - 1} packages → ${args.out}`);
