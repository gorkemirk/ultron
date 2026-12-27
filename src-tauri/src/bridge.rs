//! A turn answered by an agent in its vendor's own program (Antigravity, Claude Code).
//!
//! The program runs the loop, Ultron gives it tools: a named pipe with a random name exists for
//! the length of the turn, and every call that arrives there goes through the same gate as the
//! calls of our own agent.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::mpsc;
use ultron_bridge::mcp_server::{self, Request};
use ultron_bridge::{AgentEvent, BridgeError, antigravity};
use ultron_core::chat::{MessageRole, SafetyTier, ToolTrace};
use ultron_core::models::ProviderId;
use ultron_core::paths;
use ultron_providers::{BrainMessage, CancellationToken, ProviderError, ToolCall};
use ultron_tools::ImageBudget;

use crate::agent;

/// How much of the earlier conversation is told to the agent again.
const HISTORY_CHARS: usize = 12_000;

pub struct Task<'a> {
    pub message_id: &'a str,
    pub instructions: &'a str,
    pub messages: &'a [BrainMessage],
    pub cancel: &'a CancellationToken,
}

pub enum Event {
    Text(String),
    Tool(ToolTrace),
}

/// Runs the turn to its end. Stopping it ends the program.
pub async fn run_turn(
    app: &AppHandle,
    provider: ProviderId,
    task: Task<'_>,
    mut on_event: impl FnMut(Event),
) -> Result<(), ProviderError> {
    let failed = |error: std::io::Error| ProviderError::Protocol(error.to_string());
    let folder = paths::data_dir().join("agents").join(provider.as_str());
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let ultron = std::env::current_exe().map_err(failed)?;

    let pipe = format!(r"\\.\pipe\ultron-tools-{}", uuid::Uuid::new_v4().simple());
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&pipe)
        .map_err(failed)?;

    let tainted = AtomicBool::new(false);
    let (events, mut happened) = mpsc::unbounded_channel();
    let report = |event: AgentEvent| match event {
        AgentEvent::Text(text) => {
            let _ = events.send(Event::Text(text));
        }
        AgentEvent::ForeignTool => tainted.store(true, Ordering::SeqCst),
    };

    let prompt = prompt(task.messages);
    let work = async {
        match provider {
            ProviderId::Antigravity => {
                let agy = antigravity::find_agy_exe()
                    .ok_or_else(|| BridgeError::SignIn("agy is not installed".to_owned()))?;
                let prompt = format!("{}\n\n{prompt}", task.instructions);
                let turn = antigravity::Turn {
                    agy_exe: &agy,
                    ultron_exe: &ultron,
                    folder: &folder,
                    pipe: &pipe,
                    prompt: &prompt,
                };
                antigravity::run_turn(turn, report, |wish| {
                    let tainted = tainted.load(Ordering::SeqCst);
                    async move {
                        let question = agent::Question {
                            tool: "antigravity",
                            tier: SafetyTier::T2,
                            summary: wish.lines().next().unwrap_or_default().to_owned(),
                            details: wish,
                            tainted,
                        };
                        agent::confirm(app, question, task.cancel).await
                    }
                })
                .await
            }
            #[cfg(feature = "claude-code-bridge")]
            ProviderId::ClaudeCode => {
                use ultron_bridge::claude_code;
                let claude = claude_code::find_claude_exe()
                    .ok_or_else(|| BridgeError::SignIn("Claude Code is not installed".into()))?;
                let turn = claude_code::Turn {
                    claude_exe: &claude,
                    ultron_exe: &ultron,
                    folder: &folder,
                    pipe: &pipe,
                    instructions: task.instructions,
                    prompt: &prompt,
                };
                claude_code::run_turn(turn, report).await
            }
            other => Err(BridgeError::Failed(format!(
                "{} has no program of its own here",
                other.as_str()
            ))),
        }
    };

    let ended = {
        let tools = serve(app, server, &task, &tainted, &events);
        tokio::pin!(work, tools);
        let mut serving = true;
        loop {
            tokio::select! {
                biased;
                () = task.cancel.cancelled() => return Err(ProviderError::Cancelled),
                Some(event) = happened.recv() => on_event(event),
                result = &mut work => break result,
                result = &mut tools, if serving => {
                    serving = false;
                    if let Err(error) = result {
                        tracing::warn!(%error, "the agent lost its tools");
                    }
                }
            }
        }
    };
    while let Ok(event) = happened.try_recv() {
        on_event(event);
    }
    ended.map_err(|error| match error {
        BridgeError::SignIn(why) => ProviderError::Auth(why),
        BridgeError::Limit(why) => ProviderError::RateLimit(why),
        BridgeError::Failed(why) => ProviderError::Protocol(why),
    })
}

