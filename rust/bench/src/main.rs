//! `marvin-bench`: runs scenarios on two engines and compares what they left.
//!
//!   marvin-bench prepare                 copy the built original into the fixture
//!   marvin-bench run <n|group|all>       each scenario on two engines, then compare
//!       --engine <spec.json>             the first engine (default: the original)
//!       --against <spec.json>            the second (default: the first again)
//!       --part 2/3                       the second third of the list
//!       --show <folder>                  write both observations there
//!   marvin-bench faults                  a deliberate fault in each group must be caught
//!   marvin-bench list                    the scenarios and what they need
//!   marvin-bench clean                   remove the fixture

// A test tool in one thread: how it starts a program does not matter.
#![allow(clippy::disallowed_methods)]

mod engine;
mod faults;
mod observe;
mod scenario;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use engine::{Engine, Fixture};
use observe::Observation;
use scenario::Scenario;

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("scenarios")
}

struct Options {
    positional: Vec<String>,
    named: Vec<(String, String)>,
}

impl Options {
    fn read() -> Self {
        let mut arguments = std::env::args().skip(1);
        let mut options = Self {
            positional: Vec::new(),
            named: Vec::new(),
        };
        while let Some(a) = arguments.next() {
            match a.strip_prefix("--") {
                Some(name) => options
                    .named
                    .push((name.to_owned(), arguments.next().unwrap_or_default())),
                None => options.positional.push(a),
            }
        }
        options
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.named
            .iter()
            .find(|n| n.0 == name)
            .map(|n| n.1.as_str())
    }
}

fn engines(fixture: &Fixture, options: &Options) -> Result<(Engine, Engine), String> {
    let first = match options.get("engine") {
        Some(path) => Engine::from_file(Path::new(path))?,
        None => Engine::original(fixture)?,
    };
    let second = match options.get("against") {
        Some(path) => Engine::from_file(Path::new(path))?,
        None => first.clone(),
    };
    Ok((first, second))
}

fn selected(all: Vec<Scenario>, what: &str, part: Option<&str>) -> Result<Vec<Scenario>, String> {
    let chosen: Vec<Scenario> = all
        .into_iter()
        .filter(|s| {
            what == "all" || s.group() == what || what.split(',').any(|w| match w.split_once('-') {
                Some((a, b)) => {
                    matches!((a.parse(), b.parse()), (Ok(a), Ok(b)) if (a..=b).contains(&s.id()))
                }
                None => w.parse() == Ok(s.id()),
            })
        })
        .collect();
    let Some(part) = part else { return Ok(chosen) };
    let (n, of) = part
        .split_once('/')
        .and_then(|(n, of)| Some((n.parse::<usize>().ok()?, of.parse::<usize>().ok()?)))
        .filter(|(n, of)| *n >= 1 && n <= of)
        .ok_or("--part is like 2/3")?;
    let size = chosen.len().div_ceil(of);
    Ok(chosen.into_iter().skip((n - 1) * size).take(size).collect())
}

fn write(folder: &str, scenario: &str, run: &str, observation: &Observation) {
    let text: String = observation
        .sections
        .iter()
        .map(|(name, lines)| format!("== {name}\n{}\n", lines.join("\n")))
        .collect();
    let _ = std::fs::create_dir_all(folder);
    let _ = std::fs::write(
        Path::new(folder).join(format!("{scenario}.{run}.txt")),
        text,
    );
}

async fn run_all(fixture: &Fixture, options: &Options) -> Result<bool, String> {
    let what = options.positional.get(1).map_or("all", String::as_str);
    let chosen = selected(scenario::all(&folder())?, what, options.get("part"))?;
    if chosen.is_empty() {
        return Err(format!("no scenario matches {what}"));
    }
    let (first, second) = engines(fixture, options)?;
    let mut table = Vec::new();
    let mut good = true;
    let all = Instant::now();
    for scenario in &chosen {
        let start = Instant::now();
        let (verdict, detail) = if let Some(needs) = scenario.needs() {
            ("SKIP", needs.to_owned())
        } else {
            match twice(fixture, scenario, &first, &second, options).await {
                Ok(None) => ("equal", String::new()),
                Ok(Some(detail)) => ("DIFF", detail),
                Err(detail) => match scenario.known_fail() {
                    Some(why) if detail.contains("expected") => {
                        ("KNOWN", format!("fails as known: {why}"))
                    }
                    _ => ("ERROR", detail),
                },
            }
        };
        good &= matches!(verdict, "equal" | "SKIP" | "KNOWN");
        let row = format!(
            "{:>3}  {:<36} {verdict:<6} {:>5.1} s",
            scenario.id(),
            scenario
                .name
                .trim_start_matches(|c: char| c.is_ascii_digit() || c == '-'),
            start.elapsed().as_secs_f32()
        );
        println!("{row}");
        if !detail.is_empty() {
            println!("     {}", detail.replace('\n', "\n     "));
        }
        table.push((verdict, row));
    }
    let count = |v: &str| table.iter().filter(|t| t.0 == v).count();
    println!(
        "\n{} scenarios, {} equal, {} different, {} failed, {} skipped, {} known failures, {:.0} s ({} against {})",
        table.len(),
        count("equal"),
        count("DIFF"),
        count("ERROR"),
        count("SKIP"),
        count("KNOWN"),
        all.elapsed().as_secs_f32(),
        first.name,
        second.name
    );
    Ok(good)
}

/// Runs on both engines; the first difference, if there is one.
async fn twice(
    fixture: &Fixture,
    scenario: &Scenario,
    first: &Engine,
    second: &Engine,
    options: &Options,
) -> Result<Option<String>, String> {
    // Scenarios 45 and 46 change engine within a run: each side starts on its own.
    let a = scenario::run(fixture, scenario, first, second, &[]).await?;
    let b = scenario::run(fixture, scenario, second, first, &[]).await?;
    if let Some(folder) = options.get("show") {
        write(folder, &scenario.name, "first", &a.observation);
        write(folder, &scenario.name, "second", &b.observation);
    }
    if let Some(problem) = a.problem {
        return Err(format!("first run: {problem}"));
    }
    if let Some(problem) = b.problem {
        return Err(format!("second run: {problem}"));
    }
    Ok(observe::compare(&a.observation, &b.observation))
}

async fn command(options: Options) -> Result<bool, String> {
    let fixture = Fixture::new()?;
    match options.positional.first().map(String::as_str) {
        Some("prepare") => {
            let repo = std::env::var("MARVIN_BENCH_ORIGINAL").map_or_else(
                |_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
                PathBuf::from,
            );
            let repo = repo.canonicalize().map_err(|e| e.to_string())?;
            engine::prepare(&fixture, &repo)?;
            println!("the original is ready in {}", fixture.root.display());
            Ok(true)
        }
        Some("run") => run_all(&fixture, &options).await,
        Some("faults") => {
            let (first, _) = engines(&fixture, &options)?;
            faults::prove(&fixture, &scenario::all(&folder())?, &first).await
        }
        Some("list") => {
            for s in scenario::all(&folder())? {
                println!(
                    "{:>3}  {:<10} {:<36} {}",
                    s.id(),
                    s.group(),
                    s.name,
                    s.needs().unwrap_or("")
                );
            }
            Ok(true)
        }
        Some("clean") => fixture.remove().map(|()| true),
        _ => Err("use: prepare | run <what> | faults | list | clean".into()),
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    match command(Options::read()).await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(why) => {
            eprintln!("marvin-bench: {why}");
            ExitCode::from(2)
        }
    }
}
