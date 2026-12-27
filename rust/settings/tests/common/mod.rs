//! A fake home, data folder, keychain and network. Nothing here reads the
//! environment of the test process.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use marvin_settings::auth::Secret;
use marvin_settings::brief::Sessions;
use marvin_settings::{Cache, Ctx, Http, HttpError, Keychain};
use serde_json::{Value, json};

pub struct FakeKeychain(pub Mutex<Option<String>>);

impl Keychain for FakeKeychain {
    fn read(&self) -> Option<Secret> {
        self.0.lock().unwrap().clone().map(Secret::new)
    }
}

type Answer = Result<(u16, Vec<u8>), HttpError>;

/// A url and the headers sent to it.
pub type Asked = (String, Vec<(String, String)>);

#[derive(Default)]
pub struct FakeHttp {
    pub answers: Mutex<Vec<(String, Answer)>>,
    /// `(url, headers)` of every request.
    pub asked: Mutex<Vec<Asked>>,
}

impl FakeHttp {
    pub fn answer(&self, url_part: &str, status: u16, body: Value) {
        let body = serde_json::to_vec(&body).unwrap();
        self.answers
            .lock()
            .unwrap()
            .push((url_part.into(), Ok((status, body))));
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str, headers: &[(&'static str, Secret)], _: u64) -> Answer {
        let headers = headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.expose().to_string()))
            .collect();
        self.asked.lock().unwrap().push((url.into(), headers));
        let answers = self.answers.lock().unwrap();
        answers
            .iter()
            .find(|(part, _)| url.contains(part.as_str()))
            .map_or(Err(HttpError::Failed), |(_, a)| a.clone())
    }
}

#[derive(Default)]
pub struct FakeSessions(pub Mutex<HashMap<String, Value>>);

impl FakeSessions {
    pub fn set(&self, session: &str, meta: Value) {
        self.0.lock().unwrap().insert(session.into(), meta);
    }
    pub fn get(&self, session: &str) -> Value {
        self.0
            .lock()
            .unwrap()
            .get(session)
            .cloned()
            .unwrap_or(Value::Null)
    }
}

impl Sessions for FakeSessions {
    fn read_meta(&self, _: &str, session: &str) -> Option<Value> {
        self.0.lock().unwrap().get(session).cloned()
    }
    fn update_meta(&self, _: &str, session: &str, patch: Value) -> bool {
        let mut all = self.0.lock().unwrap();
        let Some(meta) = all.get_mut(session).and_then(Value::as_object_mut) else {
            return false;
        };
        for (k, v) in patch.as_object().unwrap() {
            meta.insert(k.clone(), v.clone());
        }
        true
    }
}

pub struct Fixture {
    pub root: tempfile::TempDir,
    pub home: PathBuf,
    pub data: PathBuf,
    pub env: HashMap<String, String>,
    pub keychain: FakeKeychain,
    pub http: FakeHttp,
    pub cache: Cache,
    pub macos: bool,
}

impl Fixture {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(root.path()).unwrap();
        let home = base.join("home");
        let data = base.join("data");
        for dir in [&home, &data, &base.join("tmp")] {
            fs::create_dir_all(dir).unwrap();
        }
        let mut env = HashMap::new();
        for (k, v) in [
            ("HOME", home.to_str().unwrap()),
            ("MARVIN_DATA_DIR", data.to_str().unwrap()),
            ("TMPDIR", base.join("tmp").to_str().unwrap()),
            ("PATH", "/usr/bin:/bin:/opt/homebrew/bin"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ] {
            env.insert(k.to_string(), v.to_string());
        }
        Fixture {
            root,
            home,
            data,
            env,
            keychain: FakeKeychain(Mutex::new(None)),
            http: FakeHttp::default(),
            cache: Cache::default(),
            macos: true,
        }
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            data_dir: &self.data,
            home: &self.home,
            cwd: &self.home,
            env: &self.env,
            macos: self.macos,
            keychain: &self.keychain,
            http: &self.http,
            cache: &self.cache,
        }
    }

    pub fn base(&self) -> PathBuf {
        self.home.parent().unwrap().to_path_buf()
    }

    pub fn set(&mut self, key: &str, value: &str) {
        self.env.insert(key.into(), value.into());
    }

    pub fn tmp_entries(&self) -> usize {
        fs::read_dir(self.base().join("tmp")).unwrap().count()
    }

    /// A project folder registered in the data folder.
    pub fn project(&self, name: &str) -> PathBuf {
        let dir = self.base().join(name);
        fs::create_dir_all(&dir).unwrap();
        let path = self.data.join("projects.json");
        let mut file: Value = fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| json!({ "version": 1, "projects": [] }));
        file["projects"].as_array_mut().unwrap().push(json!({
            "id": name, "name": name, "workDir": dir, "createdAt": "2026-01-01T00:00:00.000Z",
            "lastUsedAt": "2026-01-01T00:00:00.000Z",
        }));
        write(&path, &file.to_string());
        dir
    }

    /// A local git repository with these files and links.
    pub fn repo(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.base().join("repos").join(name);
        fs::create_dir_all(&dir).unwrap();
        for (path, text) in files {
            write(&dir.join(path), text);
        }
        self.git(&dir, &["init", "-q", "-b", "main"]);
        self.commit(&dir);
        dir
    }

    pub fn commit(&self, repo: &Path) {
        self.git(repo, &["add", "-A"]);
        self.git(repo, &["commit", "-qm", "x", "--allow-empty"]);
    }

    pub fn git(&self, dir: &Path, args: &[&str]) {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(&self.env)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    pub fn skill(&self, dir: &Path, name: &str, frontmatter: &str) {
        write(
            &dir.join(name).join("SKILL.md"),
            &format!("---\n{frontmatter}\n---\n\nbody\n"),
        );
    }
}

pub fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

pub fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

pub fn read_json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap()
}

pub fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// `git clone` takes a folder or a `file://` URL.
pub fn url(repo: &Path) -> String {
    format!("file://{}", repo.display())
}
