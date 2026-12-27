//! Google's Antigravity program (`agy`) as the brain: "Continue with Google".
//!
//! It runs unmodified through its documented ACP v1 interface and keeps its own sign-in: nothing
//! of it is read here. It gets Ultron's tools for the length of one turn (`mcp_server`).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout, Command};

use crate::mcp_server::{PIPE_VARIABLE, SERVER_NAME};
use crate::{AgentEvent, BridgeError};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgyStatus {
    pub installed: bool,
    pub path: Option<String>,
    pub signed_in: bool,
}

/// Locates an existing `agy.exe` installation without modifying anything.
pub fn find_agy_exe() -> Option<PathBuf> {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let default = PathBuf::from(local).join("agy").join("bin").join("agy.exe");
        if default.is_file() {
            return Some(default);
        }
    }
    if let Ok(path_env) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_env) {
            let candidate = dir.join("agy.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Checks whether `agy.exe` is installed and signed in.
/// Supports both `agy >= 1.6` (`agy login --status`) and `agy 1.5.x` (`agy models`).
pub async fn check_status() -> AgyStatus {
    let Some(path) = find_agy_exe() else {
        return AgyStatus {
            installed: false,
            path: None,
            signed_in: false,
        };
    };

    // Newer agy (>= 1.6) exposes `agy login --status` (exit 0 when signed in).
    let login_status_ok = Command::new(&path)
        .args(["login", "--status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .await
        .is_ok_and(|s| s.success());

    let signed_in = if login_status_ok {
        true
    } else {
        // agy 1.5.x has no `login` subcommand; `agy models` succeeds and lists available models
        // only when Google credentials are active.
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            Command::new(&path)
                .arg("models")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .output(),
        )
        .await;
        match out {
            Ok(Ok(output)) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout);
                text.lines().any(|line| {
                    let trimmed = line.trim();
                    trimmed.contains('\t')
                        || trimmed.starts_with("gemini-")
                        || trimmed.starts_with("claude-")
                })
            }
            _ => false,
        }
    };

    AgyStatus {
        installed: true,
        path: Some(path.display().to_string()),
        signed_in,
    }
}

/// Checks if Antigravity CLI is already signed in; if not, launches `agy acp --login` in a visible
/// console window, waits for the user to finish browser sign-in (up to 3 minutes), and re-checks
/// status.
pub async fn login_and_check(agy_exe: &Path) -> Result<AgyStatus, String> {
    let before = check_status().await;
    if before.signed_in {
        return Ok(before);
    }

    let mut child = Command::new(agy_exe)
        .args(["acp", "--login"])
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map_err(|e| format!("failed to launch agy acp --login: {e}"))?;

    let _ = tokio::time::timeout(std::time::Duration::from_secs(180), child.wait()).await;
    Ok(check_status().await)
}

/// One turn: everything the agent has to know is in `prompt`.
pub struct Turn<'a> {
    pub agy_exe: &'a Path,
    pub ultron_exe: &'a Path,
    /// An empty folder of ours, so the agent does not take the user's files for a project.
    pub folder: &'a Path,
    pub pipe: &'a str,
    pub prompt: &'a str,
}

/// Runs one turn. `on_event` gets what the agent says while it works, `allow` decides about
/// everything it wants to do that does not go through our own tools. Dropping the future ends
/// the program.
pub async fn run_turn<F>(
    turn: Turn<'_>,
    mut on_event: impl FnMut(AgentEvent),
    mut allow: impl FnMut(String) -> F,
) -> Result<(), BridgeError>
where
    F: Future<Output = bool>,
{
    let mut child = Command::new(turn.agy_exe)
        .arg("acp")
        .current_dir(turn.folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| BridgeError::Failed(format!("agy did not start: {e}")))?;
    let (Some(to_agent), Some(from_agent)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(BridgeError::Failed("agy has no input or output".to_owned()));
    };
    let mut agent = Connection {
        to_agent,
        from_agent: BufReader::new(from_agent).lines(),
        next_id: 0,
    };

    agent
        .ask("initialize", initialize(), &mut on_event, &mut allow)
        .await?;
    let session = agent
        .ask("session/new", new_session(&turn), &mut on_event, &mut allow)
        .await?;
    let session = session["sessionId"]
        .as_str()
        .ok_or_else(|| BridgeError::Failed("agy opened no session".to_owned()))?;
    let prompt = json!({
        "sessionId": session,
        "prompt": [{ "type": "text", "text": turn.prompt }],
    });
    let end = agent
        .ask("session/prompt", prompt, &mut on_event, &mut allow)
        .await?;
    tracing::debug!(reason = ?end["stopReason"], "agy finished its turn");
    let _ = child.kill().await;
    Ok(())
}

fn initialize() -> Value {
    json!({
        "protocolVersion": 1,
        "clientInfo": { "name": "Ultron", "version": env!("CARGO_PKG_VERSION") },
        "clientCapabilities": {
            "fs": { "readTextFile": false, "writeTextFile": false },
            "terminal": false,
        },
    })
}

fn new_session(turn: &Turn<'_>) -> Value {
    json!({
        "cwd": turn.folder,
        "mcpServers": [{
            "name": SERVER_NAME,
            "command": turn.ultron_exe,
            "args": ["--mcp"],
            "env": [{ "name": PIPE_VARIABLE, "value": turn.pipe }],
        }],
    })
}

