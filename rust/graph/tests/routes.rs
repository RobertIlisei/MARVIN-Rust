//! The two graph routes: `GET`/`POST /api/graph/query` and
//! `GET /api/graph/html`.

mod common;

use common::*;
use marvin_base::paths::DataDir;
use marvin_files::ctx::Ctx;
use marvin_files::projects::add_project;
use marvin_files::reply::Reply;
use marvin_graph::routes::{html, query_get, query_post};
use serde_json::{Value, json};

fn ctx(p: &Project) -> Ctx {
    let base = p.base().display().to_string();
    let ctx = Ctx {
        data_dir: DataDir(p.base().join("data")),
        server_dir: base.clone(),
        home: format!("{base}/home"),
        env: p.env(),
        trash: format!("{base}/trash-stub"),
    };
    add_project(&ctx.data_dir, None, &p.dir()).expect("register");
    ctx
}

fn body(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
}

fn graphed() -> Project {
    let p = project();
    p.graph(&json!({"nodes": [node("a", "OrdersService", "a.ts")], "links": []}));
    p
}

#[test]
fn a_query_needs_a_folder_and_a_body_that_parses() {
    let p = graphed();
    let graph = p.engine();
    for reply in [query_get(&graph, ""), query_post(&graph, b"{}")] {
        assert_eq!(
            (reply.status, &body(&reply)["error"]),
            (400, &json!("cwd is required"))
        );
    }
    assert_eq!(query_post(&graph, b"{").status, 400);
    assert_eq!(query_post(&graph, b"null").status, 500);
}

#[test]
fn a_query_answers_the_summary_and_the_hits() {
    let p = graphed();
    let graph = p.engine();
    let get = query_get(&graph, &format!("cwd={}&q=orders", p.dir()));
    let post = query_post(
        &graph,
        json!({"cwd": p.dir(), "q": "orders"})
            .to_string()
            .as_bytes(),
    );
    assert_eq!((get.status, &get.body), (200, &post.body));
    let answer = body(&get);
    assert_eq!(answer["scope"], "code");
    assert_eq!(answer["summary"]["stats"]["nodes"], 1);
    assert_eq!(answer["hits"][0]["id"], "a");
}

#[tokio::test]
async fn the_page_is_served_only_from_a_known_project() {
    let p = graphed();
    let (graph, ctx) = (p.engine(), ctx(&p));
    assert_eq!(html(&graph, &ctx, "").await.status, 400);
    let outside = format!("cwd={}", p.base().display());
    assert_eq!(html(&graph, &ctx, &outside).await.status, 400);
    let here = format!("cwd={}", p.dir());
    assert_eq!(html(&graph, &ctx, &here).await.status, 404);
    p.write("graphify-out/graph.html", "<html>é</html>");
    let reply = html(&graph, &ctx, &here).await;
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, "<html>é</html>".as_bytes());
}

fn aged(path: &str, seconds: u64) {
    let then = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    let file = std::fs::File::options()
        .append(true)
        .open(path)
        .expect("it works");
    file.set_modified(then).expect("it works");
}

#[tokio::test]
async fn a_page_older_than_the_graph_is_made_again_outside_the_project() {
    let mut p = graphed();
    let log = p.versioned_graphify(
        "0.9.139",
        "dir=$(dirname \"$4\"); grep -q OrdersService \"$4\" && echo drawn > \"$dir/graph.html\"",
    );
    let (graph, ctx) = (p.engine(), ctx(&p));
    let here = format!("cwd={}", p.dir());
    let body = |reply: Reply| String::from_utf8(reply.body.to_vec()).expect("it works");
    aged(&p.graph_file(), 60);
    assert_eq!(body(html(&graph, &ctx, &here).await), "drawn\n");
    assert_eq!(body(html(&graph, &ctx, &here).await), "drawn\n");
    let drawn = || {
        std::fs::read_to_string(&log)
            .expect("it works")
            .lines()
            .count()
    };
    assert_eq!(drawn(), 1, "the graph is the same");
    // graphify's next update would be a full one if a file came or went there.
    let out = std::fs::read_dir(p.path("graphify-out"))
        .expect("it works")
        .count();
    assert_eq!(out, 1);

    // The project's own page counts while it is the newer one.
    let own = p.write("graphify-out/graph.html", "own");
    assert_eq!(body(html(&graph, &ctx, &here).await), "own");
    aged(&own, 90);
    assert_eq!(body(html(&graph, &ctx, &here).await), "drawn\n");

    // It cannot be drawn: the last picture stays.
    p.graph(&json!({"nodes": [node("b", "Other", "b.ts")], "links": []}));
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let file = std::fs::File::options()
        .append(true)
        .open(p.graph_file())
        .expect("it works");
    file.set_modified(later).expect("it works");
    assert_eq!(body(html(&graph, &ctx, &here).await), "drawn\n");
    assert_eq!(drawn(), 2);
}
