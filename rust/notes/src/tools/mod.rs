//! The two tool servers, `marvin-memory` and `marvin-backlog`, ready for
//! `marvin_claude`'s in-process MCP.

pub mod backlog;
pub mod memory;
pub mod schema;

use std::sync::Arc;

use marvin_claude::{McpServer, Tool, ToolResult};
use serde_json::Value;

/// A set of tools that answers synchronously.
pub trait ToolSet: Send + Sync + 'static {
    fn call(&self, tool: &str, args: &Value) -> ToolResult;
}

/// The listing is the one the original sends, recorded from it: names,
/// descriptions and schemas in zod's key order.
fn server(name: &str, listing: &str, set: Arc<dyn ToolSet>) -> McpServer {
    let listed: Vec<Value> = serde_json::from_str(listing).unwrap_or_default();
    let tools = listed
        .into_iter()
        .filter_map(|entry| {
            let tool = entry.get("name")?.as_str()?.to_string();
            let description = entry.get("description")?.as_str()?.to_string();
            let schema = entry.get("inputSchema")?.clone();
            let (set, called) = (set.clone(), tool.clone());
            Some(Tool::new(tool, description, schema, move |args| {
                let (set, called) = (set.clone(), called.clone());
                async move {
                    // Files and git: off the async threads.
                    tokio::task::spawn_blocking(move || set.call(&called, &args))
                        .await
                        .map_err(|e| e.to_string())
                }
            }))
        })
        .collect();
    McpServer::new(name, "1.0.0", tools)
}
