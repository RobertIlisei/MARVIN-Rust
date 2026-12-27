//! One JSON call of one ported function, in the shapes the original returns.
//! Shared by the replay test and the differential driver.

use std::collections::HashMap;

use marvin_policy::containment::{self, SessionTree};
use marvin_policy::gate::{self, ClassifyOptions};
use marvin_policy::git_write_policy::{GitOp, git_write_policy};
use marvin_policy::metered_ci::{self, MeteredCiRisk};
use marvin_policy::paths::PathAt;
use marvin_policy::policy::{self, McpProvenance};
use marvin_policy::read_only_shell::ReadScope;
use marvin_policy::shared_tree::{self, SharedTreeRisk};
use marvin_policy::shell_commands::{Shell, ShellCommand};
use marvin_policy::{
    PolicyEnv, Unreadable, argv_guards, destructive_forms, fs_constants, fs_write_policy, lanes,
    parse_porcelain_v2, paths, protected_paths, read_only_commands, read_only_shell, reserved_env,
    shell_commands, shell_words, shell_writes, supervisor_boundary, vcs_command, work,
};
use serde_json::{Value, json};

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

fn list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(text).collect())
        .unwrap_or_default()
}

fn typed<T: serde::de::DeserializeOwned>(v: &Value) -> Option<T> {
    serde_json::from_value(v.clone()).ok()
}

