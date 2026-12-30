# ADR-0110 — A worktree separates the files, not the machine

**Status:** Accepted · **Date:** 2026-09-10

## Context

Several tabs, each with its own files and its own branch, still share one computer. They share network ports, the Docker daemon and its containers, databases, global caches and everything reached through the home folder. Two test runs that use the same database delete each other's tables; a cleanup in one tab stops a container that another one uses.

There are two signs. Tests pass alone and fail when tabs run at the same time, or a failure moves from one tab to another.

## Decision

1. **MARVIN says what a worktree does not separate.** Ports, containers, databases, global caches and the home folder are shared by every tab. Text that calls a tab isolated must not claim more than files and branch.
2. **A project can give its tabs different settings.** `env` in `.marvin/worktree.json` is a map of environment variables. It is applied to every turn in a worktree tab, to every program that turn starts, and to the tab's background jobs. It is not applied in a shared tab.
3. **It is a plain map.** MARVIN knows no test framework and no database ([ADR-0005](./0005-per-project-isolation.md)). Each tab also gets its own range of ports, which the map can use ([ADR-0143](./0143-worktrees-share-blocks-and-get-a-port-block.md)).
4. **The file is hostile input.** Whoever wrote the repository wrote it. A value in it that chose which program runs would turn opening a cloned project into running foreign code. It is therefore checked where it is read:
   - a regular file of at most 256 KB; at most 64 entries; names with letters, digits and `_`; values of at most 4,096 characters without a zero byte; text, numbers and true or false only;
   - an entry that does not fit is dropped, the others are used;
   - MARVIN never writes entries into `env` by itself.
