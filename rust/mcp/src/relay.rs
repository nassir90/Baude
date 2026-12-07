//! The relay an app's agent runs as its MCP server (mcpserver.relay): Claude Code speaks MCP to it on stdio, and each
//! call goes on as one line of JSON to the app's Unix socket (`{"agent", "tool", "args"}`), answered by one line
//! (`{"text"}` or `{"error"}`); the tools it lists are the socket's (`"tool": "_tools"`). Meta's tools come in so
//! (client_core::meta::socket).

use std::{path::PathBuf, sync::Arc};

use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler, ServiceExt,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, InitializeResult,
        ListToolsResult, PaginatedRequestParams, ServerCapabilities,
    },
    service::RequestContext,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// What the relay is told on its command line: the server's name (what Claude Code calls it: mcp__<name>__…), its
/// title, the socket and the agent's token.
#[derive(Clone)]
pub struct Relay {
    pub name: String,
    pub title: String,
    pub socket: PathBuf,
    pub token: String,
}

impl Relay {
    /// From `<name> <title> <said> <socket> <token>`, as mcpserver.relay's argv has it (said: "text", kept for the
    /// Python relay's form).
    pub fn from_args(args: &[String]) -> Option<Self> {
        match args {
            [name, title, _said, socket, token, ..] => Some(Self {
                name: name.clone(),
                title: title.clone(),
                socket: socket.into(),
                token: token.clone(),
            }),
            [name, title, _said, socket] => Some(Self {
                name: name.clone(),
                title: title.clone(),
                socket: socket.into(),
                token: String::new(),
            }),
            _ => None,
        }
    }

    /// One call on the app's socket: its answer, or {"error"} if the app isn't there.
    async fn ask(&self, tool: &str, args: Value) -> Value {
        let line = json!({"agent": self.token, "tool": tool, "args": args});
        let asked = async {
            let mut stream = UnixStream::connect(&self.socket).await?;
            let mut out = serde_json::to_vec(&line).unwrap_or_default();
            out.push(b'\n');
            stream.write_all(&out).await?;
            let mut reader = BufReader::new(stream);
            let mut answer = String::new();
            reader.read_line(&mut answer).await?;
            Ok::<_, std::io::Error>(answer)
        };
        match asked.await {
            Ok(answer) => serde_json::from_str(&answer)
                .unwrap_or_else(|_| json!({"error": format!("{} didn't answer: try again", self.title)})),
            Err(e) => json!({"error": format!("{} isn't there: {e}", self.title)}),
        }
    }
}

struct Handler(Arc<Relay>);

impl ServerHandler for Handler {
    fn get_info(&self) -> InitializeResult {
        let mut info = InitializeResult::new(ServerCapabilities::builder().enable_tools().build());
        info.server_info = Implementation::new(self.0.name.clone(), env!("CARGO_PKG_VERSION"));
        info
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let got = self.0.ask("_tools", json!({})).await;
        let tools = got.get("tools").cloned().unwrap_or_else(|| json!([]));
        serde_json::from_value(json!({"tools": tools}))
            .map_err(|e| McpError::internal_error(format!("the app's tools: {e}"), None))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.map(Value::Object).unwrap_or_else(|| json!({}));
        let got = self.0.ask(&request.name, args).await;
        let (text, failed) = match (got.get("error"), got.get("text")) {
            (Some(error), _) => (said(error), true),
            (None, Some(text)) => (said(text), false),
            (None, None) => (String::new(), false),
        };
        let result: CallToolResult = serde_json::from_value(json!({
            "content": [{"type": "text", "text": text}],
            "isError": failed,
        }))
        .map_err(|e| McpError::internal_error(format!("{e}"), None))?;
        Ok(result.into())
    }
}

fn said(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Serve the relay on stdin and stdout till Claude Code closes them.
pub fn run(relay: Relay) -> std::io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async move {
        let service = Handler(Arc::new(relay))
            .serve(rmcp::transport::stdio())
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let _ = service.waiting().await;
        Ok(())
    })
}