/// Answers the agent's MCP requests, one after the other.
async fn serve(
    app: &AppHandle,
    mut pipe: NamedPipeServer,
    task: &Task<'_>,
    tainted: &AtomicBool,
    events: &mpsc::UnboundedSender<Event>,
) -> std::io::Result<()> {
    pipe.connect().await?;
    let (reader, mut writer) = tokio::io::split(&mut pipe);
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        let answer = match mcp_server::read(&line, tools) {
            Request::Notice => continue,
            Request::Answer(answer) => answer,
            Request::Call {
                id,
                name,
                arguments,
            } => {
                let call = ToolCall {
                    id: uuid::Uuid::new_v4().to_string(),
                    name,
                    arguments,
                };
                let outcome = agent::run(
                    app,
                    agent::Call {
                        message_id: task.message_id,
                        call: &call,
                        tainted: tainted.load(Ordering::SeqCst),
                        budget: ImageBudget::API,
                        cancel: task.cancel,
                    },
                )
                .await;
                if outcome.tainted {
                    tainted.store(true, Ordering::SeqCst);
                }
                let _ = events.send(Event::Tool(outcome.trace));
                let image = outcome.image.as_ref();
                mcp_server::tool_result(
                    id,
                    &outcome.text,
                    image.map(|image| (image.mime, image.base64.as_str())),
                    outcome.failed,
                )
            }
        };
        writer.write_all(format!("{answer}\n").as_bytes()).await?;
        writer.flush().await?;
    }
    Ok(())
}

fn tools() -> Vec<(String, String, serde_json::Value)> {
    agent::declarations()
        .into_iter()
        .map(|tool| (tool.name, tool.description, tool.parameters))
        .collect()
}

/// The program starts from nothing at every turn, so the conversation goes along as text.
fn prompt(messages: &[BrainMessage]) -> String {
    let Some((last, earlier)) = messages.split_last() else {
        return String::new();
    };
    let mut left = HISTORY_CHARS;
    let mut lines = Vec::new();
    for message in earlier.iter().rev() {
        let who = match message.role {
            MessageRole::User => "User",
            MessageRole::Assistant => "You",
            _ => continue,
        };
        let line = format!("{who}: {}", message.text.trim());
        let Some(rest) = left.checked_sub(line.chars().count()) else {
            break;
        };
        left = rest;
        lines.push(line);
    }
    if lines.is_empty() {
        return last.text.clone();
    }
    lines.reverse();
    format!(
        "The conversation so far:\n{}\n\nThe user's message to answer now:\n{}",
        lines.join("\n"),
        last.text
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_first_message_goes_as_it_is() {
        assert_eq!(
            prompt(&[BrainMessage::user("Merhaba", Vec::new())]),
            "Merhaba"
        );
        assert_eq!(prompt(&[]), "");
    }

    #[test]
    fn the_newest_part_of_a_long_conversation_is_kept() {
        let long = "x".repeat(HISTORY_CHARS);
        let text = prompt(&[
            BrainMessage::user(long.as_str(), Vec::new()),
            BrainMessage::user("one", Vec::new()),
            BrainMessage::user("two", Vec::new()),
        ]);
        assert!(text.contains("User: one"));
        assert!(!text.contains("xxx"));
        assert!(text.ends_with("two"));
    }
}
