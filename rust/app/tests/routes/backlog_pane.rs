//! `tests/backlog-pane-route.test.ts`, against the Rust routes: the stand-in
//! original would answer `{"ok": true}`, so every assertion here is Rust's.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::{Door, start, world};

struct Pane {
    door: Door,
    work: PathBuf,
    _world: super::World,
}

async fn pane() -> Pane {
    let world = world();
    let (data, work) = (world.home.join(".marvin-rust"), world.free.clone());
    std::fs::create_dir_all(&data).unwrap();
    let list = json!({"projects": [{"id": "p", "workDir": work}]});
    std::fs::write(data.join("projects.json"), list.to_string()).unwrap();
    let door = start(&world, &[]).await;
    Pane {
        door,
        work,
        _world: world,
    }
}

const AT: &str = "2026-11-01T00:00:00.000Z";

fn file(id: &str, status: &str, severity: &str, updated: &str) -> String {
    format!(
        "---\nid: {id}\ntitle: {id}\nstatus: {status}\nseverity: {severity}\nkind: bug\n\
         blocked: false\nblockedOn: \nsessionId: s\ncreated: 2026-10-01T00:00:00.000Z\n\
         updated: {updated}\n---\n\nbody {id}\n"
    )
}

impl Pane {
    fn store(&self) -> PathBuf {
        self.work.join(".marvin/backlog")
    }

    fn put(&self, id: &str, text: &str) {
        std::fs::create_dir_all(self.store()).unwrap();
        std::fs::write(self.store().join(format!("{id}.md")), text).unwrap();
    }

    fn seed(&self, open: usize, done: usize, dismissed: usize, ordered: bool) {
        for i in 0..open {
            let status = if i == 0 { "provisional" } else { "open" };
            let severity = if i % 3 == 0 { "high" } else { "med" };
            let id = format!("open-{i}");
            self.put(&id, &file(&id, status, severity, AT));
        }
        for i in 0..done {
            let id = format!("done-{i:03}");
            let updated = if ordered {
                format!("2026-01-01T{:02}:{:02}:00.000Z", i / 60, i % 60)
            } else {
                AT.to_string()
            };
            self.put(&id, &file(&id, "done", "med", &updated));
        }
        for i in 0..dismissed {
            let id = format!("dismissed-{i}");
            self.put(&id, &file(&id, "dismissed", "med", AT));
        }
    }

    async fn get(&self, query: &str) -> Value {
        let response = self
            .door
            .client
            .get(self.door.at("/api/backlog"))
            .query(&[("workDir", self.work.to_str().unwrap())])
            .query(
                &query
                    .split('&')
                    .filter_map(|p| p.split_once('='))
                    .collect::<Vec<_>>(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response.json().await.unwrap()
    }

    async fn send(&self, method: reqwest::Method, mut body: Value) -> (u16, Value) {
        body["workDir"] = json!(self.work);
        let response = self
            .door
            .client
            .request(method, self.door.at("/api/backlog"))
            .header("x-marvin-client", "1")
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.json().await.unwrap())
    }

    async fn patch(&self, body: Value) -> (u16, Value) {
        self.send(reqwest::Method::PATCH, body).await
    }
}

fn ids(page: &Value) -> Vec<String> {
    let items = page["items"].as_array().unwrap();
    items
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

fn row<'a>(page: &'a Value, id: &str) -> &'a Value {
    let items = page["items"].as_array().unwrap();
    items.iter().find(|i| i["id"] == id).unwrap()
}

fn mtime(path: &Path) -> SystemTime {
    std::fs::metadata(path).unwrap().modified().unwrap()
}

#[tokio::test]
async fn counts_and_open_items_only() {
    let pane = pane().await;
    pane.seed(7, 240, 31, false);
    let body = pane.get("").await;
    assert_eq!(ids(&body).len(), 7);
    for item in body["items"].as_array().unwrap() {
        assert!(["open", "doing", "provisional"].contains(&item["status"].as_str().unwrap()));
    }
    for (key, n) in [
        ("provisional", 1),
        ("open", 6),
        ("done", 240),
        ("dismissed", 31),
        ("active", 7),
    ] {
        assert_eq!(body["counts"][key], n, "{key}");
    }
    assert_eq!(
        body["resolved"],
        json!({"done": 240, "dismissed": 31, "total": 271})
    );
}