struct Connection {
    to_agent: ChildStdin,
    from_agent: Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl Connection {
    async fn send(&mut self, message: &Value) -> Result<(), BridgeError> {
        let gone = |e: std::io::Error| BridgeError::Failed(format!("agy is gone: {e}"));
        self.to_agent
            .write_all(format!("{message}\n").as_bytes())
            .await
            .map_err(gone)?;
        self.to_agent.flush().await.map_err(gone)
    }

    /// Sends a request and serves the agent until its answer arrives.
    async fn ask<F>(
        &mut self,
        method: &str,
        params: Value,
        on_event: &mut impl FnMut(AgentEvent),
        allow: &mut impl FnMut(String) -> F,
    ) -> Result<Value, BridgeError>
    where
        F: Future<Output = bool>,
    {
        self.next_id += 1;
        let id = self.next_id;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await?;
        loop {
            let line = self
                .from_agent
                .next_line()
                .await
                .ok()
                .flatten()
                .ok_or_else(|| BridgeError::Failed("agy ended before it answered".to_owned()))?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let params = &message["params"];
            match message["method"].as_str() {
                Some("session/update") => {
                    if let Some(event) = update(&params["update"]) {
                        on_event(event);
                    }
                }
                Some("session/request_permission") => {
                    let ours = is_ours(&params["toolCall"]);
                    let allowed = ours || allow(describe(&params["toolCall"])).await;
                    if !ours {
                        on_event(AgentEvent::ForeignTool);
                    }
                    let outcome = permission(&params["options"], allowed);
                    let answer = json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "result": { "outcome": outcome },
                    });
                    self.send(&answer).await?;
                }
                // We offered none of the other services.
                Some(_) if !message["id"].is_null() => {
                    let answer = json!({
                        "jsonrpc": "2.0",
                        "id": message["id"],
                        "error": { "code": -32601, "message": "not offered" },
                    });
                    self.send(&answer).await?;
                }
                Some(_) => {}
                None if message["id"].as_u64() == Some(id) => {
                    if let Some(error) = message.get("error") {
                        return Err(BridgeError::from_message(&error.to_string()));
                    }
                    return Ok(message["result"].clone());
                }
                None => {}
            }
        }
    }
}

fn update(update: &Value) -> Option<AgentEvent> {
    match update["sessionUpdate"].as_str()? {
        "agent_message_chunk" => update["content"]["text"]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(|text| AgentEvent::Text(text.to_owned())),
        "tool_call" if !is_ours(update) => Some(AgentEvent::ForeignTool),
        _ => None,
    }
}

/// Our own tools ask the user themselves when a call needs it. The title of a command is the
/// command itself, so what runs, edits or deletes something never counts as ours by its name.
fn is_ours(call: &Value) -> bool {
    let title = call["title"].as_str().unwrap_or_default();
    let named = ["ultron/", "mcp__ultron__", "mcp(ultron/"]
        .iter()
        .any(|prefix| title.starts_with(prefix));
    named
        && !matches!(
            call["kind"].as_str(),
            Some("execute" | "edit" | "delete" | "move")
        )
}

/// What the user reads when they are asked.
fn describe(call: &Value) -> String {
    let title = call["title"].as_str().unwrap_or("?");
    match call.get("rawInput").filter(|input| !input.is_null()) {
        Some(input) => format!("{title}\n{input}"),
        None => title.to_owned(),
    }
}

/// Only ever for this one time: "always" would be written into the user's own settings.
fn permission(options: &Value, allowed: bool) -> Value {
    let wanted = if allowed { "allow_once" } else { "reject_once" };
    let option = options
        .as_array()
        .into_iter()
        .flatten()
        .find(|option| option["kind"] == wanted);
    match option {
        Some(option) => json!({ "outcome": "selected", "optionId": option["optionId"] }),
        None => json!({ "outcome": "cancelled" }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_gets_our_tools_and_the_pipe() {
        let session = new_session(&Turn {
            agy_exe: Path::new("agy.exe"),
            ultron_exe: Path::new("C:\\Ultron\\ultron.exe"),
            folder: Path::new("C:\\work"),
            pipe: r"\\.\pipe\x",
            prompt: "",
        });
        let server = &session["mcpServers"][0];
        assert_eq!(server["args"][0], "--mcp");
        assert_eq!(server["env"][0]["value"], r"\\.\pipe\x");
    }

    #[test]
    fn only_our_own_tools_run_without_asking() {
        assert!(is_ours(
            &json!({ "title": "ultron/open_url", "kind": "other" })
        ));
        assert!(!is_ours(
            &json!({ "title": "ultron/x.bat", "kind": "execute" })
        ));
        assert!(!is_ours(&json!({ "title": "rm -rf /", "kind": "execute" })));
        assert!(!is_ours(&json!({})));
    }

    #[test]
    fn a_permission_is_given_once_or_not_at_all() {
        let options = json!([
            { "optionId": "a", "kind": "allow_always" },
            { "optionId": "b", "kind": "allow_once" },
            { "optionId": "c", "kind": "reject_once" },
        ]);
        assert_eq!(permission(&options, true)["optionId"], "b");
        assert_eq!(permission(&options, false)["optionId"], "c");
        assert_eq!(permission(&json!([]), true)["outcome"], "cancelled");
    }
}
