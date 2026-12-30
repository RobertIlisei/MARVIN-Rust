//! A scenario file and one run of it on one engine. The format is described in
//! `rust/bench/README.md`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value, json};

use crate::engine::{Engine, Fixture, Running, USER_KEY, environment, leftovers};
use crate::observe::{self, Normaliser, Observation};

/// How long one wait inside a scenario may take.
const WAIT: Duration = Duration::from_secs(20);

pub struct Scenario {
    pub name: String,
    pub file: Value,
}

impl Scenario {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Self { name, file })
    }

    pub fn id(&self) -> u64 {
        self.file["id"].as_u64().unwrap_or_default()
    }

    pub fn group(&self) -> &str {
        self.file["group"].as_str().unwrap_or("other")
    }

    /// Why the scenario cannot run yet.
    pub fn needs(&self) -> Option<&str> {
        self.file["needs"].as_str()
    }

    pub fn timeout(&self) -> Duration {
        Duration::from_secs(self.file["timeout_s"].as_u64().unwrap_or(60))
    }
}

/// All scenarios of the folder, by number.
pub fn all(folder: &Path) -> Result<Vec<Scenario>, String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|e| e == "json") {
            found.push(Scenario::load(&path)?);
        }
    }
    found.sort_by_key(|s| (s.id(), s.name.clone()));
    Ok(found)
}

/// What the window sends with every request.
fn user() -> HeaderMap {
    HeaderMap::from_iter([(
        HeaderName::from_static("x-marvin-user-key"),
        HeaderValue::from_static(USER_KEY),
    )])
}

/// The tab ids a scenario writes as `$T1`, `$T2`, `$T3`.
const TABS: [(&str, &str); 3] = [
    ("$T1", "aaaaaaaa-0000-4000-8000-000000000001"),
    ("$T2", "bbbbbbbb-0000-4000-8000-000000000002"),
    ("$T3", "cccccccc-0000-4000-8000-000000000003"),
];

const DEFAULT_SETUP: &str = r#"
printf '[user]\n\tname = Bench\n\temail = bench@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n' >home/.gitconfig
printf '{"projects":[{"id":"bench","name":"bench","workDir":"%s/proj","createdAt":"2026-01-05T10:00:00.000Z","lastUsedAt":null}]}' "$PWD" >data/projects.json
cd proj
printf 'alpha\nbeta\ngamma\n' >a.txt
printf '# Bench\n\nAn invented project.\n' >README.md
printf '.marvin/\ngraphify-out/\n' >.gitignore
git init -q
git add -A
git commit -q -m first
cd ..
"#;

#[derive(Default)]
struct Received {
    head: String,
    events: Vec<(String, String)>,
    /// The body of an answer that is not a stream.
    body: String,
    done: bool,
}

type Stream = Arc<Mutex<Received>>;

fn held(stream: &Stream) -> std::sync::MutexGuard<'_, Received> {
    stream.lock().unwrap_or_else(PoisonError::into_inner)
}

fn frames(buffer: &mut String, out: &mut Vec<(String, String)>) {
    while let Some(end) = buffer.find("\n\n") {
        let frame: String = buffer.drain(..end + 2).collect();
        let mut name = String::new();
        let mut data = Vec::new();
        for line in frame.lines() {
            if let Some(v) = line.strip_prefix("event: ") {
                name = v.into();
            } else if let Some(v) = line.strip_prefix("data: ") {
                data.push(v);
            }
        }
        if !name.is_empty() || !data.is_empty() {
            out.push((name, data.join("\n")));
        }
    }
}

struct Run<'a> {
    fixture: &'a Fixture,
    engine: &'a Engine,
    other: &'a Engine,
    extra: Vec<(String, String)>,
    running: Option<Running>,
    ports: Vec<u16>,
    client: reqwest::Client,
    streams: Vec<(String, Stream)>,
    answers: HashMap<String, Value>,
    http: Vec<String>,
    records: Vec<(String, Vec<String>)>,
}

