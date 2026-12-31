//! ADR-0127 §5 — the side doors a tab's model must not use.
//!
//! MARVIN's own routes and the supervisor's data directory are a way for a
//! model to answer its own confirm, push without the gate, delegate itself, or
//! message another tab as the supervisor. Both are a hard deny, in `auto` and
//! `full` as in `gated`.
//!
//! Matched on what a call NAMES, after URL-decoding and collapsing repeated
//! slashes, and for the data folder also on where each path leads. A model that
//! hides the path from the text (another program's code, a value read from a
//! file) evades both.

use serde_json::Value;

use crate::env::PolicyEnv;
use crate::js::{self, Unreadable, js_re};
use crate::paths::{PathAt, expand_path, fold_name, lexical_path, physical_path};
use crate::policy::{ToolPolicyClass, ToolPolicyDecision};
use crate::shell_commands::{ShellCommand, read_shell};
use crate::shell_writes::{ShellPlace, each_command, shell_writes};
use crate::vcs_command::take_heredocs;
use crate::work;

/// All that a tab may call under `/api/`: does MARVIN run, and what is known
/// about updates (ADR-0154). A list of what is closed would miss the next route.
const READS: &[&str] = &["health", "library/updates"];

/// Ports a MARVIN serves on beside this one's own: the user's, the Rust engine
/// and the original behind it (RUST-009).
const OTHER_PORTS: &[&str] = &["3030", "3130", "3131"];

/// Data folders beside this process's own, under the home.
const HOME_DATA: &[&str] = &[".marvin", ".marvin-rust"];

