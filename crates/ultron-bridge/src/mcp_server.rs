//! Ultron's tools for agents that run in a program of their own (Antigravity, Claude Code).
//!
//! Such a program starts `ultron.exe --mcp` and speaks MCP with it over stdin and stdout. That
//! process decides nothing and can do nothing: it passes the lines on to the running app through
//! a named pipe whose name only the agent's own turn knows. The app judges every call like any
//! other (`agent::run`), with the same questions to the user.

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The environment variable that carries the name of the pipe.
pub const PIPE_VARIABLE: &str = "ULTRON_TOOLS_PIPE";
/// The name the tools are offered under: agents show them as `ultron/<tool>` or
/// `mcp__ultron__<tool>`.
pub const SERVER_NAME: &str = "ultron";

const PROTOCOL_VERSION: &str = "2025-06-18";

/// Passes lines between the agent and the app until either of them ends.
pub fn run_proxy() -> Result<(), String> {
    let name = std::env::var(PIPE_VARIABLE)
        .ok()
        .filter(|name| name.starts_with(r"\\.\pipe\"))
        .ok_or("this role is started by Ultron itself while an agent works")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let done = runtime.block_on(async {
        let pipe = tokio::net::windows::named_pipe::ClientOptions::new()
            .open(&name)
            .map_err(|e| format!("the app does not answer: {e}"))?;
        let (from_app, to_app) = tokio::io::split(pipe);
        let ended: std::io::Result<()> = tokio::select! {
            result = pass_on(tokio::io::stdin(), to_app) => result,
            result = pass_on(from_app, tokio::io::stdout()) => result,
        };
        ended.map_err(|e| e.to_string())
    });
    // A read of stdin cannot be cancelled and would keep the process alive.
    runtime.shutdown_background();
    done
}

async fn pass_on(
    mut from: impl AsyncReadExt + Unpin,
    mut to: impl AsyncWriteExt + Unpin,
) -> std::io::Result<()> {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = from.read(&mut buffer).await?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..read]).await?;
        to.flush().await?;
    }
}

/// What an MCP message asks for.
#[derive(Debug, PartialEq)]
pub enum Request {
    /// Answered without doing anything.
    Answer(Value),
    /// A tool has to run; its result goes back through [`tool_result`].
    Call {
        id: Value,
        name: String,
        arguments: Value,
    },
    /// Nothing to answer.
    Notice,
}

/// Reads one line of MCP. `tools` are `(name, description, input schema)`.
pub fn read(line: &str, tools: impl FnOnce() -> Vec<(String, String, Value)>) -> Request {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Request::Answer(error(Value::Null, -32700, "not JSON"));
    };
    let Some(id) = message.get("id").cloned() else {
        return Request::Notice;
    };
    let answer = |result: Value| {
        Request::Answer(json!({ "jsonrpc": "2.0", "id": id.clone(), "result": result }))
    };
    let params = &message["params"];
    match message["method"].as_str() {
        Some("initialize") => answer(json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL_VERSION),
            "capabilities": { "tools": {} },
            "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
        })),
        Some("ping") => answer(json!({})),
        Some("tools/list") => {
            let list: Vec<Value> = tools()
                .into_iter()
                .map(|(name, description, schema)| {
                    json!({ "name": name, "description": description, "inputSchema": schema })
                })
                .collect();
            answer(json!({ "tools": list }))
        }
        Some("tools/call") => match params["name"].as_str() {
            Some(name) => Request::Call {
                id,
                name: name.to_owned(),
                arguments: params
                    .get("arguments")
                    .filter(|a| a.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({})),
            },
            None => Request::Answer(error(id, -32602, "the tool has no name")),
        },
        // An answer to something we never asked.
        None => Request::Notice,
        Some(_) => Request::Answer(error(id, -32601, "unknown method")),
    }
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// The answer to a call. `image` is `(mime type, base64)`.
pub fn tool_result(id: Value, text: &str, image: Option<(&str, &str)>, failed: bool) -> Value {
    let mut content = vec![json!({ "type": "text", "text": text })];
    if let Some((mime, data)) = image {
        content.push(json!({ "type": "image", "mimeType": mime, "data": data }));
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": { "content": content, "isError": failed },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> Vec<(String, String, Value)> {
        vec![(
            "open_url".to_owned(),
            "Opens an address".to_owned(),
            json!({ "type": "object" }),
        )]
    }

    #[test]
    fn a_host_can_shake_hands_and_list_the_tools() {
        let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#;
        let Request::Answer(answer) = read(hello, tools) else {
            panic!("no answer");
        };
        assert_eq!(answer["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(answer["result"]["serverInfo"]["name"], "ultron");

        let list = r#"{"jsonrpc":"2.0","id":"a","method":"tools/list"}"#;
        let Request::Answer(answer) = read(list, tools) else {
            panic!("no answer");
        };
        assert_eq!(answer["id"], "a");
        assert_eq!(answer["result"]["tools"][0]["name"], "open_url");
    }

    #[test]
    fn calls_are_handed_over_and_notices_stay_unanswered() {
        let call = r#"{"id":7,"method":"tools/call","params":{"name":"open_url","arguments":{"url":"x"}}}"#;
        assert_eq!(
            read(call, tools),
            Request::Call {
                id: json!(7),
                name: "open_url".to_owned(),
                arguments: json!({ "url": "x" }),
            }
        );
        let ready = r#"{"method":"notifications/initialized"}"#;
        assert_eq!(read(ready, tools), Request::Notice);
        let Request::Answer(answer) = read("{", tools) else {
            panic!("no answer");
        };
        assert_eq!(answer["error"]["code"], -32700);
    }

    #[test]
    fn a_result_carries_the_picture() {
        let answer = tool_result(json!(1), "done", Some(("image/jpeg", "AAAA")), false);
        assert_eq!(answer["result"]["content"][1]["mimeType"], "image/jpeg");
        assert_eq!(answer["result"]["isError"], false);
    }
}
