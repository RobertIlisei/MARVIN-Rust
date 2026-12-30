//! In-process MCP servers: JSON-RPC carried inside `mcp_message` control requests.

use std::future::Future;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::callbacks::BoxFuture;

const PROTOCOL_VERSION: &str = "2025-11-25";

type Handler =
    Arc<dyn Fn(Value, Option<Value>) -> BoxFuture<Result<ToolResult, String>> + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct ToolResult {
    pub content: Vec<Value>,
    pub is_error: bool,
    pub structured_content: Option<Value>,
}

impl ToolResult {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![json!({"type": "text", "text": text.into()})],
            ..Self::default()
        }
    }
    pub fn error(text: impl Into<String>) -> Self {
        Self {
            is_error: true,
            ..Self::text(text)
        }
    }
    fn into_wire(self) -> Value {
        let mut out = Map::new();
        out.insert("content".into(), Value::Array(self.content));
        if let Some(s) = self.structured_content {
            out.insert("structuredContent".into(), s);
        }
        if self.is_error {
            out.insert("isError".into(), true.into());
        }
        Value::Object(out)
    }
}

/// A tool. The handler gets the arguments as the model sent them: checking them
/// is the handler's job (the TypeScript side does it with zod).
#[derive(Clone)]
pub struct Tool {
    name: String,
    description: String,
    input_schema: Value,
    annotations: Option<Value>,
    meta: Map<String, Value>,
    listed: bool,
    handler: Handler,
}

impl Tool {
    pub fn new<F, Fut>(
        name: impl Into<String>,
        description: impl Into<String>,
        input_schema: Value,
        handler: F,
    ) -> Self
    where
        F: Fn(Value) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<ToolResult, String>> + Send + 'static,
    {
        Self {
            name: name.into(),
            description: description.into(),
            input_schema,
            annotations: None,
            meta: Map::new(),
            listed: true,
            handler: Arc::new(move |args, _meta| Box::pin(handler(args))),
        }
    }
    pub fn annotations(mut self, annotations: Value) -> Self {
        self.annotations = Some(annotations);
        self
    }
    /// Overrides the server's `always_load` for this tool.
    pub fn always_load(mut self, on: bool) -> Self {
        self.meta.insert("anthropic/alwaysLoad".into(), on.into());
        self
    }
    /// Answers a call and is not offered: a name from before.
    pub fn unlisted(mut self) -> Self {
        self.listed = false;
        self
    }
    fn listing(&self, server_always_load: bool) -> Value {
        let mut out = Map::new();
        out.insert("name".into(), self.name.clone().into());
        out.insert("description".into(), self.description.clone().into());
        out.insert("inputSchema".into(), self.input_schema.clone());
        if let Some(a) = &self.annotations {
            out.insert("annotations".into(), a.clone());
        }
        out.insert("execution".into(), json!({"taskSupport": "forbidden"}));
        let mut meta = Map::new();
        if server_always_load {
            meta.insert("anthropic/alwaysLoad".into(), true.into());
        }
        meta.extend(self.meta.clone());
        if !meta.is_empty() {
            out.insert("_meta".into(), Value::Object(meta));
        }
        Value::Object(out)
    }
}

#[derive(Clone)]
pub struct McpServer {
    pub name: String,
    pub version: String,
    pub instructions: Option<String>,
    /// Keep the tools in the first prompt instead of behind `ToolSearch`.
    pub always_load: bool,
    pub tools: Vec<Tool>,
}

impl McpServer {
    pub fn new(name: impl Into<String>, version: impl Into<String>, tools: Vec<Tool>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            instructions: None,
            always_load: false,
            tools,
        }
    }

    fn initialize_result(&self) -> Value {
        let mut out = Map::new();
        out.insert("protocolVersion".into(), PROTOCOL_VERSION.into());
        // The MCP SDK announces tool listing only once a tool is registered.
        let tools = if self.tools.is_empty() {
            json!({})
        } else {
            json!({"listChanged": true})
        };
        out.insert("capabilities".into(), json!({"tools": tools}));
        out.insert(
            "serverInfo".into(),
            json!({"name": self.name, "version": self.version}),
        );
        if let Some(i) = &self.instructions {
            out.insert("instructions".into(), i.clone().into());
        }
        Value::Object(out)
    }

    fn tools_list_result(&self) -> Value {
        let list: Vec<Value> = self
            .tools
            .iter()
            .filter(|t| t.listed)
            .map(|t| t.listing(self.always_load))
            .collect();
        json!({"tools": list})
    }

    /// Sent inside `initialize`, so the program need not ask. A server without
    /// tools has none: the program asks it.
    pub(crate) fn manifest(&self) -> Option<Value> {
        (!self.tools.is_empty()).then(|| {
            json!({"initializeResult": self.initialize_result(), "toolsListResult": self.tools_list_result()})
        })
    }

    /// The reply to one JSON-RPC request.
    pub async fn handle(&self, message: &Value) -> Value {
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let result = match method {
            "initialize" => self.initialize_result(),
            "tools/list" if !self.tools.is_empty() => self.tools_list_result(),
            "ping" => json!({}),
            "tools/call" => {
                let params = message.get("params");
                let name = params
                    .and_then(|p| p.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let args = params
                    .and_then(|p| p.get("arguments"))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let meta = params.and_then(|p| p.get("_meta")).cloned();
                match self.tools.iter().find(|t| t.name == name) {
                    Some(tool) => (tool.handler)(args, meta)
                        .await
                        .unwrap_or_else(ToolResult::error)
                        .into_wire(),
                    None => ToolResult::error(format!("MCP error -32602: Tool {name} not found"))
                        .into_wire(),
                }
            }
            _ => {
                return json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}});
            }
        };
        json!({"result": result, "jsonrpc": "2.0", "id": id})
    }
}
