//! `graph_change_impact` on a graph too large to parse here
//! (`large-change-impact.ts`): a child Python cuts out what the changed files
//! need and exits, taking its memory with it.

use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use marvin_base::{js, json};
use serde_json::Value;

use crate::Graph;
use crate::exec::{self, Run};
use crate::gate::refresh_min_free_pct;
use crate::graphify::var;

pub const SLICE_TIMEOUT: Duration = Duration::from_secs(120);
/// Each load of a 320 MB graph holds 1.5-2 GB.
pub const SLICE_MAX: usize = 2;
pub const SLICE_WAIT: Duration = Duration::from_secs(60);

const SLICER: &str = include_str!("slicer.py");

#[derive(Debug)]
pub enum SliceError {
    /// Another load of the graph must not start either.
    Refused(String),
    Failed(String),
}

/// A directory of our own under the temp directory, removed with its holder.
#[derive(Debug)]
pub struct Temp(pub String);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
pub struct Slice {
    pub file: String,
    pub god_ids: Vec<String>,
    pub total_nodes: f64,
    /// Definitions per changed name in the whole graph.
    pub defined: HashMap<String, usize>,
    pub dir: Temp,
}

fn temp_dir(env: &[(String, String)]) -> std::io::Result<Temp> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = var(env, "TMPDIR")
        .map(|t| t.trim_end_matches('/'))
        .filter(|t| !t.is_empty())
        .unwrap_or("/tmp");
    loop {
        let path = format!(
            "{base}/marvin-slice-{}-{}-{}",
            std::process::id(),
            js::now_ms(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let mut builder = fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&path) {
            Ok(()) => return Ok(Temp(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

impl Graph {
    /// Slice an oversized graph for `files` (repo-relative).
    pub async fn slice_large_graph(
        &self,
        graph_path: &str,
        root: &str,
        files: &[String],
    ) -> Result<Slice, SliceError> {
        let floor = refresh_min_free_pct(&self.env);
        if let Some(free) = (self.deps.free_pct)().await.filter(|f| *f < floor as f64) {
            return Err(SliceError::Refused(format!(
                "Not run: available memory is {free:.0} %, below the {floor} % floor for loading a large graph. Retry shortly, or pass fewer files."
            )));
        }
        let Ok(Ok(_slot)) = tokio::time::timeout(self.slice_wait, self.slices.acquire()).await
        else {
            return Err(SliceError::Refused(format!(
                "Not run: {SLICE_MAX} large-graph slices are already running and none finished within {} s. Retry shortly.",
                self.slice_wait.as_secs()
            )));
        };
        let failed = |e: std::io::Error| SliceError::Failed(e.to_string());
        let dir = temp_dir(&self.env).map_err(failed)?;
        let files_path = format!("{}/files.json", dir.0);
        let slice_file = format!("{}/slice.json", dir.0);
        let listed = Value::from(files.to_vec());
        fs::write(&files_path, json::stringify(&listed)).map_err(failed)?;
        let python = var(&self.env, "MARVIN_SLICE_PYTHON")
            .map(js::trim)
            .filter(|p| !p.is_empty())
            .unwrap_or("python3");
        let args = [
            "-I",
            "-c",
            SLICER,
            graph_path,
            root,
            &files_path,
            &slice_file,
        ]
        .map(String::from);
        exec::run(Run {
            timeout: SLICE_TIMEOUT,
            ..Run::new(python, &args, &self.env)
        })
        .await
        .map_err(|f| SliceError::Failed(f.message))?;
        let text = fs::read_to_string(&slice_file).map_err(failed)?;
        let meta = json::parse(&text).ok_or_else(|| SliceError::Failed("bad slice".into()))?;
        let god_ids = meta
            .get("god_ids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let defined = meta
            .get("defined")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(name, n)| Some((name.clone(), n.as_u64()? as usize)))
            .collect();
        Ok(Slice {
            god_ids,
            defined,
            total_nodes: meta
                .get("total_nodes")
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            file: slice_file,
            dir,
        })
    }
}
