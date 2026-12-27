//! The separate app: every turn, the user's and the engine's own, first asks
//! whether its folder is still this app's, since the normal MARVIN may have
//! taken it up since it was opened.

use std::path::Path;
use std::sync::Arc;

use marvin_turns::host::{BoxFuture, RunInput, RunResult, Runner, TurnHost};

use crate::guard::Guard;

pub struct Owned {
    pub runner: Arc<dyn Runner>,
    pub guard: Guard,
}

impl Runner for Owned {
    fn refusal(&self, cwd: &str, work_dir: Option<&str>) -> Option<String> {
        [Some(cwd), work_dir]
            .into_iter()
            .flatten()
            .filter(|folder| !folder.is_empty())
            .find_map(|folder| self.guard.refused(Path::new(folder)))
            .map(str::to_string)
    }

    fn run(&self, input: RunInput, host: Arc<dyn TurnHost>) -> BoxFuture<'_, RunResult> {
        self.runner.run(input, host)
    }
}
