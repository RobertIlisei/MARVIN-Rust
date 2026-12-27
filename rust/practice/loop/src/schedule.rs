//! The nightly run: once a local day per project, at the configured hour.
//!
//! The day is claimed in the store, so a restart or a second engine does not
//! run it again; an hour slept through is not made up.

use std::fs;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use marvin_base::{file_lock, fsx, js, tz};

use crate::Store;
use crate::run::RunOptions;

const TICK: Duration = Duration::from_secs(60);
const HOUR_MS: i64 = 3_600_000;

/// The local date and hour of an instant.
pub fn local(now_ms: i64) -> (String, u32) {
    // The offset is found from the inverse the base crate has.
    let mut wall = now_ms;
    for _ in 0..3 {
        wall += now_ms - tz::utc_of_local(wall);
    }
    let iso = js::iso(wall);
    let day = iso.get(..10).unwrap_or_default().to_string();
    let hour = (wall.rem_euclid(24 * HOUR_MS) / HOUR_MS) as u32;
    (day, hour)
}

impl Store {
    /// True once per project and day, whoever asks.
    pub fn claim_day(&self, project_id: &str, day: &str) -> io::Result<bool> {
        let Some(ledger) = self.ledger_path(project_id) else {
            return Ok(false);
        };
        let file = ledger.with_file_name("nightly.day");
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let _held = file_lock::hold(&file)?;
        if fs::read_to_string(&file).is_ok_and(|d| d == day) {
            return Ok(false);
        }
        fsx::write_atomic(&file, day).map_err(io::Error::other)?;
        Ok(true)
    }

    /// The projects a tick at `now_ms` has to run; each is claimed.
    pub fn due(&self, now_ms: i64, projects: &[String]) -> Vec<String> {
        let config = self.config();
        if config["enabled"] != true {
            return Vec::new();
        }
        let (day, hour) = local(now_ms);
        if config["hour"].as_f64() != Some(f64::from(hour)) {
            return Vec::new();
        }
        projects
            .iter()
            .filter(|p| self.claim_day(p, &day).unwrap_or(false))
            .cloned()
            .collect()
    }
}

/// Runs until dropped. The runs are read off the async threads and one at a
/// time, so no turn waits on them.
pub async fn nightly(
    store: Arc<Store>,
    projects: impl Fn() -> Vec<String> + Send + 'static,
    options: impl Fn(&str) -> RunOptions + Send + Sync + 'static,
) {
    let options = Arc::new(options);
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        for project in store.due(js::now_ms(), &projects()) {
            let (store, options) = (Arc::clone(&store), Arc::clone(&options));
            // A failed run never takes the timer down.
            let _ = tokio::task::spawn_blocking(move || {
                store.run(&project, &options(&project)).map(drop)
            })
            .await;
        }
    }
}
