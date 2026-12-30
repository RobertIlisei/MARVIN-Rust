//! Conflict scripts (ADR-0153, decision 7): a script of the project settles a
//! conflict in files the user listed. The user approved its text. It runs on
//! the scratch copy only: the system keeps it from writing anywhere else, from
//! the network, from MARVIN's data and from asking another program to act for
//! it, and it has nothing of the engine's environment.

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use marvin_trees::setup;
use serde_json::Value;
use tokio::process::Command;

use crate::dispatch::Abort;
use crate::shell::{self, Outcome};
use crate::templates::committed;
use crate::util::{digest, str_of};

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(60);
/// The last rule that names a path counts. Without `mach-lookup` a script finds
/// no other service of the system, so none can start a program for it outside.
const PROFILE: &str = r#"(version 1)
(allow default)
(deny network*)
(deny appleevent-send)
(deny mach-lookup)
(deny mach-register)
(deny lsopen)
(deny job-creation)
(deny process-exec* (literal "/usr/bin/open") (literal "/bin/launchctl") (literal "/usr/bin/osascript"))
(deny file-write*)
(allow file-write* (subpath (param "TREE")) (subpath (param "TMP")) (literal "/dev/null"))
(deny file-write* (literal (param "GIT")))
(deny file-read* (subpath (param "DATA")))
(allow file-read-metadata (subpath (param "DATA")))
(allow file-read* (subpath (param "TREE")) (subpath (param "TMP")) (literal (param "SCRIPT")))
"#;

/// A script whose text is still the one the user approved.
pub(crate) struct Script {
    pub path: String,
    text: String,
    files: Vec<String>,
}

