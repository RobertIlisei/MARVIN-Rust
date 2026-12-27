//! What the original reads from its process: the data folder, the folder it runs
//! in, the home folder, and the environment its children inherit.

use marvin_base::paths::DataDir;

/// macOS has had it since version 14.
pub const TRASH: &str = "/usr/bin/trash";

#[derive(Debug, Clone)]
pub struct Ctx {
    pub data_dir: DataDir,
    /// `process.cwd()` of the original: the folder of its `server.js`.
    pub server_dir: String,
    /// `os.homedir()`.
    pub home: String,
    /// The environment the original engine runs with.
    pub env: Vec<(String, String)>,
    /// The program that moves files to the Trash.
    pub trash: String,
}

impl Ctx {
    pub fn var(&self, name: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// `os.tmpdir()`.
    pub fn tmpdir(&self) -> String {
        let dir = ["TMPDIR", "TMP", "TEMP"]
            .iter()
            .find_map(|n| self.var(n).filter(|v| !v.is_empty()))
            .unwrap_or("/tmp");
        if dir.len() > 1 {
            dir.strip_suffix('/').unwrap_or(dir).to_string()
        } else {
            dir.to_string()
        }
    }
}
