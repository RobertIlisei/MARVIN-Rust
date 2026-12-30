//! Programs a tab started that take more memory than the user allows
//! (ADR-0152). Said once each, and ended only when the user switched that on.

use marvin_turns::reaper::{self, Program};
use serde_json::{Value, json};

use crate::Supervisor;
use crate::inbox::Draft;
use crate::util::{lock, warn};

const GB: f64 = (1u64 << 30) as f64;

impl Supervisor {
    /// Looks at every program of every tab of this engine. Reads the process
    /// list, and waits for a program that it ends: not for the async threads.
    pub fn look_at_programs(&self) {
        let limits = self.followups.machine.limits();
        if limits.is_ok_and(|l| l.max_program_gb.is_some()) {
            self.hold_to_limit(reaper::tab_programs(&self.followups.jobs.leaders()));
        }
    }

    /// What was found, or why nobody knows how large the programs are.
    pub fn hold_to_limit(&self, found: Result<Vec<Program>, String>) {
        let Ok(limits) = self.followups.machine.limits() else {
            return;
        };
        let Some(most) = limits.max_program_gb else {
            return;
        };
        *lock(&self.programs_error) = found.as_ref().err().cloned();
        for program in found.unwrap_or_default() {
            if program.bytes as f64 <= most * GB {
                continue;
            }
            let new = lock(&self.told_programs).insert(program.key());
            if limits.stop_programs {
                let ended = program.stop(reaper::TERM_WAIT);
                // One that cannot be ended is news once, not at every look.
                if ended || new {
                    self.say_program(&program, most, Some(ended));
                }
            } else if new {
                self.say_program(&program, most, None);
            }
        }
    }

    fn say_program(&self, p: &Program, most: f64, ended: Option<bool>) {
        let project = p.tab.project.as_str();
        let size = p.bytes as f64 / GB;
        let what = format!(
            "The program {} (process {}) of a tab takes {size:.1} GB with all it started; your limit is {most} GB.",
            p.name(),
            p.pid()
        );
        let then = match ended {
            None => "It still runs. Stop it in the tab, or let MARVIN end such programs.",
            Some(true) => "MARVIN ended it, with all it started, because you switched that on.",
            Some(false) => "MARVIN tried to end it, and it was gone or could not be ended.",
        };
        self.followups.ledger.append(
            project,
            &json!({"kind": "control", "verb": "machine.program", "by": "marvin", "tab": p.tab.session, "wakeId": null,
                "reason": format!("{what} {then}"), "reasonCode": if ended == Some(true) { "ended" } else { "seen" }}),
        );
        let because = json!({"code": "human-only", "label": "A program is over your memory limit", "rule": "ADR-0152"});
        let mut draft = Draft::new(Some(&p.tab.session), "queue", because, "shadow");
        draft.queue = json!({"kind": "program", "text": [what, then]});
        draft.dedupe_key = Some(format!("program:{}:{}", p.key(), ended.is_some()));
        if let Err(why) = self.add_inbox_item(project, draft) {
            warn(&format!("[supervisor] card not saved: {why}"));
        }
    }

    /// The limits of the Mac, how it is now, and why nothing starts.
    pub fn machine_view(&self) -> Value {
        let machine = &self.followups.machine;
        let limits = machine.limits();
        let now = machine.reading().map(|r| {
            json!({"freeMemoryPct": r.free_memory_pct, "swapGb": r.swap_gb,
                "freeDiskGb": r.free_disk_gb, "loadPerCore": r.load_per_core()})
        });
        let limited = limits.as_ref().is_ok_and(|l| l.max_program_gb.is_some());
        let unread = lock(&self.programs_error).clone().filter(|_| limited);
        let unread = unread.map(|why| {
            format!("What the tabs' programs take could not be read, so your limit holds none of them: {why}")
        });
        json!({"limits": limits.as_ref().ok().map(|l| l.to_json()), "error": limits.err(),
            "now": now, "held": machine.hold(), "programsError": unread})
    }
}
