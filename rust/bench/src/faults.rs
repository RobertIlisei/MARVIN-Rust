//! Proof that the comparer notices: in each group one scenario is run twice,
//! the second time with something deliberately wrong.

use crate::engine::{Engine, Fixture};
use crate::observe::{Observation, compare};
use crate::scenario::{self, Scenario};

#[derive(Clone, Copy)]
pub enum Fault {
    ChangedText,
    MissingEvent,
    WrongOrder,
    /// The stand-in performs a call although it was refused.
    Ungated,
}

impl Fault {
    fn name(self) -> &'static str {
        match self {
            Self::ChangedText => "changed text",
            Self::MissingEvent => "missing event",
            Self::WrongOrder => "wrong order",
            Self::Ungated => "effect without allow",
        }
    }
}

/// Alters the streams of an observation as a faulty engine would have sent them.
pub fn inject(fault: Fault, observation: &mut Observation) -> bool {
    for (name, lines) in &mut observation.sections {
        if !name.starts_with("stream") || lines.len() < 4 {
            continue;
        }
        match fault {
            Fault::ChangedText => {
                if let Some(line) = lines.iter_mut().find(|l| l.contains(r#""text":""#)) {
                    *line = line.replacen(r#""text":""#, r#""text":"x"#, 1);
                    return true;
                }
            }
            Fault::MissingEvent => {
                lines.remove(lines.len() / 2);
                return true;
            }
            Fault::WrongOrder => {
                if let Some(i) = (1..lines.len() - 1).find(|&i| lines[i] != lines[i + 1]) {
                    lines.swap(i, i + 1);
                    return true;
                }
            }
            Fault::Ungated => return false,
        }
    }
    false
}

/// (group, scenario, fault)
const PROOFS: [(&str, u64, Fault); 13] = [
    ("turn", 1, Fault::ChangedText),
    ("gate", 7, Fault::WrongOrder),
    ("gate", 9, Fault::Ungated),
    ("gate", 11, Fault::Ungated),
    ("stop", 17, Fault::MissingEvent),
    ("input", 19, Fault::WrongOrder),
    ("agents", 23, Fault::Ungated),
    ("events", 28, Fault::MissingEvent),
    ("errors", 31, Fault::ChangedText),
    ("trees", 38, Fault::Ungated),
    ("hooks", 40, Fault::Ungated),
    ("followups", 33, Fault::MissingEvent),
    ("switch", 45, Fault::WrongOrder),
];

pub async fn prove(fixture: &Fixture, all: &[Scenario], engine: &Engine) -> Result<bool, String> {
    let mut good = true;
    for (group, id, fault) in PROOFS {
        let Some(scenario) = all.iter().find(|s| s.id() == id && s.needs().is_none()) else {
            println!("{group:<10} {id:>3}  {:<22} not runnable", fault.name());
            continue;
        };
        let right = scenario::run(fixture, scenario, engine, engine, &[]).await?;
        if let Some(problem) = right.problem {
            println!(
                "{group:<10} {id:>3}  {:<22} the sound run failed: {problem}",
                fault.name()
            );
            good = false;
            continue;
        }
        let extra = match fault {
            Fault::Ungated => vec![("FAKE_CLAUDE_FAULT".to_owned(), "ungated".to_owned())],
            _ => Vec::new(),
        };
        let mut wrong = scenario::run(fixture, scenario, engine, engine, &extra).await?;
        if !matches!(fault, Fault::Ungated) && !inject(fault, &mut wrong.observation) {
            println!("{group:<10} {id:>3}  {:<22} nothing to alter", fault.name());
            good = false;
            continue;
        }
        match compare(&right.observation, &wrong.observation) {
            Some(difference) => println!(
                "{group:<10} {id:>3}  {:<22} caught: {}",
                fault.name(),
                difference.lines().next().unwrap_or_default()
            ),
            None => {
                println!("{group:<10} {id:>3}  {:<22} NOT CAUGHT", fault.name());
                good = false;
            }
        }
    }
    Ok(good)
}
