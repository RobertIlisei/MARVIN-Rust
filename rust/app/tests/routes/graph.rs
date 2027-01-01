//! The graph routes: the stand-in original would answer `{"ok": true}`, so
//! every assertion here is Rust's.

use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Door, start, world};

const GRAPH: &str =
    r#"{"nodes":[{"id":"a","label":"OrdersService","source_file":"a.ts"}],"links":[]}"#;

struct Project {
    door: Door,
    work: PathBuf,
    _world: super::World,
}

async fn project(extra: &[(&str, &str)]) -> Project {
    let world = world();
    let (data, work) = (world.home.join(".marvin-rust"), world.free.clone());
    for dir in [&data, &work.join("graphify-out")] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let list = json!({"projects": [{"id": "p", "workDir": work}]});
    std::fs::write(data.join("projects.json"), list.to_string()).unwrap();
    let door = start(&world, extra).await;
    Project {
        door,
        work,
        _world: world,
    }
}

impl Project {
    fn cwd(&self) -> &str {
        self.work.to_str().unwrap()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.work.join("graphify-out").join(name), text).unwrap();
    }

    async fn get(&self, path: &str) -> reqwest::Response {
        let request = self.door.client.get(self.door.at(path));
        request.send().await.unwrap()
    }

    async fn post(&self, body: String, client: bool) -> reqwest::Response {
        let mut request = self.door.client.post(self.door.at("/api/graph/query"));
        if client {
            request = request.header("x-marvin-client", "1");
        }
        request.body(body).send().await.unwrap()
    }
}

async fn answer(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn the_graph_routes_are_answered_here() {
    let p = project(&[]).await;
    let page = format!("/api/graph/html?cwd={}", p.cwd());
    // With a graph the engine has the page drawn; without one there is none.
    let (status, missing) = answer(p.get(&page).await).await;
    assert_eq!(
        (status, &missing["error"]),
        (404, &json!("graph-html-missing"))
    );

    p.write("graph.json", GRAPH);
    let get = format!("/api/graph/query?cwd={}&q=orders", p.cwd());
    let (status, found) = answer(p.get(&get).await).await;
    assert_eq!((status, &found["scope"]), (200, &json!("code")));
    assert_eq!(found["summary"]["stats"]["nodes"], 1);
    assert_eq!(found["hits"][0]["id"], "a");
    let body = json!({"cwd": p.cwd(), "q": "orders"}).to_string();
    assert_eq!(answer(p.post(body.clone(), true).await).await, (200, found));

    let (status, refused) = answer(p.post(body, false).await).await;
    assert_eq!((status, &refused["error"]), (403, &json!("csrf-guard")));

    for path in ["/api/graph/query", "/api/graph/html"] {
        assert_eq!(p.get(path).await.status(), 400, "{path}");
    }
    assert_eq!(p.post("{".into(), true).await.status(), 400);
    assert_eq!(p.post("{}".into(), true).await.status(), 400);

    // Newer than the graph, so the project's own page is the one shown.
    p.write("graph.html", "<html></html>");
    let shown = p.get(&page).await;
    assert_eq!(shown.status(), 200);
    assert_eq!(
        shown.headers()["content-security-policy"],
        "sandbox allow-scripts"
    );
    assert_eq!(shown.text().await.unwrap(), "<html></html>");

    let status = p.door.get("/api/_rust/status").await;
    assert_eq!(status["original"], 0);
    for route in ["GRAPH_QUERY", "GRAPH_QUERY_POST", "GRAPH_HTML"] {
        assert_eq!(status["routes"][route]["answeredBy"], "rust", "{route}");
    }
}

/// The graph is a pipe, so its read lasts as long as the test wants, and the
/// engine has one async thread, so a read on it would stop everything.
#[tokio::test]
async fn a_graph_still_being_read_holds_nothing_else_up() {
    let p = project(&[("TOKIO_WORKER_THREADS", "1")]).await;
    let pipe = p.work.join("graphify-out/graph.json");
    let made = Command::new("/usr/bin/mkfifo").arg(&pipe).status().unwrap();
    assert!(made.success());

    let url = p.door.at(&format!("/api/graph/query?cwd={}", p.cwd()));
    let query = tokio::spawn(p.door.client.get(url).send());
    // Opening to write returns once the engine has opened to read.
    let open = tokio::task::spawn_blocking(move || std::fs::File::options().write(true).open(pipe));
    let soon = Duration::from_secs(20);
    let mut writer = tokio::time::timeout(soon, open)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let health = tokio::time::timeout(soon, p.get("/api/health")).await;
    assert_eq!(health.unwrap().status(), 200);
    assert!(!query.is_finished());

    writer.write_all(GRAPH.as_bytes()).unwrap();
    drop(writer);
    let (status, found) = answer(query.await.unwrap().unwrap()).await;
    assert_eq!(
        (status, &found["summary"]["stats"]["nodes"]),
        (200, &json!(1))
    );
}