/// The scripts of an authorisation that may run: not put aside, and unchanged
/// in the main checkout's commit.
pub(crate) fn approved(work_dir: &str, auth: &Value) -> Vec<Script> {
    let all = auth["scripts"].as_array().into_iter().flatten();
    all.filter(|s| s["stopped"].is_null())
        .filter_map(|s| {
            let path = str_of(s, "path");
            let text = committed(work_dir, path).ok()?;
            (digest(&text) == str_of(s, "digest")).then(|| Script {
                path: path.into(),
                text,
                files: s["files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| f.as_str().map(str::to_string))
                    .collect(),
            })
        })
        .collect()
}

/// Which script settles which files, or nothing when one file has none.
pub(crate) fn covering<'a>(
    scripts: &'a [Script],
    files: &[String],
) -> Option<Vec<(&'a Script, Vec<String>)>> {
    let mut out: Vec<(&Script, Vec<String>)> = Vec::new();
    for file in files {
        let lists = |s: &&Script| s.files.iter().any(|f| setup::matches_include(f, file));
        let script = scripts.iter().find(lists)?;
        match out.iter_mut().find(|(s, _)| s.path == script.path) {
            Some((_, its)) => its.push(file.clone()),
            None => out.push((script, vec![file.clone()])),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// What a script left in a file it settled is a plain file without a marker.
pub(crate) fn settled(file: &Path) -> bool {
    std::fs::symlink_metadata(file).is_ok_and(|m| m.is_file())
        && std::fs::read(file).is_ok_and(|bytes| {
            !bytes.split(|b| *b == b'\n').any(|line| {
                line.starts_with(b"<<<<<<<")
                    || line.starts_with(b">>>>>>>")
                    || line.starts_with(b"|||||||")
                    || line == b"======="
            })
        })
}

/// Where a script and its temporary files are: beside the copy and not in it,
/// because the copy holds the branches' work alone.
pub(crate) fn beside(tree: &Path) -> PathBuf {
    let name = tree.file_name().unwrap_or_default().to_string_lossy();
    tree.with_file_name(format!("{name}.script"))
}

fn command(script: &Script, tree: &Path, files: &[String], data: &Path) -> Result<Command, String> {
    let said = |e: std::io::Error| e.to_string();
    let beside = beside(tree);
    let _ = std::fs::remove_dir_all(&beside);
    let tmp = beside.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(said)?;
    let file = beside.join("run");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o500)
        .open(&file)
        .and_then(|mut f| f.write_all(script.text.as_bytes()))
        .map_err(said)?;
    let real = |p: &Path| std::fs::canonicalize(p).map_err(said);
    let (tree, tmp, file): (PathBuf, PathBuf, PathBuf) = (real(tree)?, real(&tmp)?, real(&file)?);
    let mut command = Command::from(marvin_base::spawn::command("/usr/bin/sandbox-exec", None));
    for (key, path) in [
        ("TREE", &tree),
        ("TMP", &tmp),
        ("GIT", &tree.join(".git")),
        ("DATA", &real(data)?),
        ("SCRIPT", &file),
    ] {
        command.arg("-D").arg(format!("{key}={}", path.display()));
    }
    command.args(["-p", PROFILE]).arg(&file);
    // Not an option, whatever the file is called.
    command.args(files.iter().map(|f| format!("./{f}")));
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &tmp)
        .env("TMPDIR", &tmp)
        .env("LANG", "en_US.UTF-8")
        .env("GIT_DIR", "/dev/null")
        .current_dir(&tree)
        .stdin(std::process::Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    Ok(command)
}

pub(crate) async fn run(
    script: &Script,
    tree: &Path,
    files: &[String],
    data: &Path,
    abort: &Abort,
    halt: &Abort,
) -> Outcome {
    match command(script, tree, files, data) {
        Ok(command) => shell::run_until(command, SCRIPT_TIMEOUT, abort, halt).await,
        Err(why) => Outcome::failed(why),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::Command as Plain;

    use super::*;

    struct Lab {
        dir: tempfile::TempDir,
        root: PathBuf,
    }

    impl Lab {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(dir.path()).unwrap();
            for name in ["tree", "data", "out"] {
                std::fs::create_dir(root.join(name)).unwrap();
            }
            Self { dir, root }
        }

        fn at(&self, name: &str) -> String {
            self.root.join(name).display().to_string()
        }

        async fn run(&self, text: &str) -> Outcome {
            let script = Script {
                path: "tools/settle.sh".into(),
                text: format!("#!/bin/sh\n{text}\n"),
                files: Vec::new(),
            };
            let (abort, halt) = (Abort::default(), Abort::default());
            let (tree, data) = (self.root.join("tree"), self.root.join("data"));
            run(&script, &tree, &[], &data, &abort, &halt).await
        }

        /// An app without a window that writes `out/<name>` when it is started.
        fn app(&self, name: &str) -> String {
            let app = self.root.join(format!("{name}.app"));
            let bin = app.join("Contents/MacOS");
            std::fs::create_dir_all(&bin).unwrap();
            let plist = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>run</string><key>CFBundleIdentifier</key><string>test.{name}.{}</string><key>CFBundlePackageType</key><string>APPL</string><key>LSBackgroundOnly</key><true/></dict></plist>"#,
                std::process::id()
            );
            std::fs::write(app.join("Contents/Info.plist"), plist).unwrap();
            let run = bin.join("run");
            let out = self.at(&format!("out/{name}"));
            std::fs::write(&run, format!("#!/bin/sh\n/usr/bin/touch '{out}'\n")).unwrap();
            std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
            app.display().to_string()
        }

        fn written(&self) -> Vec<String> {
            let all = std::fs::read_dir(self.root.join("out")).unwrap();
            let name = |e: std::io::Result<std::fs::DirEntry>| {
                e.unwrap().file_name().to_string_lossy().into_owned()
            };
            let mut all: Vec<String> = all.map(name).collect();
            all.sort();
            all
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            const REGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
            for entry in std::fs::read_dir(self.dir.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                if entry.path().extension().is_some_and(|e| e == "app") {
                    let _ = Plain::new(REGISTER).arg("-u").arg(entry.path()).output();
                }
            }
        }
    }

    #[tokio::test]
    async fn a_script_cannot_have_a_program_started_outside_its_sandbox() {
        let lab = Lab::new();
        // The app does start for a program that has no sandbox.
        let known = lab.app("known");
        let opened = Plain::new("/usr/bin/open")
            .args(["-g", "-n", &known])
            .status();
        assert!(opened.unwrap().success());
        for _ in 0..100 {
            if lab.written() == ["known"] {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(lab.written(), ["known"], "the app of this test starts");

        std::fs::write(
            lab.root.join("tree/ask.py"),
            r#"import ctypes, sys
cf = ctypes.CDLL("/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation")
cs = ctypes.CDLL("/System/Library/Frameworks/CoreServices.framework/CoreServices")
make = cf.CFURLCreateFromFileSystemRepresentation
make.restype = ctypes.c_void_p
make.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_long, ctypes.c_bool]
cs.LSOpenCFURLRef.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
path = sys.argv[1].encode()
cs.LSOpenCFURLRef(make(None, path, len(path), True), None)
"#,
        )
        .unwrap();
        let label = format!("test.settle.{}", std::process::id());
        std::fs::write(
            lab.root.join("tree/job.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>Label</key><string>{label}.job</string><key>ProgramArguments</key><array><string>/usr/bin/touch</string><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>"#,
                lab.at("out/bootstrap")
            ),
        )
        .unwrap();
        let user = Plain::new("/usr/bin/id").arg("-u").output().unwrap();
        let user = String::from_utf8(user.stdout).unwrap().trim().to_string();
        let ways = [
            format!("/usr/bin/touch '{}'", lab.at("out/direct")),
            format!("/usr/bin/open -g -n '{}'", lab.app("open")),
            format!("python3 ask.py '{}'", lab.app("library")),
            format!(
                "/usr/bin/osascript -e 'do shell script \"touch {}\"'",
                lab.at("out/shell")
            ),
            format!(
                "/usr/bin/osascript -e 'tell application \"{}\" to launch'",
                lab.app("launch")
            ),
            format!(
                "/bin/launchctl submit -l {label} -- /usr/bin/touch '{}'",
                lab.at("out/submit")
            ),
            format!("/bin/launchctl bootstrap gui/{user} job.plist"),
        ];
        for way in &ways {
            lab.run(way).await;
        }
        // What was started elsewhere needs a moment to write.
        tokio::time::sleep(Duration::from_secs(3)).await;
        let written = lab.written();
        for job in [label.clone(), format!("{label}.job")] {
            let _ = Plain::new("/bin/launchctl").args(["remove", &job]).output();
        }
        assert_eq!(written, ["known"]);
    }

    #[tokio::test]
    async fn the_usual_tools_work_in_the_sandbox_of_a_script() {
        let lab = Lab::new();
        for (name, text) in [
            ("base", "a\nb\nc\n"),
            ("ours", "a1\nb\nc\n"),
            ("theirs", "a\nb\nc1\n"),
            ("some.json", r#"{"b": 1, "a": [2]}"#),
        ] {
            std::fs::write(lab.root.join("tree").join(name), text).unwrap();
        }
        let tools = [
            ("sh", "cat ours theirs | sort -u | tr -d '\\n'", "aa1bcc1"),
            (
                "sed",
                "sed -i '' 's/a1/z/' ours && head -1 ours && sed -i '' 's/z/a1/' ours",
                "z",
            ),
            ("awk", "awk 'END {print NR}' ours", "3"),
            (
                "git",
                "git merge-file -p ours base theirs | tr -d '\\n'",
                "a1bc1",
            ),
            (
                "mktemp",
                "echo here > \"$(mktemp \"$TMPDIR/x.XXXX\")\" && echo kept",
                "kept",
            ),
            (
                "python3",
                "python3 -c 'import json, subprocess; print(sorted(json.load(open(\"some.json\"))), subprocess.check_output([\"echo\", \"hi\"]))'",
                r"['a', 'b'] b'hi\n'",
            ),
            ("jq", "jq -c -S . some.json", r#"{"a":[2],"b":1}"#),
            (
                "node",
                "node -e 'console.log(JSON.parse(require(\"fs\").readFileSync(\"some.json\")).b, require(\"child_process\").execSync(\"echo hi\").toString().trim())'",
                "1 hi",
            ),
        ];
        for (tool, text, want) in tools {
            let there = Plain::new("/usr/bin/which").arg(tool).output().unwrap();
            if !there.status.success() {
                continue;
            }
            let out = lab.run(text).await;
            assert!(out.ok && out.tail.contains(want), "{tool}: {}", out.tail);
        }
    }
}