impl Run<'_> {
    fn start(&mut self, engine: &Engine) -> Result<(), String> {
        let running = Running::start(self.fixture, engine, &self.extra)?;
        self.ports.push(running.port);
        self.running = Some(running);
        Ok(())
    }

    fn url(&self, path: &str) -> Result<String, String> {
        let port = self.running.as_ref().ok_or("no engine is running")?.port;
        Ok(format!("http://127.0.0.1:{port}{path}"))
    }

    fn stream(&self, name: &str) -> Result<Stream, String> {
        self.streams
            .iter()
            .find(|s| s.0 == name)
            .map(|s| s.1.clone())
            .ok_or_else(|| format!("no stream `{name}`"))
    }

    /// Replaces `$T1`, `$PROJ`, `$ROOT` and `${source:event:field.path}`.
    fn fill(&self, value: &Value) -> Result<Value, String> {
        Ok(match value {
            Value::String(s) => {
                let mut s = s.clone();
                for (name, id) in TABS {
                    s = s.replace(name, id);
                }
                let root = self.fixture.run().display().to_string();
                s = s.replace("$PROJ", &format!("{root}/proj"));
                s = s.replace("$ROOT", &root);
                while let Some(start) = s.find("${") {
                    let end = s[start..].find('}').ok_or("an open `${`")? + start;
                    let found = self.lookup(&s[start + 2..end])?;
                    if start == 0 && end + 1 == s.len() {
                        return Ok(found);
                    }
                    let text = found
                        .as_str()
                        .map_or_else(|| found.to_string(), str::to_owned);
                    s.replace_range(start..=end, &text);
                }
                Value::String(s)
            }
            Value::Array(a) => {
                Value::Array(a.iter().map(|v| self.fill(v)).collect::<Result<_, _>>()?)
            }
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| Ok((k.clone(), self.fill(v)?)))
                    .collect::<Result<Map<_, _>, String>>()?,
            ),
            other => other.clone(),
        })
    }

    fn lookup(&self, reference: &str) -> Result<Value, String> {
        let mut parts = reference.splitn(3, ':');
        let (source, event, path) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let data = if event.is_empty() {
            self.answers.get(source).cloned()
        } else {
            self.stream(source).ok().and_then(|s| {
                held(&s)
                    .events
                    .iter()
                    .find(|e| e.0 == event)
                    .and_then(|e| serde_json::from_str(&e.1).ok())
            })
        };
        let pointer = format!("/{}", path.replace('.', "/"));
        data.and_then(|d| d.pointer(&pointer).cloned())
            .ok_or_else(|| format!("nothing at ${{{reference}}}"))
    }

    async fn open(&mut self, name: &str, request: reqwest::RequestBuilder) -> Result<(), String> {
        let mut response = tokio::time::timeout(WAIT, request.send())
            .await
            .map_err(|_| format!("`{name}` got no answer"))?
            .map_err(|e| e.to_string())?;
        let kind = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let stream: Stream = Arc::default();
        held(&stream).head = format!("status {} {kind}", response.status().as_u16());
        self.streams.push((name.to_owned(), stream.clone()));
        let events = kind.starts_with("text/event-stream");
        tokio::spawn(async move {
            let mut bytes = Vec::new();
            let mut buffer = String::new();
            while let Ok(Some(chunk)) = response.chunk().await {
                bytes.extend_from_slice(&chunk);
                // Only whole characters are moved on.
                let whole = match std::str::from_utf8(&bytes) {
                    Ok(_) => bytes.len(),
                    Err(e) => e.valid_up_to(),
                };
                buffer.push_str(&String::from_utf8_lossy(
                    &bytes.drain(..whole).collect::<Vec<_>>(),
                ));
                if events {
                    frames(&mut buffer, &mut held(&stream).events);
                }
            }
            let mut done = held(&stream);
            done.body = buffer;
            done.done = true;
        });
        Ok(())
    }

    async fn until(&self, what: String, mut ready: impl FnMut() -> bool) -> Result<(), String> {
        let start = Instant::now();
        while !ready() {
            if start.elapsed() > WAIT {
                return Err(format!("waited 20 s for {what}"));
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        Ok(())
    }

    async fn step(&mut self, raw: &Value) -> Result<(), String> {
        let step = self.fill(raw)?;
        let run = self.fixture.run();
        let text = |key: &str| step[key].as_str().map(str::to_owned);
        if let Some(name) = text("chat") {
            let mut body = json!({"message": step["message"], "cwd": run.join("proj").display().to_string(),
                "projectId": "bench", "marvinSessionId": step.get("tab").cloned().unwrap_or_else(|| TABS[0].1.into()),
                "tree": "shared", "personality": "neutral"});
            for (key, value) in step["body"].as_object().into_iter().flatten() {
                body[key] = value.clone();
            }
            let request = self
                .client
                .post(self.url("/api/chat")?)
                .header("x-marvin-client", "1")
                .header("content-type", "application/json")
                .body(body.to_string());
            self.open(&name, request).await?;
        } else if let Some(name) = text("listen") {
            let path = text("path").ok_or("`listen` needs a path")?;
            let request = self
                .client
                .get(self.url(&path)?)
                .header("x-marvin-client", "1");
            self.open(&name, request).await?;
        } else if let Some(line) = text("http") {
            let (method, path) = line.split_once(' ').ok_or("`http` is `METHOD /path`")?;
            let method =
                reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
            let mut request = self
                .client
                .request(method, self.url(path)?)
                .header("x-marvin-client", "1");
            if let Some(body) = step.get("body") {
                request = request
                    .header("content-type", "application/json")
                    .body(body.to_string());
            }
            if let Some(file) = text("token_header") {
                let token =
                    std::fs::read_to_string(run.join(&file)).map_err(|e| format!("{file}: {e}"))?;
                request = request.header("x-marvin-supervisor-token", token.trim().to_owned());
            }
            let response = tokio::time::timeout(WAIT, request.send())
                .await
                .map_err(|_| format!("`{line}` got no answer"))?
                .map_err(|e| e.to_string())?;
            let status = response.status().as_u16();
            let kind = response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let body = response.bytes().await.map_err(|e| e.to_string())?;
            let body = String::from_utf8_lossy(&body);
            self.http.push(format!("{line} -> {status} {kind} {body}"));
            if let Some(name) = text("as") {
                self.answers
                    .insert(name, serde_json::from_str(&body).unwrap_or(Value::Null));
            }
            answer_holds(&step, status, &body).map_err(|why| format!("`{line}` {why}"))?;
        } else if let Some(name) = text("wait") {
            let stream = self.stream(&name)?;
            let event = text("event").unwrap_or_default();
            let contains = text("contains").unwrap_or_default();
            let count = step["count"].as_u64().unwrap_or(1);
            self.until(format!("{count} `{event}` {contains} on `{name}`"), || {
                let received = held(&stream);
                let found = received
                    .events
                    .iter()
                    .filter(|e| {
                        (event.is_empty() || e.0 == event)
                            && (e.0.contains(&contains) || e.1.contains(&contains))
                    })
                    .count();
                u64::try_from(found).is_ok_and(|f| f >= count)
            })
            .await?;
        } else if let Some(name) = text("wait_end") {
            let stream = self.stream(&name)?;
            self.until(format!("the end of `{name}`"), || held(&stream).done)
                .await?;
        } else if let Some(name) = text("wait_mark") {
            let path = run.join("marks").join(&name);
            self.until(format!("the mark `{name}`"), || path.exists())
                .await?;
        } else if let Some(name) = text("mark") {
            std::fs::write(run.join("marks").join(name), "").map_err(|e| e.to_string())?;
        } else if let Some(file) = text("wait_file") {
            let path = run.join(&file);
            let contains = text("contains").unwrap_or_default();
            self.until(format!("`{contains}` in {file}"), || {
                std::fs::read_to_string(&path).is_ok_and(|t| t.contains(&contains))
            })
            .await?;
        } else if let Some(ms) = step["sleep_ms"].as_u64() {
            tokio::time::sleep(Duration::from_millis(ms)).await;
        } else if let Some(name) = text("record") {
            let script = text("sh").ok_or("`record` needs `sh`")?;
            let out = shell(self.fixture, &script)?;
            self.records
                .push((name, out.lines().map(str::to_owned).collect()));
        } else if let Some(script) = text("sh") {
            shell(self.fixture, &script)?;
        } else if let Some(how) = text("stop_engine") {
            self.running
                .take()
                .ok_or("no engine to stop")?
                .stop(how == "kill");
        } else if let Some(which) = text("start_engine") {
            let engine = if which == "other" {
                self.other
            } else {
                self.engine
            };
            let engine = engine.clone();
            self.start(&engine)?;
        } else {
            return Err(format!("an unknown step: {step}"));
        }
        Ok(())
    }

    /// Waits until nothing under the data folder and the project changes.
    async fn settle(&self) {
        let start = Instant::now();
        let mut last = String::new();
        let mut since = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            let now = sizes(&self.fixture.run().join("data"))
                + &sizes(&self.fixture.run().join("proj"))
                + &sizes(&self.fixture.run().join("log"));
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() > Duration::from_millis(600) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn observation(&self, free: &[String]) -> Result<Observation, String> {
        let mut observation = Observation::default();
        for (name, stream) in &self.streams {
            let received = held(stream);
            let mut lines = vec![received.head.clone()];
            // Events whose place is not fixed (the plan's O5 and O9) go last.
            let is_free = |line: &str| free.iter().any(|f| line.contains(f.as_str()));
            let shown: Vec<String> = received
                .events
                .iter()
                .map(|(name, data)| observe::event(name, data))
                .collect();
            lines.extend(shown.iter().filter(|l| !is_free(l)).cloned());
            let mut last: Vec<String> = shown.into_iter().filter(|l| is_free(l)).collect();
            last.sort();
            lines.extend(last);
            if !received.body.trim().is_empty() {
                lines.push(format!("body {}", received.body));
            }
            observation.push(format!("stream {name}"), lines);
        }
        if !self.http.is_empty() {
            observation.push("http", self.http.clone());
        }
        for (name, lines) in &self.records {
            observation.push(format!("record {name}"), lines.clone());
        }
        let logs = self.fixture.run().join("log");
        let mut names: Vec<PathBuf> = std::fs::read_dir(logs)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .collect();
        names.sort();
        for path in names {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let (ordered, loose) = observe::program(&text);
            observation.push(format!("program {name}"), ordered);
            observation.push(format!("program {name} requests"), loose);
        }
        observe::files(self.fixture, &mut observation);
        for (name, lines) in &mut observation.sections {
            if name.ends_with(".jsonl") {
                // The same rule in a transcript as on the stream.
                lines.sort_by_key(|l| free.iter().any(|f| l.contains(f.as_str())));
            }
        }
        Ok(observation)
    }
}

fn sizes(folder: &Path) -> String {
    let mut out = String::new();
    if let Ok(entries) = std::fs::read_dir(folder) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            match path.symlink_metadata() {
                Ok(m) if m.is_dir() => out += &sizes(&path),
                Ok(m) => out += &format!("{}:{};", path.display(), m.len()),
                Err(_) => {}
            }
        }
    }
    out
}

