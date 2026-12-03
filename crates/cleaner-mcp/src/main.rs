mod tools;

use cleaner_core::{CleanerContext, CleanerSession};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

#[derive(PartialEq)]
enum Phase {
    New,
    Initializing,
    Ready,
}

struct Server {
    phase: Phase,
    session: CleanerSession,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code, "message":message}})
}

impl Server {
    fn handle(&mut self, msg: Value) -> Option<Value> {
        let id = &msg["id"];
        let method = msg["method"].as_str();
        if msg["jsonrpc"] != "2.0"
            || method.is_none()
            || msg.get("id").is_some() && !(id.is_string() || id.is_i64() || id.is_u64())
        {
            return Some(error(&Value::Null, -32600, "Invalid JSON-RPC request"));
        }
        let params = &msg["params"];
        if msg.get("params").is_some() && !params.is_object() {
            return (!id.is_null()).then(|| error(id, -32602, "Expected an object for params"));
        }
        if id.is_null() {
            if method == Some("notifications/initialized") && self.phase == Phase::Initializing {
                self.phase = Phase::Ready;
            }
            return None;
        }
        let result = match method.unwrap() {
            "ping" => json!({}),
            "initialize" if self.phase == Phase::New => {
                if !params["protocolVersion"].is_string()
                    || !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return Some(error(
                        id,
                        -32602,
                        "Expected protocolVersion, capabilities and clientInfo",
                    ));
                }
                self.phase = Phase::Initializing;
                json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},
                    "serverInfo":{"name":"cleaner-mcp","version":env!("CARGO_PKG_VERSION")}})
            }
            _ if self.phase != Phase::Ready => {
                return Some(error(id, -32600, "Complete initialization first"))
            }
            "tools/list" => json!({"tools":tools::list()}),
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Expected a tool name"));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match tools::call(&mut self.session, name, args) {
                    Ok(result) => result,
                    Err(tools::Error::Arguments(message)) => {
                        return Some(error(id, -32602, &message))
                    }
                    Err(tools::Error::Cleaner(message)) => {
                        json!({"isError":true,"content":[{"type":"text","text":message}]})
                    }
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

fn context() -> Result<CleanerContext, &'static str> {
    // A launcher may isolate the entire session. Roots are never tool arguments.
    if let Some(root) = std::env::var_os("CLEANER_FIXTURE_ROOT") {
        let root = PathBuf::from(root)
            .canonicalize()
            .map_err(|_| "Invalid fixture root")?;
        if root.parent().is_none() || !root.join("home").is_dir() || !root.join("system").is_dir() {
            return Err("Expected home and system directories inside the fixture root");
        }
        let mut context = CleanerContext::macos(&root.join("home"));
        context.system_root = root.join("system");
        return Ok(context);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.parent().is_some())
        .ok_or("Expected an absolute user HOME")?;
    Ok(CleanerContext::macos(&home))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut server = Server {
        phase: Phase::New,
        session: CleanerSession::new(context()?),
    };
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let response = match serde_json::from_str(&line?) {
            Ok(message) => server.handle(message),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
    Ok(())
}
