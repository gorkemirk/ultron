//! The user's own Claude Code as the brain (`claude-code-bridge` feature, personal builds only;
//! see rule 7 in CLAUDE.md and `docs/research/16-claude-bridge.md`).
//!
//! An installed, unmodified `claude.exe` runs with its own sign-in: Ultron never installs it and
//! never reads its credentials. It works in an empty folder, without the user's own settings and
//! hooks, with web access and Ultron's tools and nothing else.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::mcp_server::{PIPE_VARIABLE, SERVER_NAME};
use crate::{AgentEvent, BridgeError};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const OWN_TOOLS: &str = "WebSearch,WebFetch";
/// A question to the user can take over a minute.
const TOOL_TIMEOUT_MS: &str = "300000";

pub fn find_claude_exe() -> Option<PathBuf> {
    let native = std::env::var_os("USERPROFILE").map(|profile| {
        PathBuf::from(profile)
            .join(".local")
            .join("bin")
            .join("claude.exe")
    });
    let on_path = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .map(|folder| folder.join("claude.exe"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    native
        .into_iter()
        .chain(on_path)
        .find(|candidate| candidate.is_file())
}

pub struct Turn<'a> {
    pub claude_exe: &'a Path,
    pub ultron_exe: &'a Path,
    pub folder: &'a Path,
    pub pipe: &'a str,
    pub instructions: &'a str,
    pub prompt: &'a str,
}

fn tools_config(turn: &Turn<'_>) -> Value {
    json!({
        "mcpServers": {
            SERVER_NAME: {
                "command": turn.ultron_exe,
                "args": ["--mcp"],
                "env": { PIPE_VARIABLE: turn.pipe },
            }
        }
    })
}

/// Runs one turn. Dropping the future ends the program.
pub async fn run_turn(
    turn: Turn<'_>,
    mut on_event: impl FnMut(AgentEvent),
) -> Result<(), BridgeError> {
    let failed = |e: std::io::Error| BridgeError::Failed(e.to_string());
    let config = turn.folder.join("tools.json");
    std::fs::write(&config, tools_config(&turn).to_string()).map_err(failed)?;

    let mut child = Command::new(turn.claude_exe)
        .current_dir(turn.folder)
        // With one of these set it would bill an API account instead of the subscription.
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .env("MCP_TOOL_TIMEOUT", TOOL_TIMEOUT_MS)
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .arg("--include-partial-messages")
        // The folder has no project settings, and the user's own hooks have no business here.
        .args(["--setting-sources", "project", "--strict-mcp-config"])
        .arg("--mcp-config")
        .arg(&config)
        .args(["--tools", OWN_TOOLS, "--allowedTools"])
        .arg(format!("mcp__{SERVER_NAME},{OWN_TOOLS}"))
        .args(["--append-system-prompt", turn.instructions])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| BridgeError::Failed(format!("Claude Code did not start: {e}")))?;
    let (Some(mut input), Some(output), Some(mut problems)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(BridgeError::Failed("Claude Code has no output".to_owned()));
    };
    // Through stdin: a command line is limited and other programs can read it.
    input
        .write_all(turn.prompt.as_bytes())
        .await
        .map_err(failed)?;
    drop(input);
    let complaint = tokio::spawn(async move {
        let mut text = Vec::new();
        let _ = problems.read_to_end(&mut text).await;
        String::from_utf8_lossy(&text).trim().to_owned()
    });

    let mut lines = BufReader::new(output).lines();
    let mut answered = false;
    while let Some(line) = lines.next_line().await.map_err(failed)? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message["type"] == "result" {
            let text = message["result"].as_str().unwrap_or_default();
            if message["is_error"] == true {
                return Err(BridgeError::from_message(text));
            }
            if !answered && !text.is_empty() {
                on_event(AgentEvent::Text(text.to_owned()));
            }
            let _ = child.kill().await;
            return Ok(());
        }
        if let Some(event) = read_event(&message["event"], answered) {
            answered |= matches!(event, AgentEvent::Text(_));
            on_event(event);
        }
    }
    let complaint = complaint.await.unwrap_or_default();
    Err(BridgeError::from_message(if complaint.is_empty() {
        "Claude Code ended without an answer"
    } else {
        &complaint
    }))
}

fn read_event(event: &Value, answered: bool) -> Option<AgentEvent> {
    match event["type"].as_str()? {
        "content_block_delta" => event["delta"]["text"]
            .as_str()
            .filter(|text| !text.is_empty())
            .map(|text| AgentEvent::Text(text.to_owned())),
        "content_block_start" => match event["content_block"]["type"].as_str()? {
            // What it says after using a tool is a new paragraph.
            "text" if answered => Some(AgentEvent::Text("\n\n".to_owned())),
            "tool_use" => {
                let name = event["content_block"]["name"].as_str().unwrap_or_default();
                (!name.starts_with("mcp__ultron__")).then_some(AgentEvent::ForeignTool)
            }
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_stream() {
        let text = json!({ "type": "content_block_delta", "delta": { "type": "text_delta", "text": "Hi" } });
        assert_eq!(
            read_event(&text, false),
            Some(AgentEvent::Text("Hi".to_owned()))
        );
        let start = |block: Value| json!({ "type": "content_block_start", "content_block": block });
        let fetch = start(json!({ "type": "tool_use", "name": "WebFetch" }));
        assert_eq!(read_event(&fetch, true), Some(AgentEvent::ForeignTool));
        let ours = start(json!({ "type": "tool_use", "name": "mcp__ultron__open_url" }));
        assert_eq!(read_event(&ours, true), None);
        assert_eq!(read_event(&Value::Null, true), None);
    }
}