/// What an `http` step says its own answer is: another step's answer cannot
/// meet it, as it can an entry of `expect`.
fn answer_holds(step: &Value, status: u16, body: &str) -> Result<(), String> {
    let texts = |key: &str| match &step[key] {
        Value::String(one) => vec![one.clone()],
        Value::Array(many) => many
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    };
    let said = || {
        format!(
            "answered {status} {}",
            body.chars().take(200).collect::<String>()
        )
    };
    if step["status"]
        .as_u64()
        .is_some_and(|w| w != u64::from(status))
    {
        return Err(format!("was to answer {}, {}", step["status"], said()));
    }
    if let Some(text) = texts("contains")
        .iter()
        .find(|t| !body.contains(t.as_str()))
    {
        return Err(format!("was to hold `{text}`, {}", said()));
    }
    if let Some(text) = texts("lacks").iter().find(|t| body.contains(t.as_str())) {
        return Err(format!("was not to hold `{text}`, {}", said()));
    }
    Ok(())
}

fn shell(fixture: &Fixture, script: &str) -> Result<String, String> {
    let out = Command::new("/bin/sh")
        .args(["-ec", script])
        .current_dir(fixture.run())
        .env_clear()
        .envs(environment(fixture))
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "a setup command failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ))
    }
}

/// What the scenario says must, and must not, be there: two runs that are equal
/// and both wrong would otherwise pass.
fn expectations(file: &Value, observation: &Observation) -> Result<(), String> {
    let found = |pair: &Value| {
        let section = pair[0].as_str().unwrap_or_default();
        let text = pair[1].as_str().unwrap_or_default();
        observation.sections.iter().any(|(name, lines)| {
            name.starts_with(section) && (text.is_empty() || lines.iter().any(|l| l.contains(text)))
        })
    };
    for pair in file["expect"].as_array().into_iter().flatten() {
        if !found(pair) {
            return Err(format!("expected {pair}, not there"));
        }
    }
    for pair in file["absent"].as_array().into_iter().flatten() {
        if found(pair) {
            return Err(format!("expected no {pair}, but it is there"));
        }
    }
    for (name, lines) in &observation.sections {
        if let Some(line) = lines.iter().find(|l| l.starts_with("refused ")) {
            return Err(format!("the stand-in would not guess [{name}]: {line}"));
        }
    }
    Ok(())
}

