// The original functions, by the name the Rust driver knows them.
// MARVIN_TS_ROOT points at another checkout when the TypeScript there is ahead.
const BASE = process.env.MARVIN_TS_ROOT ?? "../../..";
const T = `${BASE}/sidecar/packages/tools/src`;
const G = `${BASE}/sidecar/packages/git/src`;
const R = `${BASE}/sidecar/packages/runtime/src`;

export const MODULES: Record<string, string[]> = {
  [`${T}/policy.ts`]: ["toolPolicy", "mcpToolPolicy", "isTrustedMcpName", "isSubagentDispatch", "looksLikeSubagentDispatch", "discardsWork", "marvinToolRefusal"],
  [`${T}/supervisor-boundary.ts`]: ["supervisorBoundaryDenial"],
  [`${T}/vcs-command.ts`]: ["vcsInvocations", "tooLongToFollow", "gitArgs", "takeHeredocs", "takeSubstitutions", "commandIndex", "cleanArg", "basename"],
  [`${T}/shell-words.ts`]: ["splitStages", "stageWords"],
  [`${T}/shell-commands.ts`]: ["shellCommands", "readShell", "resolvePath"],
  [`${T}/destructive-forms.ts`]: ["canonicalForms"],
  [`${T}/protected-paths.ts`]: ["protectedPathDenial", "siblingTreeDenial"],
  [`${T}/fs-constants.ts`]: ["hasDenySegment", "isSecretFileName", "isGraphifyCacheDir", "isMarvinScratchDir"],
  [`${T}/fs-write-policy.ts`]: ["fsWritePolicy"],
  [`${T}/lanes.ts`]: ["normaliseRel", "isInsideLane", "laneVerdict", "describeLane"],
  [`${T}/metered-ci.ts`]: ["classifyMeteredCiRisk", "describeMeteredCiRisk", "meteredCiAlternative"],
  [`${T}/paths.ts`]: ["expandWord", "expandPath", "lexicalPath", "physicalPath", "foldName", "within", "mayBeWithin", "namings"],
  [`${T}/shell-writes.ts`]: ["shellWrites", "shellBuilds", "shellHomeReferences", "shellPlaces"],
  [`${T}/read-only-commands.ts`]: ["branchOnlyLists"],
  [`${T}/read-only-shell.ts`]: ["isProvenRead", "unprovenPart", "harmlessLook"],
  [`${T}/shared-tree.ts`]: ["classifySharedTreeRisk", "describeSharedTreeRisk"],
  [`${G}/argv-guards.ts`]: ["isSafeRef", "isSafePathspec", "isSafeRemote", "isSafeCommitMessage", "containsForbiddenFlag"],
  [`${G}/git-write-policy.ts`]: ["gitWritePolicy"],
  [`${G}/parse-porcelain-v2.ts`]: ["parsePorcelainV2"],
  [`${R}/sdk-runner.ts`]: ["classifyToolCall", "writesUnderGraphOut", "remapGraphExtractionDispatch", "isMutatingToolCall", "skipsContainmentConfirms"],
  [`${R}/worktrees.ts`]: ["isInsideWorktree", "implementerWorktreePolicy", "sessionWorktreePolicy", "mainTreeRedirect", "localOnlyIntegrationPolicy"],
  [`${R}/worktree-setup.ts`]: ["isReservedWorktreeEnvName"],
  [`${R}/job-gate.ts`]: ["asShellCall"],
};

/** A JSON-safe copy of what a function returned, in the driver's shapes. */
export function shape(fn: string, value: any): any {
  const before = (c: any) => {
    const found: any[] = [];
    for (let p = c.before; p; p = p.older) found.push([p.last.tool, p.last.stage]);
    return found.reverse();
  };
  const command = (c: any) => ({ ...c, before: before(c) });
  if (value instanceof Map) return Object.fromEntries(value);
  if (fn === "shellHomeReferences") return value.map(({ raw, path }: any) => ({ raw, path }));
  if (fn === "shellCommands") return value.map(command);
  if (fn === "readShell") {
    return {
      commands: value.commands.map(command),
      substitutions: value.substitutions.map((s: any) => ({ marker: s.marker, commands: s.commands.map(command) })),
    };
  }
  return value === undefined ? null : value;
}