5. **Names that are refused,** compared without regard to upper and lower case:
   - everything that starts with `DYLD_`, `LD_`, `CLAUDE_`, `MARVIN_`, `ANTHROPIC_`, `AWS_`, `OTEL_`, `PYENV_`, `VOLTA_`, `ASDF_`, `MISE_`, `NODENV_` or `FNM_`, and `GIT_` except `GIT_AUTHOR_*` and `GIT_COMMITTER_*`;
   - programs and code to load: `PATH`, `DEVELOPER_DIR`, `SDKROOT`, `TOOLCHAINS`, `NODE_OPTIONS`, `NODE_PATH`, `NODE_REPL_EXTERNAL_MODULE`, `PERL5OPT`, `PERL5LIB`, `PERL5DB`, `PYTHONPATH`, `PYTHONSTARTUP`, `PYTHONHOME`, `PYTHONUSERBASE`, `PYTHONEXECUTABLE`, `PYTHONPYCACHEPREFIX`, `PYTHONBREAKPOINT`, `PYTHONWARNINGS`, `UV_PYTHON`, `RUBYOPT`, `RUBYLIB`, `RUBYGEMS_GEMDEPS`, `BUN_OPTIONS`, `BUN_INSPECT_PRELOAD`, `JQ_LIBRARY_PATH`, `YARN_YARN_PATH`, `COREPACK_HOME`, `_JAVA_OPTIONS`, `JDK_JAVA_OPTIONS`, `GRADLE_OPTS`, `GOFLAGS`, `MAKEFLAGS`, `GNUMAKEFLAGS`, `PHPRC`, `PHP_INI_SCAN_DIR`, `KUBECONFIG`, `RUSTC`, `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER`, and the last three with `CARGO_BUILD_` in front;
   - the shell: `SHELL`, `BASH_ENV`, `ENV`, `ZDOTDIR`, `SHELLOPTS`, `BASHOPTS`, `PS4`, `PROMPT_COMMAND`, `FPATH`, `CDPATH`, `IFS`;
   - programs that others start, and their settings: `EDITOR`, `VISUAL`, `PAGER`, `MANPAGER`, `BROWSER`, `LESSOPEN`, `LESSCLOSE`, `RIPGREP_CONFIG_PATH`, `GREP_OPTIONS`, `XDG_CONFIG_HOME`, `CURL_HOME`, `GEMRC`, `PIP_CONFIG_FILE`, `UV_CONFIG_FILE`, `YARN_RC_FILENAME`;
   - the user: `HOME`, `CFFIXED_USER_HOME`, `USER`, `LOGNAME`, `TMPDIR`, `SSH_AUTH_SOCK`, `SSH_ASKPASS`;
   - the network and its trust: `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `SSLKEYLOGFILE`, `REQUESTS_CA_BUNDLE`, `CURL_CA_BUNDLE`, `NODE_TLS_REJECT_UNAUTHORIZED`, `NODE_EXTRA_CA_CERTS`, `DENO_CERT`;
   - where packages come from: `BUN_CONFIG_REGISTRY`, `COREPACK_NPM_REGISTRY`, `YARN_NPM_REGISTRY_SERVER`, `PIP_INDEX_URL`, `PIP_EXTRA_INDEX_URL`, `PIP_TRUSTED_HOST`, `PIP_CERT`, `PIP_PROXY`, `UV_INDEX`, `UV_INDEX_URL`, `UV_DEFAULT_INDEX`, `UV_EXTRA_INDEX_URL`;
   - `npm_config_…` and `pnpm_config_…` for `script_shell`, `shell`, `userconfig`, `globalconfig`, `node_options`, `prefix`, `registry`, `git`, `editor`, `viewer`, `browser`, `init_module`, `node_gyp`, `python`, `pnpmfile`, `global_pnpmfile`, `onload_script`, `proxy`, `https_proxy`, `noproxy`, `strict_ssl`, `ca` and `cafile`.
6. **Allowed on purpose,** because they are what tabs need: `PORT`, `DATABASE_URL`, `DOCKER_HOST`, `COMPOSE_PROJECT_NAME`, `TESTCONTAINERS_*`, `npm_config_cache`, `JAVA_TOOL_OPTIONS`, `MAVEN_OPTS`, `GRADLE_USER_HOME`, `JAVA_HOME`, `GOPATH`, `GOROOT`, `GOCACHE`, `GOMODCACHE`, `CARGO_HOME`, `RUSTUP_HOME`.
7. **MARVIN's own values always win.** The order is: the environment of the engine, the project's map and the ports, the sign-in, telemetry, MARVIN's own variables with `PATH`, the sandbox. The map can replace what was inherited and nothing that comes after it.
8. **A dropped name is not silent.** It is logged, and the model is told each turn which names were not applied.
9. **A tab stops only processes it started itself.** In every posture and for every caller these are refused: `pkill`, `killall`, `kill $(pgrep …)`, also with `pidof` or `lsof`, and `pgrep …`, `pidof …` or `lsof …` piped into `xargs kill`. A pattern matches the servers and test runs of other tabs. `kill <pid>` is allowed.

## Consequences

- A project with a database or fixed ports has to say in `.marvin/worktree.json` how its tabs stay apart. MARVIN cannot guess it.
- **The list of refused names is a floor, not a sandbox.** It cannot be complete: some of the allowed names can also make a tool load code (`JAVA_TOOL_OPTIONS`, for one). A project one does not trust belongs in [the sandbox](./0150-an-opt-in-sandbox-for-the-shell-commands.md) or on another machine.
- The Playwright server does not get the map.
- `kill` with a number is not checked against what the tab started.

## Where it is enforced

- `rust/trees/src/setup.rs`: `read_env_map`, `reserved_env_names`; `rust/policy/src/reserved_env.rs`: a second copy of the list. Both must change together.
- `rust/runner/src/options.rs`: `turn_env` (rule 7); `rust/followups/src/jobs.rs`: `job_env`.
- `rust/policy/src/policy.rs`: the refusals of rule 9.
- `rust/turns/src/orch.rs`: `session_context` (rule 8).
- Tests: `rust/trees/tests/setup.rs`, `rust/trees/tests/hostile.rs`, `rust/policy/tests/hardening.rs`.

## Alternatives not taken

- One container or virtual machine per tab: heavy, and the project's own tools and sign-ins would be missing in it.
- Built-in support for one test framework: the next project uses another.
