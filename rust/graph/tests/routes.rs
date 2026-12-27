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

#[test]
fn the_page_is_served_only_from_a_known_project() {
    let p = graphed();
    let ctx = ctx(&p);
    assert_eq!(html(&ctx, "").status, 400);
    assert_eq!(
        html(&ctx, &format!("cwd={}", p.base().display())).status,
        400
    );
    assert_eq!(html(&ctx, &format!("cwd={}", p.dir())).status, 404);
    p.write("graphify-out/graph.html", "<html>é</html>");
    let reply = html(&ctx, &format!("cwd={}", p.dir()));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, "<html>é</html>".as_bytes());
}
