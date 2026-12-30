//! The variables a project's `.marvin/worktree.json` may never set (ADR-0110):
//! its value beats the user's own, so these are what it does not decide — what
//! runs, who and where the user is, where a connection goes. From the runtime's
//! worktree setup and toolchain environment.

use crate::js::js_re;

/// Which program a plain command is, among the tools this rule knows.
pub const PROGRAM_CHOOSING_ENV: &[&str] = &["DEVELOPER_DIR", "SDKROOT", "TOOLCHAINS"];
pub const PROGRAM_CHOOSING_PREFIXES: &[&str] =
    &["PYENV_", "VOLTA_", "ASDF_", "MISE_", "NODENV_", "FNM_"];
/// Where a build finds its toolchain. A project may set these.
pub const BUILD_TOOLCHAIN_ENV: &[&str] = &[
    "JAVA_HOME",
    "GOPATH",
    "GOROOT",
    "GOCACHE",
    "GOMODCACHE",
    "CARGO_HOME",
    "RUSTUP_HOME",
];

const RESERVED_ENV_PREFIXES: &[&str] = &[
    "DYLD_",
    "LD_",
    "CLAUDE_",
    "MARVIN_",
    "ANTHROPIC_",
    "AWS_",
    "OTEL_",
    "GIT_",
];

const RESERVED_ENV_NAMES: &[&str] = &[
    // Loaders, interpreters and the search path.
    "PATH NODE_OPTIONS NODE_PATH NODE_REPL_EXTERNAL_MODULE PERL5OPT PERL5LIB PERL5DB",
    "PYTHONPATH PYTHONSTARTUP PYTHONHOME PYTHONUSERBASE PYTHONEXECUTABLE PYTHONPYCACHEPREFIX PYTHONBREAKPOINT PYTHONWARNINGS UV_PYTHON",
    "RUBYOPT RUBYLIB RUBYGEMS_GEMDEPS BUN_OPTIONS BUN_INSPECT_PRELOAD",
    // Options that make a build tool load code or run another program.
    "_JAVA_OPTIONS JDK_JAVA_OPTIONS GRADLE_OPTS GOFLAGS MAKEFLAGS GNUMAKEFLAGS PHPRC PHP_INI_SCAN_DIR KUBECONFIG",
    "RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER",
    // What changes how a command reads its own words, or what it reads.
    "RIPGREP_CONFIG_PATH GREP_OPTIONS CDPATH IFS JQ_LIBRARY_PATH",
    "SHELL BASH_ENV ENV ZDOTDIR SHELLOPTS BASHOPTS PS4 PROMPT_COMMAND FPATH XDG_CONFIG_HOME CURL_HOME",
    "EDITOR VISUAL PAGER MANPAGER BROWSER LESSOPEN LESSCLOSE GEMRC PIP_CONFIG_FILE UV_CONFIG_FILE",
    "YARN_YARN_PATH YARN_RC_FILENAME COREPACK_HOME",
    // Who and where the user is.
    "HOME CFFIXED_USER_HOME USER LOGNAME TMPDIR SSH_AUTH_SOCK SSH_ASKPASS",
    // Where a connection goes and what it trusts: proxies, certificates,
    // package indexes.
    "HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY SSL_CERT_FILE SSL_CERT_DIR SSLKEYLOGFILE REQUESTS_CA_BUNDLE CURL_CA_BUNDLE",
    "NODE_TLS_REJECT_UNAUTHORIZED NODE_EXTRA_CA_CERTS DENO_CERT BUN_CONFIG_REGISTRY COREPACK_NPM_REGISTRY YARN_NPM_REGISTRY_SERVER",
    "PIP_INDEX_URL PIP_EXTRA_INDEX_URL PIP_TRUSTED_HOST PIP_CERT PIP_PROXY UV_INDEX UV_INDEX_URL UV_DEFAULT_INDEX UV_EXTRA_INDEX_URL",
];

/// True when a project must not be allowed to set this variable.
pub fn is_reserved_worktree_env_name(name: &str) -> bool {
    let upper = name.to_uppercase();
    // npm and pnpm read any setting from the environment; these pick code,
    // config or a server.
    let setting = js_re!(
        r"^P?NPM_CONFIG_(SCRIPT_SHELL|SHELL|USERCONFIG|GLOBALCONFIG|NODE_OPTIONS|PREFIX|REGISTRY|GIT|EDITOR|VIEWER|BROWSER|INIT_MODULE|NODE_GYP|PYTHON|PNPMFILE|GLOBAL_PNPMFILE|ONLOAD_SCRIPT|PROXY|HTTPS_PROXY|NOPROXY|STRICT_SSL|CA|CAFILE)$"
    );
    let listed = RESERVED_ENV_NAMES
        .iter()
        .flat_map(|line| line.split(' '))
        .chain(PROGRAM_CHOOSING_ENV.iter().copied())
        .any(|n| n == upper);
    if listed || setting.is_match(&upper) {
        return true;
    }
    // Who a commit is by is the one thing of git's a project may say.
    !upper.starts_with("GIT_AUTHOR_")
        && !upper.starts_with("GIT_COMMITTER_")
        && RESERVED_ENV_PREFIXES
            .iter()
            .chain(PROGRAM_CHOOSING_PREFIXES)
            .any(|p| upper.starts_with(p))
}
