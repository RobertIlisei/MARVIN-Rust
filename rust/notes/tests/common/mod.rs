//! Shared by the ported test files.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use marvin_notes::backlog::{self, AddInput, Added, BacklogItem, Fail};
use serde_json::Value;

pub struct Project(pub tempfile::TempDir);

pub fn project() -> Project {
    Project(tempfile::tempdir().expect("temp"))
}

impl Project {
    pub fn dir(&self) -> &Path {
        self.0.path()
    }
    pub fn index_path(&self) -> PathBuf {
        self.dir().join(".marvin/backlog.md")
    }
    pub fn item_path(&self, slug: &str) -> PathBuf {
        self.dir().join(format!(".marvin/backlog/{slug}.md"))
    }
    pub fn index(&self) -> String {
        read(&self.index_path())
    }
    pub fn list(&self) -> Vec<BacklogItem> {
        backlog::list_backlog(self.dir(), None)
    }
    pub fn find(&self, id: &str) -> BacklogItem {
        self.list()
            .into_iter()
            .find(|i| i.id == id)
            .expect("listed item")
    }
    pub fn write(&self, rel: &str, content: &str) {
        let path = self.dir().join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
        std::fs::write(path, content).expect("write");
    }
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).expect("read")
}

pub fn input(title: &str) -> AddInput {
    AddInput {
        title: title.into(),
        ..AddInput::default()
    }
}

pub fn text(s: &str) -> Option<String> {
    Some(s.into())
}

pub fn sev(s: &str) -> Option<Value> {
    Some(Value::from(s))
}

pub fn add(p: &Project, input: AddInput) -> Result<Added, Fail> {
    backlog::add_backlog_item(p.dir(), &input)
}

/// Add by title and expect success.
pub fn park(p: &Project, title: &str) -> Added {
    add(p, input(title)).expect("add")
}