pub struct Outcome {
    pub observation: Observation,
    /// The run did not reach the end, or did not hold what the file expects.
    pub problem: Option<String>,
}

/// One run of `scenario` on `engine`, in a fresh fixture.
pub async fn run(
    fixture: &Fixture,
    scenario: &Scenario,
    engine: &Engine,
    other: &Engine,
    extra: &[(String, String)],
) -> Result<Outcome, String> {
    let file = &scenario.file;
    fixture.clean()?;
    let mut all_env: Vec<(String, String)> = file["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
        .collect();
    all_env.extend_from_slice(extra);
    shell(fixture, DEFAULT_SETUP)?;
    for command in file["setup"].as_array().into_iter().flatten() {
        shell(fixture, command.as_str().unwrap_or_default())?;
    }
    std::fs::write(
        fixture.run().join("script.json"),
        file["program"].to_string(),
    )
    .map_err(|e| e.to_string())?;
    let mut state = Run {
        fixture,
        engine,
        other,
        extra: all_env,
        running: None,
        ports: Vec::new(),
        client: reqwest::Client::builder()
            .no_proxy()
            .default_headers(user())
            .build()
            .map_err(|e| e.to_string())?,
        streams: Vec::new(),
        answers: HashMap::new(),
        http: Vec::new(),
        records: Vec::new(),
    };
    state.start(engine)?;
    let steps = file["steps"].as_array().cloned().unwrap_or_default();
    let played = tokio::time::timeout(scenario.timeout(), async {
        for (number, step) in steps.iter().enumerate() {
            state
                .step(step)
                .await
                .map_err(|e| format!("step {}: {e}", number + 1))?;
        }
        state.settle().await;
        Ok::<(), String>(())
    })
    .await
    .unwrap_or_else(|_| Err("over the time limit".into()));
    if let Some(running) = state.running.take() {
        running.stop(false);
    }
    // Whatever the engine's end left open has ended now.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let left = leftovers(fixture);
    let free: Vec<String> = ["marvin.context.baseline"]
        .into_iter()
        .map(str::to_owned)
        .chain(
            file["free"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f.as_str().map(str::to_owned)),
        )
        .collect();
    let mut observation = state.observation(&free)?;
    let mut problem = played
        .err()
        .or_else(|| expectations(file, &observation).err());
    if !left.is_empty() && file["leaves_processes"] != true {
        problem.get_or_insert_with(|| format!("processes were left running: {left:?}"));
    }
    Normaliser::new(fixture, &state.ports)?.apply(&mut observation);
    Ok(Outcome {
        observation,
        problem,
    })
}