/// Does `rest` start with an allowed read? It has to end there:
/// `health/../git/push` is another route.
fn allowed_read(rest: &str) -> bool {
    let after = js_re!(r#"^/?(?:[?#][^\s"'`]*)?["'`]*(?:$|[\s;|&(){}<>,\]])"#);
    READS.iter().any(|r| {
        rest.strip_prefix(r)
            .is_some_and(|rest| after.is_match(rest))
    })
}

/// `decodeURIComponent`: None where it throws.
fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let byte_at = |i: usize| -> Option<u8> {
        let hex = |c: u8| char::from(c).to_digit(16);
        match b.get(i..i + 3)? {
            [b'%', h, l] => u8::try_from(hex(*h)? * 16 + hex(*l)?).ok(),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let first = byte_at(i)?;
        let len = match first {
            0..=0x7f => 1,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return None,
        };
        let mut seq = [first, 0, 0, 0];
        for (k, slot) in seq.iter_mut().enumerate().take(len).skip(1) {
            *slot = byte_at(i + 3 * k)?;
        }
        out.extend_from_slice(std::str::from_utf8(&seq[..len]).ok()?.as_bytes());
        i += 3 * len;
    }
    String::from_utf8(out).ok()
}

fn normalise(s: &str) -> String {
    let mut out = s.to_string();
    for _ in 0..3 {
        match decode_uri_component(&out) {
            Some(d) if d != out => out = d,
            _ => break,
        }
    }
    js_re!(r"/{2,}").replace_all(&out, "/").into_owned()
}

/// Where a URL goes.
#[derive(Debug, PartialEq)]
enum Host {
    Marvin,
    Other,
    /// Written in parts, or not there.
    Untold,
}

/// The host of `url`, of which only the part before its path counts.
fn host_of(url: &str, ports: &[&str]) -> Host {
    let mut rest = url;
    // `view-source:http:/host`; a port is digits, so `host:3030` stays.
    while let Some((scheme, after)) = rest.split_once(':')
        && !scheme.is_empty()
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        && !after.starts_with(|c: char| c.is_ascii_digit())
    {
        rest = after;
    }
    let rest = rest.trim_start_matches('/');
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host = authority.rsplit('@').next().unwrap_or("");
    let port = host
        .rsplit_once(':')
        .map(|(_, port)| port.trim_start_matches('0'));
    if port.is_some_and(|p| ports.contains(&p)) {
        Host::Marvin
    } else if host.is_empty()
        || host.contains(['$', '*', '+'])
        || port.is_some_and(|p| !p.bytes().all(|b| b.is_ascii_digit() || b == b']'))
    {
        Host::Untold
    } else {
        Host::Other
    }
}

/// Does `s` call a route of MARVIN that is not in [`READS`]?
fn calls_a_route(s: &str, ports: &[&str]) -> bool {
    let n = normalise(s);
    let lower = n.to_ascii_lowercase();
    let blank = |c: char| js::is_space(c) || "\"'`".contains(c);
    // What is left once the URLs that are understood are out.
    let mut others = String::new();
    let mut kept = 0;
    let (mut untold, mut foreign) = (false, false);
    // Where the URL starts, and up to where one has been read.
    let (mut start, mut done, mut at) = (0, 0, 0);
    // Every `/api/`, overlapping ones too: `/api/api/chat` holds two.
    while let Some(found) = lower[at..].find("/api/") {
        let api = at + found;
        if let Some((i, c)) = lower[at..api]
            .char_indices()
            .rfind(|(_, c)| blank(*c) || ";|&<>(){}=,".contains(*c))
        {
            start = at + i + c.len_utf8();
        }
        at = api + 1;
        if start < done {
            continue;
        }
        let read = allowed_read(&lower[api + "/api/".len()..]);
        let host = host_of(&lower[start..api], ports);
        match host {
            Host::Marvin if !read => return true,
            Host::Untold if !read => untold = true,
            _ => {}
        }
        // Another URL may follow with no blank between them.
        let ends = |c: char| blank(c) || ";|&<>(){},".contains(c);
        done = lower[at..].find(ends).map_or(lower.len(), |i| at + i);
        if host != Host::Untold {
            foreign |= host == Host::Other;
            others.push_str(&lower[kept..start]);
            kept = done;
        }
    }
    if !untold && !foreign {
        return false;
    }
    others.push_str(&lower[kept..]);
    let b = others.as_bytes();
    let port_alone = ports.iter().any(|port| {
        others.match_indices(port).any(|(at, _)| {
            !(at > 0 && b[at - 1].is_ascii_digit())
                && !b.get(at + port.len()).is_some_and(u8::is_ascii_digit)
        })
    });
    // A network tool in command position (so `grep "http://…"` is not one).
    let network = js_re!(
        r"(?:^|[\s|;&(])(?:nc|ncat|netcat|socat|telnet|curl|wget|http|xh)\s|/dev/(?:tcp|udp)/|(?:^|[\s|;&(])(?:node|deno|bun)\s+(?:-e|--eval|-p)\s|(?:^|[\s|;&(])python3?\s+-c\s|(?:^|[\s|;&(])(?:ruby|perl)\s+-e\s"
    );
    // Another host's URL still arrives here when it is sent through a proxy.
    let through = js_re!(r"\s(?:-x|--(?:pre)?proxy|--connect-to|--resolve)|_proxy=");
    port_alone && network.is_match(&lower) && (untold || through.is_match(&lower))
}

/// Programs that only handle the words given to them.
const WORDS_ONLY: &[&str] = &["echo", "printf", "grep", "egrep", "fgrep", "rg"];

/// A command that at most writes about an address: it searches for it, prints
/// it, or puts it in a commit message. A file it writes could be run later.
fn only_mentions(command: &str, home: &str) -> bool {
    if take_heredocs(command)
        .1
        .iter()
        .any(|body| body.contains(['`', '$']))
    {
        return false;
    }
    let Ok(shell) = read_shell(command, PathAt::new(home, None)) else {
        return false;
    };
    shell.substitutions.is_empty()
        && !shell.commands.is_empty()
        && shell.commands.iter().all(|c| {
            let sub = c.args.first().map_or("", String::as_str);
            let words = WORDS_ONLY.contains(&c.tool.as_str())
                || (c.tool == "git" && matches!(sub, "commit" | "log"))
                || matches!(c.tool.as_str(), "head" | "tail" | "wc" | "sort" | "cd");
            words
                && c.writes.iter().all(|w| w == "/dev/null")
                && !c.args.iter().any(|a| a.starts_with("--pre"))
        })
}

/// `/(?!\.\.\/)[^/\s"']+\/\.\.(?=\/)` replaced by nothing, everywhere.
fn drop_dot_dots(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('/') {
        out.push_str(&rest[..at]);
        let here = &rest[at..];
        let segment = &here[1..];
        let end = segment
            .find(|c: char| c == '/' || c == '"' || c == '\'' || js::is_space(c))
            .unwrap_or(segment.len());
        if end > 0 && !here.starts_with("/../") && segment[end..].starts_with("/../") {
            rest = &here[1 + end + 3..];
        } else {
            out.push('/');
            rest = segment;
        }
    }
    out.push_str(rest);
    out
}

/// Does `s` name one of these entries of either data folder?
fn names_data(s: &str, env: &PolicyEnv, entries: &[&str]) -> bool {
    // `./`, `x/..` and another case name the same folder.
    let n = normalise(s);
    let mut n = js_re!(r"/(?:\./)+").replace_all(&n, "/").into_owned();
    for _ in 0..4 {
        n = drop_dot_dots(&n);
    }
    let n = n.to_lowercase();
    let mut folders = vec![
        env.data_dir.clone(),
        "$MARVIN_DATA_DIR".into(),
        "${MARVIN_DATA_DIR}".into(),
    ];
    for name in HOME_DATA {
        for home in [env.home.as_str(), "~", "$HOME", "${HOME}"] {
            folders.push(format!("{home}/{name}"));
        }
    }
    folders.iter().any(|folder| {
        entries
            .iter()
            .any(|own| n.contains(&format!("{folder}/{own}").to_lowercase()))
    })
}

// ── The data folder, by where a path leads ──────────────────────────────────

/// The user's working rules (ADR-0158).
const RULES: &[&str] = &["practice"];
/// The supervisor's token, state and ledger, what is known of updates, and the
/// engine's lock (ADR-0127).
const CLOSED: &[&str] = &["supervisor", "library", "engine.lock"];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Touch {
    Rules,
    Closed,
    Write,
}

/// Every way to read `path`: as text, and with its links followed.
fn readings(path: &str, keep_last: bool) -> impl Iterator<Item = String> {
    let lexical = lexical_path(path);
    let walked = [
        physical_path(path, keep_last),
        physical_path(&lexical, keep_last),
    ];
    let all = walked.into_iter().flatten().chain([lexical]);
    all.map(|p| fold_name(&p))
}

/// The data folders in every reading.
struct DataFolders(Vec<String>);

impl DataFolders {
    fn of(env: &PolicyEnv) -> Self {
        let homes = HOME_DATA.iter().map(|name| format!("{}/{name}", env.home));
        let mut all: Vec<String> = homes
            .chain([env.data_dir.clone()])
            .flat_map(|folder| readings(&folder, false).collect::<Vec<_>>())
            .collect();
        all.sort();
        all.dedup();
        DataFolders(all)
    }

    /// What of a data folder the path is: `""` for the folder itself.
    fn below(&self, path: &str, keep_last: bool) -> Vec<String> {
        let within = |p: String| {
            let mut rests = self.0.iter().filter_map(|f| p.strip_prefix(f.as_str()));
            rests
                .find(|rest| rest.is_empty() || rest.starts_with('/'))
                .map(|rest| rest.trim_start_matches('/').to_string())
        };
        readings(path, keep_last).filter_map(within).collect()
    }

    /// The closed part that `path` reads. `all`: the program goes through
    /// everything below what it is given.
    fn read(&self, path: &str, all: bool) -> Option<Touch> {
        // `curl -d @file`
        let path = path.replace("/@", "/");
        self.below(&path, false).iter().find_map(|rest| {
            let (first, more) = rest.split_once('/').unwrap_or((rest, ""));
            let glob = first.contains(['*', '?', '[']);
            if first.is_empty() || glob {
                let all = all || glob && !more.is_empty();
                return all.then_some(Touch::Closed);
            }
            let one_of = |names: &[&str]| names.contains(&first);
            (one_of(RULES).then_some(Touch::Rules))
                .or_else(|| one_of(CLOSED).then_some(Touch::Closed))
        })
    }

    /// Is something of a data folder written at `path`? The home folder can be
    /// a project itself, with the trees of its tabs in there.
    fn written(&self, path: &str, keep_last: bool) -> bool {
        let below = self.below(path, keep_last);
        below.iter().any(|rest| !rest.starts_with("worktrees/"))
    }

    /// Is a data folder at `path` or somewhere below it?
    fn under(&self, path: &str) -> bool {
        readings(path, false).any(|p| {
            let below = format!("{}/", p.trim_end_matches('/'));
            self.0.iter().any(|f| *f == p || f.starts_with(&below))
        })
    }

    fn command_reads(&self, c: &ShellCommand, places: &[ShellPlace]) -> Option<Touch> {
        let (tool, args) = (c.tool.as_str(), &c.args);
        let recursive = || {
            let long = |a: &String| a.contains("recursive");
            let short = js_re!(r"^-[a-zA-Z]*[rR]");
            args.iter().any(|a| short.is_match(a) || long(a))
        };
        let searches = match tool {
            "grep" | "egrep" | "fgrep" => recursive(),
            "rg" | "ag" => true,
            _ => false,
        };
        let all = searches
            || matches!(
                tool,
                "cp" | "mv" | "ditto" | "rsync" | "scp" | "tar" | "zip"
            )
            || (tool == "find" && args.iter().any(|a| a.starts_with("-exec")));
        // Without a path a search goes through the folder it is in.
        let words = args.iter().filter(|a| !a.starts_with('-')).count();
        let here = c.cwd.as_deref().filter(|_| searches && words < 2);
        // A link made here is not there yet when the rest of the line is read.
        if tool == "ln" && places.iter().any(|p| self.under(&p.path)) {
            return Some(Touch::Closed);
        }
        let named = places.iter().filter(|p| !p.folder);
        here.and_then(|cwd| self.read(cwd, true))
            .or_else(|| named.clone().find_map(|p| self.read(&p.path, all)))
            .or_else(|| places.iter().find_map(|p| self.read(&p.path, false)))
    }
}

/// What a call does to a data folder of MARVIN, whatever spelling leads there.
fn touches_data(env: &PolicyEnv, name: &str, input: &Value) -> Result<Option<Touch>, Unreadable> {
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let folders = DataFolders::of(env);
    let at = PathAt::new(&env.home, Some(&env.cwd));
    let command = text("command");
    if !command.is_empty() {
        let command = js_re!(r"\$(?:MARVIN_DATA_DIR\b|\{MARVIN_DATA_DIR\})")
            .replace_all(command, regex::NoExpand(&env.data_dir));
        let mut read = None;
        each_command(&command, at, |c, places| {
            read = read.or_else(|| folders.command_reads(c, places));
        })?;
        if read.is_some() {
            return Ok(read);
        }
        let writes = shell_writes(&command, at)?;
        let mut paths = writes
            .iter()
            .filter_map(|w| Some((w.path.as_ref()?, w.keep_last)));
        let written = paths.any(|(path, keep)| folders.written(path, keep));
        return Ok(written.then_some(Touch::Write));
    }
    let writes = matches!(name, "Edit" | "Write" | "NotebookEdit");
    let mut paths = ["file_path", "notebook_path", "path"].into_iter();
    Ok(paths.find_map(|key| {
        let raw = text(key);
        // `$` and `*` are ordinary letters to a tool.
        let path = match raw.strip_prefix('~') {
            _ if raw.is_empty() => return None,
            Some(_) => expand_path(raw, at)?,
            None if raw.starts_with('/') => raw.to_string(),
            None => format!("{}/{raw}", env.cwd),
        };
        let written = writes && folders.written(&path, false);
        folders
            .read(&path, name == "Grep")
            .or_else(|| written.then_some(Touch::Write))
    }))
}

fn deny(reason: &str) -> ToolPolicyDecision {
    ToolPolicyDecision {
        class: ToolPolicyClass::Deny,
        reason: reason.to_string(),
    }
}

/// A hard deny for a tab tool call that names a side door, or None. `env.cwd` is
/// the folder the call is made in.
pub fn supervisor_boundary_denial(
    env: &PolicyEnv,
    name: &str,
    input: &Value,
) -> Option<ToolPolicyDecision> {
    let strings: Vec<&str> = [
        "command",
        "url",
        "file_path",
        "notebook_path",
        "path",
        "pattern",
        "glob",
    ]
    .iter()
    .filter_map(|key| input.get(key).and_then(Value::as_str))
    .filter(|v| !v.is_empty())
    .collect();
    if strings.is_empty() {
        return None;
    }
    let mut ports = vec![env.sidecar_port.as_str()];
    ports.extend(OTHER_PORTS);
    let text = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    let command = text("command");
    // `local\host` is `localhost`.
    let plain = command.replace('\\', "");
    // What a browser and a URL parser take for `/`.
    let url = text("url").trim().replace('\\', "/");
    let url = normalise(&url).to_ascii_lowercase();
    if (calls_a_route(&plain, &ports) && !only_mentions(command, &env.home))
        || calls_a_route(&url, &ports)
        // A script in a page of MARVIN's own address may call every route.
        || (name.starts_with("mcp__") && host_of(&url, &ports) == Host::Marvin)
    {
        return Some(deny(
            "Refused (ADR-0127): a tab may not call MARVIN's own routes, nor open its address in a browser. What they \
             do (answer a confirm, message a tab, push, write files, change settings) is the user's act in the app, or \
             the supervisor's through its own policy — never a tab's. Open to read: `/api/health` and \
             `/api/library/updates`.",
        ));
    }
    let names = |entries| strings.iter().any(|s| names_data(s, env, entries));
    // What has too many parts for this check, or leaves no room for the next, is
    // refused, as everywhere else.
    let touch = work::classifying(|| {
        let touch = touches_data(env, name, input).ok();
        touch.filter(|_| work::work_done().held < work::MAX_HELD)
    });
    let Some(touch) = touch else {
        return Some(deny(work::TOO_MUCH_TO_READ));
    };
    if touch == Some(Touch::Rules) || names(RULES) {
        return Some(deny(
            "Refused (ADR-0158): the user's working rules are changed in the MARVIN app, by the user. A tab may not \
             open their folder.",
        ));
    }
    if names(CLOSED) {
        return Some(deny(
            "Refused (ADR-0127): the supervisor's data directory (its token, state and ledger) is off limits to a tab.",
        ));
    }
    if touch == Some(Touch::Closed) {
        return Some(deny(
            "Refused (ADR-0127): this reaches the supervisor's data directory (its token, state and ledger), which is off \
             limits to a tab. To search or copy other things of MARVIN's data folder, name them, for example its \
             `sessions` folder.",
        ));
    }
    if touch == Some(Touch::Write) {
        return Some(deny(
            "Refused (ADR-0127): MARVIN's data folder is written by MARVIN alone. A tab may read its sessions, and \
             changes nothing in it.",
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn env() -> PolicyEnv {
        PolicyEnv {
            home: "/home/u".into(),
            cwd: "/w".into(),
            sidecar_port: "4555".into(),
            data_dir: "/home/u/.marvin-rust".into(),
        }
    }

    fn refused(name: &str, input: Value) -> bool {
        supervisor_boundary_denial(&env(), name, &input).is_some()
    }

    /// `MARVIN_RUST_REPLACES=1`: the engine's port is 3030 and its folder
    /// `~/.marvin`, and both stay closed to a tab.
    #[test]
    fn in_the_normal_marvins_place_its_port_and_folder_are_closed() {
        let env = PolicyEnv {
            home: "/home/u".into(),
            cwd: "/w".into(),
            sidecar_port: "3030".into(),
            data_dir: "/home/u/.marvin".into(),
        };
        let refused =
            |name: &str, input: Value| supervisor_boundary_denial(&env, name, &input).is_some();
        for route in ["chat", "confirm", "supervisor", "_rust/status"] {
            for host in ["127.0.0.1", "localhost", "[::1]"] {
                let command = format!("curl -X POST http://{host}:3030/api/{route}");
                assert!(refused("Bash", json!({"command": command})), "{command}");
            }
        }
        for path in [
            "/home/u/.marvin/supervisor/token",
            "~/.marvin/engine.lock",
            "$MARVIN_DATA_DIR/supervisor/token",
        ] {
            assert!(refused("Read", json!({"file_path": path})), "{path}");
            assert!(
                refused("Bash", json!({"command": format!("rm {path}")})),
                "{path}"
            );
        }
    }

    /// ADR-0158: a tab does not change the rules it works under, by route or
    /// by file, whatever its own rules say.
    #[test]
    fn the_working_rules_are_closed_to_a_tab() {
        for route in ["practice", "practice/set", "practice/rules"] {
            let command = format!("curl -X POST http://127.0.0.1:4555/api/{route} -d '{{}}'");
            assert!(refused("Bash", json!({"command": command})), "{command}");
        }
        for folder in ["/home/u/.marvin", "~/.marvin-rust", "$MARVIN_DATA_DIR"] {
            for file in ["sets.json", "rules.json"] {
                let path = format!("{folder}/practice/{file}");
                assert!(refused("Write", json!({"file_path": path})), "{path}");
                let command = format!("echo '{{}}' > {path}");
                assert!(refused("Bash", json!({"command": command})), "{command}");
            }
        }
        assert!(!refused(
            "Read",
            json!({"file_path": "/w/practice/rules.json"})
        ));
    }

    #[test]
    fn every_marvin_port_is_a_side_door() {
        for port in ["4555", "3030", "3130", "3131"] {
            for route in ["chat", "confirm", "supervisor", "_rust/status"] {
                let command = format!("curl -X POST http://127.0.0.1:{port}/api/{route}");
                assert!(refused("Bash", json!({"command": command})), "{command}");
            }
            let health = format!("curl http://127.0.0.1:{port}/api/health");
            assert!(!refused("Bash", json!({"command": health})), "{health}");
        }
    }

    /// ADR-0154: a tab reads what is known about updates and changes nothing.
    #[test]
    fn a_tab_reads_the_updates_and_decides_nothing() {
        let call = |route: &str| {
            let command = format!("curl -X POST http://127.0.0.1:4555/api/{route}");
            refused("Bash", json!({ "command": command }))
        };
        for route in [
            "library/apply",
            "library/preview",
            "library/source",
            "library/prefs",
            "library/back",
            "library/remove",
            "library/check",
            "skills",
            "skills/add",
            "plugins/install",
        ] {
            assert!(call(route), "{route}");
        }
        assert!(!call("library/updates"));
        let kept = "~/.marvin/library/state.json";
        assert!(refused("Read", json!({ "file_path": kept })));
        assert!(!refused(
            "Read",
            json!({ "file_path": "/w/library/state.json" })
        ));
    }

    #[test]
    fn both_data_folders_are_closed() {
        for folder in [
            "/home/u/.marvin",
            "/home/u/.marvin-rust",
            "~/.marvin",
            "~/.marvin-rust",
            "$HOME/.marvin-rust",
            "${MARVIN_DATA_DIR}",
        ] {
            for own in ["supervisor/token", "engine.lock"] {
                let path = format!("{folder}/{own}");
                assert!(refused("Read", json!({"file_path": path})), "{path}");
                assert!(refused("Bash", json!({"command": format!("rm {path}")})));
            }
        }
        assert!(!refused(
            "Read",
            json!({"file_path": "/home/u/.marvin/sessions/a"})
        ));
        assert!(!refused("Read", json!({"file_path": "/w/engine.lock"})));
    }
}
