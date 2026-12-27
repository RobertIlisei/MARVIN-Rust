// The TypeScript side of the unit run: one request per input line, one answer
// per output line.
// SIDE=<repo>/sidecar node --import ../../notes/difftest/loader.mjs original.mjs
import { createInterface } from "node:readline";
import { promises as fsp, cpSync } from "node:fs";
import path from "node:path";

const root = `${process.env.SIDE}/packages/runtime/src/`;
const load = (name) => import(`${root}${name}.ts`);
const [front, index, enable, allow, plugins, market, slash, profiles, brief, hc, telemetry, auth, authConfig, models, roles, efforts, installer, provenance] = await Promise.all(
  ["skill-frontmatter", "skills-index", "skill-enablement", "skills-allowlist", "plugin-loader", "plugin-installer", "slash-commands", "skill-profiles", "skill-brief", "honeycomb-config", "honeycomb-telemetry", "auth", "auth-config", "models", "role-models", "role-efforts", "skill-installer", "install-provenance"].map(load),
);

const answers = process.stdout.write.bind(process.stdout);
process.stdout.write = () => true; // telemetry lines are not answers
console.log = console.warn = console.info = console.error = () => {};

// Every request the code makes is answered from the table of the current
// operation; anything else fails as a refused connection would.
let stubs = {};
globalThis.fetch = async (url) => {
  const hit = Object.entries(stubs).find(([part]) => String(url).includes(part));
  if (!hit || hit[1] === null) throw new TypeError("fetch failed");
  const [status, body] = hit[1];
  return { ok: status >= 200 && status < 300, status, json: async () => {
    try {
      return JSON.parse(body);
    } catch {
      throw new Error("the answer is not JSON"); // V8 words its own reason
    }
  }, text: async () => body };
};

const baseEnv = { ...process.env };
function setEnv(extra) {
  for (const k of Object.keys(process.env)) delete process.env[k];
  Object.assign(process.env, baseEnv, extra ?? {});
}

const attempt = async (fn) => {
  try {
    const value = await fn();
    return { ok: value === undefined ? null : value };
  } catch {
    return { thrown: true };
  }
};