#[tokio::test]
async fn rows_carry_the_normalised_severity_and_the_old_med() {
    let pane = pane().await;
    pane.seed(2, 0, 0, false);
    let body = pane.get("").await;
    assert_eq!(row(&body, "open-1")["severity"], "med");
    assert_eq!(row(&body, "open-0")["severity"], "high");
    assert!(body["items"][0].get("priority").is_none());
}

#[tokio::test]
async fn closed_items_are_counted_from_the_index() {
    let pane = pane().await;
    pane.seed(1, 5, 0, false);
    pane.get("").await;
    // Same size and mtime, other status: a route that read the files would say so.
    for i in 0..5 {
        let id = format!("done-{i:03}");
        let path = pane.store().join(format!("{id}.md"));
        let (before, size) = (mtime(&path), std::fs::metadata(&path).unwrap().len());
        let mut text = file(&id, "done", "med", AT);
        while (text.len() as u64) < size {
            text.push(' ');
        }
        std::fs::write(&path, text).unwrap();
        let handle = std::fs::File::options().write(true).open(&path).unwrap();
        handle.set_modified(before).unwrap();
    }
    let body = pane.get("").await;
    assert_eq!(
        body["resolved"],
        json!({"done": 5, "dismissed": 0, "total": 5})
    );
    assert_eq!(body["counts"]["done"], 5);
}

#[tokio::test]
async fn pages_the_closed_items_newest_first() {
    let pane = pane().await;
    pane.seed(0, 250, 0, true);
    let first = pane.get("status=resolved").await;
    assert_eq!(ids(&first).len(), 100);
    assert_eq!(
        (&first["total"], &first["offset"], &first["hasMore"]),
        (&json!(250), &json!(0), &json!(true))
    );
    assert_eq!(ids(&first)[0], "done-249");
    let second = pane.get("status=resolved&offset=100").await;
    assert_eq!(ids(&second)[0], "done-149");
    let third = pane.get("status=resolved&offset=200&limit=100").await;
    assert_eq!(ids(&third).len(), 50);
    assert_eq!(third["hasMore"], false);
    let seen: std::collections::HashSet<_> = [&first, &second, &third]
        .iter()
        .flat_map(|p| ids(p))
        .collect();
    assert_eq!(seen.len(), 250);
}

#[tokio::test]
async fn filters_to_done_or_dismissed() {
    let pane = pane().await;
    pane.seed(0, 3, 4, false);
    let body = pane.get("status=dismissed&limit=2").await;
    assert_eq!(ids(&body).len(), 2);
    assert_eq!(
        (&body["total"], &body["hasMore"]),
        (&json!(4), &json!(true))
    );
}

#[tokio::test]
async fn accepts_the_old_spelling_and_stores_medium() {
    let pane = pane().await;
    pane.seed(1, 0, 0, false);
    let (status, body) = pane.patch(json!({"id": "open-0", "severity": "med"})).await;
    assert_eq!(status, 200);
    assert_eq!(body["item"]["severity"], "med");
    let text = std::fs::read_to_string(pane.store().join("open-0.md")).unwrap();
    assert!(text.lines().any(|l| l == "severity: medium"), "{text}");
}

#[tokio::test]
async fn refuses_a_severity_that_is_not_one() {
    let pane = pane().await;
    pane.seed(1, 0, 0, false);
    let (status, _) = pane
        .patch(json!({"id": "open-0", "priority": "high"}))
        .await;
    assert_eq!(status, 200);
    let (status, body) = pane
        .patch(json!({"id": "open-0", "severity": "urgent-ish"}))
        .await;
    assert_eq!(status, 400);
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("low, medium, high")
    );
    let add = json!({"title": "Bad one", "severity": "p0-ish"});
    let (status, _) = pane.send(reqwest::Method::POST, add).await;
    assert_eq!(status, 400);
}

#[tokio::test]
async fn resolving_moves_the_item_and_the_counts_follow() {
    let pane = pane().await;
    pane.seed(2, 0, 0, false);
    // A second, so the rewritten file cannot share the seeded one's mtime.
    tokio::time::sleep(Duration::from_millis(10)).await;
    let (status, _) = pane.patch(json!({"id": "open-1", "status": "done"})).await;
    assert_eq!(status, 200);
    let body = pane.get("").await;
    assert_eq!(ids(&body), ["open-0"]);
    assert_eq!(
        body["resolved"],
        json!({"done": 1, "dismissed": 0, "total": 1})
    );
    assert_eq!(ids(&pane.get("status=resolved").await), ["open-1"]);
}