fn value(v: impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

fn command(shell: &Shell, c: &ShellCommand) -> Value {
    let mut before: Vec<Value> = shell.before(c).map(|b| json!([b.tool, b.stage])).collect();
    before.reverse();
    json!({
        "tool": c.tool, "word": c.word, "args": c.args, "cwd": c.cwd, "oldCwd": c.old_cwd, "stage": c.stage,
        "writes": c.writes, "reads": c.reads, "redirected": c.redirected, "fed": c.fed, "before": before,
    })
}

fn gate_answer(d: gate::GateDecision) -> Value {
    let mut out = value(&d);
    out["telemetry"] = Value::Array(d.telemetry);
    out
}

/// `{"ret": …}`, or `{"throw": true}` where the original throws.
pub fn dispatch(request: &Value) -> Value {
    let e = &request["env"];
    let env = PolicyEnv {
        home: text(&e["home"]),
        cwd: text(&e["cwd"]),
        sidecar_port: text(&e["port"]),
        data_dir: text(&e["dataDir"]),
    };
    let a: &[Value] = request["args"].as_array().map_or(&[], Vec::as_slice);
    let arg = |i: usize| a.get(i).unwrap_or(&Value::Null);
    let fn_name = request["fn"].as_str().unwrap_or("");
    // One budget for the call, on both sides, and what it spent is compared too.
    work::classifying(|| match call(&env, fn_name, &arg, request) {
        Ok(v) => {
            let done = work::work_done();
            json!({ "ret": v, "work": { "steps": done.steps, "held": done.held, "lookups": done.lookups } })
        }
        Err(Unreadable) => json!({ "throw": true }),
    })
}

fn call<'a>(
    env: &PolicyEnv,
    name: &str,
    arg: &dyn Fn(usize) -> &'a Value,
    request: &Value,
) -> Result<Value, Unreadable> {
    let s = |i: usize| text(arg(i));
    let home = || {
        arg(1)
            .get("home")
            .and_then(Value::as_str)
            .map_or_else(|| env.home.clone(), str::to_string)
    };
    Ok(match name {
        "toolPolicy" => {
            let r = arg(2);
            let home = r["home"].as_str().unwrap_or(&env.home);
            let data_dir = r["dataDir"].as_str().unwrap_or(&env.data_dir);
            let (cwd, project) = (text(&r["cwd"]), text(&r["project"]));
            let reads = r.is_object().then(|| ReadScope {
                blind: r["blind"] == true,
                ..ReadScope::new(&cwd, &project, home, data_dir)
            });
            value(policy::tool_policy(env, &s(0), arg(1), reads))
        }
        "isProvenRead" => {
            let r = arg(1);
            let home = r["home"].as_str().unwrap_or(&env.home);
            let data_dir = r["dataDir"].as_str().unwrap_or(&env.data_dir);
            let (cwd, project) = (text(&r["cwd"]), text(&r["project"]));
            value(read_only_shell::is_proven_read(
                &s(0),
                ReadScope {
                    blind: r["blind"] == true,
                    ..ReadScope::new(&cwd, &project, home, data_dir)
                },
            ))
        }
        "unprovenPart" => {
            let r = arg(1);
            let home = r["home"].as_str().unwrap_or(&env.home);
            let data_dir = r["dataDir"].as_str().unwrap_or(&env.data_dir);
            let (cwd, project) = (text(&r["cwd"]), text(&r["project"]));
            value(read_only_shell::unproven_part(
                &s(0),
                ReadScope {
                    blind: r["blind"] == true,
                    ..ReadScope::new(&cwd, &project, home, data_dir)
                },
            )?)
        }
        "harmlessLook" => value(read_only_shell::harmless_look(
            &s(0),
            &list(arg(1)),
            &s(2),
            &s(3),
        )),
        "tooLongToFollow" => value(vcs_command::too_long_to_follow(&s(0))),
        "isReservedWorktreeEnvName" => value(reserved_env::is_reserved_worktree_env_name(&s(0))),
        "asShellCall" => value(gate::as_shell_call(&s(0), arg(1))),
        "branchOnlyLists" => value(read_only_commands::branch_only_lists(&list(arg(0)))),
        "expandWord"
        | "expandPath"
        | "shellWrites"
        | "shellBuilds"
        | "shellHomeReferences"
        | "shellPlaces" => {
            let at = arg(1);
            let home = at["home"].as_str().unwrap_or(&env.home);
            let vars: Option<HashMap<String, String>> = typed(&at["vars"]);
            let at = PathAt {
                home,
                cwd: at["cwd"].as_str(),
                old_cwd: at["oldCwd"].as_str(),
                vars: vars.as_ref(),
            };
            match name {
                "expandWord" => value(paths::expand_word(&s(0), at)),
                "expandPath" => value(paths::expand_path(&s(0), at)),
                "shellWrites" => value(shell_writes::shell_writes(&s(0), at)?),
                "shellBuilds" => value(shell_writes::shell_builds(&s(0), at)?),
                "shellPlaces" => value(shell_writes::shell_places(&s(0), at)?),
                _ => value(shell_writes::shell_home_references(&s(0), at)?),
            }
        }
        "lexicalPath" => value(paths::lexical_path(&s(0))),
        "physicalPath" => value(paths::physical_path(&s(0), arg(1) == &json!(true))),
        "foldName" => value(paths::fold_name(&s(0))),
        "namings" => value(paths::namings(&s(0))),
        "within" => value(paths::within(&s(0), &s(1), arg(2) == &json!(true))),
        "mayBeWithin" => value(paths::may_be_within(&s(0), &s(1), arg(2) == &json!(true))),
        "mcpToolPolicy" => value(policy::mcp_tool_policy(
            &s(0),
            typed::<McpProvenance>(arg(1)).as_ref(),
        )),
        "isTrustedMcpName" => value(policy::is_trusted_mcp_name(&s(0))),
        "isSubagentDispatch" => value(policy::is_subagent_dispatch(&s(0))),
        "looksLikeSubagentDispatch" => value(policy::looks_like_subagent_dispatch(&s(0), arg(1))),
        "supervisorBoundaryDenial" => value(supervisor_boundary::supervisor_boundary_denial(
            env,
            &s(0),
            arg(1),
        )),
        "vcsInvocations" => value(vcs_command::vcs_invocations(&s(0))?),
        "gitArgs" => value(vcs_command::git_args(&list(arg(0)))),
        "takeHeredocs" => {
            let (text, bodies) = vcs_command::take_heredocs(&s(0));
            json!({ "text": text, "bodies": bodies })
        }
        "takeSubstitutions" => {
            let (text, bodies) = vcs_command::take_substitutions(&s(0));
            json!({ "text": text, "bodies": bodies })
        }
        "commandIndex" => {
            let found = vcs_command::command_index(&list(arg(0)))?;
            match (found.at, found.config) {
                (Some(at), Some(config)) => json!({ "at": at, "config": config }),
                (Some(at), None) => json!({ "at": at }),
                (None, _) => json!({ "at": -1 }),
            }
        }
        "cleanArg" => value(vcs_command::clean_arg(&s(0))),
        "basename" => value(vcs_command::basename(&s(0))),
        "splitStages" => value(shell_words::split_stages(&s(0))),
        "stageWords" => value(shell_words::stage_words(&s(0))),
        "shellCommands" | "readShell" => {
            let at = arg(1);
            let home = text(&at["home"]);
            let vars: Option<HashMap<String, String>> = typed(&at["vars"]);
            let shell = shell_commands::read_shell(
                &s(0),
                PathAt {
                    home: &home,
                    cwd: at["cwd"].as_str(),
                    old_cwd: at["oldCwd"].as_str(),
                    vars: vars.as_ref(),
                },
            )?;
            let commands: Vec<Value> = shell.commands.iter().map(|c| command(&shell, c)).collect();
            if name == "shellCommands" {
                Value::Array(commands)
            } else {
                let subs: Vec<Value> = shell
                    .substitutions
                    .iter()
                    .map(|sub| json!({ "marker": sub.marker, "commands": &commands[sub.commands.clone()] }))
                    .collect();
                json!({ "commands": commands, "substitutions": subs })
            }
        }
        "resolvePath" => value(shell_commands::resolve_path(&s(0), &s(1), arg(2).as_str())),
        "canonicalForms" => value(destructive_forms::canonical_forms(&s(0), &home())?),
        "protectedPathDenial" => value(protected_paths::protected_path_denial(&s(0), &home())?),
        "siblingTreeDenial" => {
            let at = arg(1);
            let answers: HashMap<String, bool> = typed(&request["exists"]).unwrap_or_default();
            let exists = |p: &str| answers.get(p).copied().unwrap_or(false);
            value(protected_paths::sibling_tree_denial(
                &s(0),
                &text(&at["worktree"]),
                &text(&at["workDir"]),
                &home(),
                &exists,
            )?)
        }
        "hasDenySegment" => value(fs_constants::has_deny_segment(&s(0))),
        "isSecretFileName" => value(fs_constants::is_secret_file_name(&s(0))),
        "isGraphifyCacheDir" => value(fs_constants::is_graphify_cache_dir(&s(0), &s(1))),
        "isMarvinScratchDir" => value(fs_constants::is_marvin_scratch_dir(&s(0), &s(1))),
        "fsWritePolicy" => match typed::<fs_write_policy::FsWriteOp>(arg(0)) {
            Some(op) => value(fs_write_policy::fs_write_policy(&op, &s(1))),
            None => json!({ "unsupported": true }),
        },
        "normaliseRel" => value(lanes::normalise_rel(&s(0))),
        "isInsideLane" => value(lanes::is_inside_lane(&s(0), &list(arg(1)))),
        "laneVerdict" => value(lanes::lane_verdict(&s(0), &list(arg(1)), &s(2), &env.cwd)),
        "describeLane" => value(lanes::describe_lane(&list(arg(0)))),
        "classifyMeteredCiRisk" => value(metered_ci::classify_metered_ci_risk(&s(0))?),
        "describeMeteredCiRisk" | "meteredCiAlternative" => {
            let risk = match s(0).as_str() {
                "opens-request" => MeteredCiRisk::OpensRequest,
                "merges-request" => MeteredCiRisk::MergesRequest,
                "runs-pipeline" => MeteredCiRisk::RunsPipeline,
                _ => MeteredCiRisk::Unclear,
            };
            value(if name == "describeMeteredCiRisk" {
                metered_ci::describe_metered_ci_risk(risk)
            } else {
                metered_ci::metered_ci_alternative(risk)
            })
        }
        "classifySharedTreeRisk" => value(shared_tree::classify_shared_tree_risk(&s(0))),
        "describeSharedTreeRisk" => {
            let risk = match s(0).as_str() {
                "moves-head" => SharedTreeRisk::MovesHead,
                "rewrites-history" => SharedTreeRisk::RewritesHistory,
                _ => SharedTreeRisk::RewritesWorktree,
            };
            value(shared_tree::describe_shared_tree_risk(risk))
        }
        "isSafeRef" => value(argv_guards::is_safe_ref(&s(0))),
        "isSafePathspec" => value(argv_guards::is_safe_pathspec(&s(0))),
        "isSafeRemote" => value(argv_guards::is_safe_remote(&s(0))),
        "isSafeCommitMessage" => value(argv_guards::is_safe_commit_message(&s(0))),
        "containsForbiddenFlag" => value(argv_guards::contains_forbidden_flag(&list(arg(0)))),
        "gitWritePolicy" => match typed::<GitOp>(arg(0)) {
            Some(op) => value(git_write_policy(&op)),
            None => json!({ "unsupported": true }),
        },
        "parsePorcelainV2" => value(parse_porcelain_v2::parse_porcelain_v2(&s(0))),
        "classifyToolCall" => {
            let o = arg(2);
            let server = typed::<McpProvenance>(&o["mcpServer"]);
            let (agent, worktree, work_dir) =
                (opt(&o["agentID"]), opt(&o["worktree"]), opt(&o["workDir"]));
            let reads = o["reads"]
                .is_object()
                .then(|| (text(&o["reads"]["cwd"]), text(&o["reads"]["project"])));
            let opts = ClassifyOptions {
                reads: reads
                    .as_ref()
                    .map(|(cwd, project)| gate::SessionDirs { cwd, project }),
                agent_id: agent.as_deref(),
                read_only: o["readOnly"].as_bool().unwrap_or(false),
                worktree: worktree.as_deref(),
                work_dir: work_dir.as_deref(),
                mcp_server: server.as_ref(),
            };
            gate_answer(gate::classify_tool_call(env, &s(0), arg(1), &opts))
        }
        "discardsWork" => value(policy::discards_work(&s(0), arg(1))),
        "marvinToolRefusal" => value(policy::marvin_tool_refusal(
            &s(0),
            arg(1)["agentID"].as_str(),
            arg(1)["readOnly"].as_bool().unwrap_or(false),
        )),
        "writesUnderGraphOut" => {
            value(gate::writes_under_graph_out(&s(0), arg(1), arg(2).as_str()))
        }
        "remapGraphExtractionDispatch" => {
            value(gate::remap_graph_extraction_dispatch(&s(0), arg(1))?)
        }
        "isMutatingToolCall" => value(gate::is_mutating_tool_call(&s(0), arg(1))),
        "skipsContainmentConfirms" => value(gate::skips_containment_confirms(&s(0))),
        "isInsideWorktree" => value(containment::is_inside_worktree(&s(0), &s(1), &env.cwd)),
        "implementerWorktreePolicy" => value(containment::implementer_worktree_policy(
            env,
            &s(0),
            arg(1),
            &s(2),
            &s(3),
        )),
        "sessionWorktreePolicy" => value(containment::session_worktree_policy(
            env,
            &s(0),
            arg(1),
            &s(2),
            &s(3),
        )),
        "mainTreeRedirect" => value(containment::main_tree_redirect(env, &s(0), &s(1), &s(2))?),
        "localOnlyIntegrationPolicy" => {
            let tree = typed::<SessionTree>(arg(2));
            value(containment::local_only_integration_policy(
                &s(0),
                arg(1),
                tree.as_ref(),
                arg(3).as_str(),
                arg(4).as_str(),
            ))
        }
        _ => json!({ "unsupported": true }),
    })
}