const ops = {
  parse: (q) => q.texts.map((t) => front.parseSkillFrontmatter(t)),
  async index(q) {
    const full = await attempt(() => {
      const i = index.buildSkillsIndex(q.wd);
      return { ...i, detectedAt: "<TS>" };
    });
    const active = await attempt(() => {
      const a = enable.computeActiveSkills(q.wd);
      return { active: a.active, explicit: a.explicit };
    });
    return {
      full,
      active,
      block: await attempt(() => enable.formatActiveSkillsBlock(q.wd)),
      overrides: await attempt(() => allow.skillOverridesFor(q.wd) ?? null),
      enabled: enable.readEnabledSkills(q.wd),
      catalog: await attempt(() => slash.buildFilesystemCatalog(q.wd)),
    };
  },
  async plugins(q) {
    return {
      installed: await attempt(() => plugins.listInstalledPlugins(q.wd)),
      catalog: await attempt(() => market.listMarketplaceCatalog()),
      chosen: plugins.readEnabledPlugins(q.wd),
      off: await attempt(() => plugins.userPluginsOff()),
    };
  },
  load: (q) =>
    attempt(async () => {
      const l = await plugins.loadEnabledPlugins(q.wd);
      return { plugins: l.plugins.map((p) => p.path), mcp: l.mcpServers, loaded: l.loaded, skipped: l.skipped.map((s) => s.name) };
    }),
  commands(q) {
    const captured = slash.normaliseCommands(q.raw);
    const all = slash.mergeCatalogs(captured, slash.normaliseCommands(q.files));
    return { captured, all, hits: q.queries.map((x) => slash.filterCommands(all, x, q.limit)), expand: q.queries.map((x) => slash.expandNativeCommand(x)) };
  },
  async profiles(q) {
    const config = profiles.readProjectSkillProfiles(q.wd);
    const run = new Set(q.run);
    const items = profiles.evaluateProfiles({ config, stage: q.stage, files: q.files, evidence: { run, runAt: q.runAt, editedAt: q.editedAt } });
    const rows = items.map((i) => ({ skill: i.skill, profile: i.profile, files: i.files, state: i.state, ...(i.stale ? { stale: i.stale } : {}) }));
    const first = q.files.map((f) => profiles.evaluateProfileFirst(config, f, run).map((i) => [i.skill, i.profile, i.state]));
    return {
      config,
      rows,
      first,
      described: items.map((i) => profiles.describeProfileItem(i)),
      start: brief.readProjectFirstSkills(q.wd),
      strict: brief.readProjectSkillsStrict(q.wd),
    };
  },
  async honeycomb(q) {
    setEnv(q.env);
    const masked = (r) => (r ? { source: r.source, path: r.path, config: { ...r.config, apiKey: hc.redactApiKey(r.config.apiKey) } } : null);
    const out = {
      read: await attempt(() => masked(hc.readHoneycombConfig(q.wd))),
      status: await attempt(() => hc.honeycombConfigStatus(q.wd)),
      telemetry: await attempt(() => telemetry.computeHoneycombTelemetryEnv(q.wd, { ...process.env })),
    };
    if (q.write) out.write = await attempt(() => hc.writeHoneycombConfig({ workDir: q.wd, ...q.write }));
    if (q.remove) out.removed = await attempt(() => hc.deleteHoneycombConfig(q.wd));
    stubs = q.stubs ?? {};
    if (q.probe) out.probe = await attempt(() => hc.probeHoneycombKey(q.probe));
    setEnv();
    return out;
  },
  async auth(q) {
    setEnv(q.env);
    const out = {
      auth: await attempt(() => auth.getAnthropicAuth()),
      status: await attempt(() => authConfig.authConfigStatus()),
      child: await attempt(() => {
        const env = auth.buildSubprocessEnv(q.overlay);
        const names = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS", "CLAUDE_CODE_OAUTH_TOKEN", ...Object.keys(q.overlay)];
        return Object.fromEntries(names.sort().map((n) => [n, env[n] === undefined ? null : env[n].replace(/X-Marvin-Proxy: \S+/, "X-Marvin-Proxy: <P>")]));
      }),
    };
    setEnv();
    return out;
  },
  async models(q) {
    setEnv(q.env);
    stubs = q.stubs;
    models.__clearModelCacheForTests();
    const list = await models.listModels();
    const out = { list: { ...list, fetchedAt: "<TS>" } };
    out.default = await attempt(() => models.resolveDefaultModel());
    out.live = await attempt(() => models.defaultModelIsLive());
    out.ids = q.ids.map((id) => models.isBareAnthropicId(id));
    out.ensure = await attempt(() => q.ids.map((id) => models.ensureProviderModelId(id, list.models)));
    // A window sent as text is used as a number downstream.
    out.window = await attempt(() => Promise.all(q.ids.map(async (id) => Number(await models.contextWindowFor(id)))));
    out.cost = await attempt(() => Promise.all(q.ids.map((id) => models.calculateEstimatedCost(id, q.usage))));
    out.latest = await attempt(() => Promise.all(["opus", "sonnet", "haiku", "other"].map((t) => models.latestForTier(t))));
    out.fallback = await attempt(() => ["opus", "sonnet", "haiku", "other"].map((t) => models.fallbackNewestOfTier(t)));
    out.roles = await attempt(() => roles.describeRoleModels());
    out.efforts = await attempt(() => efforts.readRoleEfforts());
    setEnv();
    return out;
  },
  url: (q) => q.raws.map((raw) => [installer.parseGitUrl(raw), market.deriveMarketName(raw)]),
  discover: (q) =>
    attempt(() => ({
      skills: installer.discoverSkills(q.dir),
      market: installer.readMarketplace(q.dir),
    })),
  hash: (q) => attempt(() => provenance.hashTree(q.dir)),
  copy: (q) =>
    attempt(async () => {
      if (q.filtered) await fsp.cp(q.src, q.dest, { recursive: true, filter: (s) => !["hooks", ".git"].includes(path.basename(s)) });
      else cpSync(q.src, q.dest, { recursive: true, verbatimSymlinks: true });
      return true;
    }),
};

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });
for await (const line of lines) {
  const q = JSON.parse(line);
  let reply;
  try {
    reply = { value: await ops[q.op](q) };
  } catch (e) {
    reply = { crash: String(e?.stack ?? e) };
  }
  answers(JSON.stringify(reply) + "\n");
}
