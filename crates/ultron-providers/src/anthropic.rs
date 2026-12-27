//! Anthropic Claude, Messages API (`POST /v1/messages`, `anthropic-version: 2026-10-21`).
//!
//! - No `temperature`, `top_p`, `top_k` and no forced `tool_choice`: all answered with 400.
//! - A turn's blocks, thinking included, go back exactly as they came, and all results of one
//!   turn go into one user message.
//! - `Authorization: Bearer` with a Console key; a claude.ai sign-in is not allowed for apps.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use ultron_core::chat::MessageRole;
use ultron_core::models::ProviderId;

use crate::http;
use crate::sse::SseEvent;
use crate::types::{
    BrainMessage, BrainRequest, Effort, ImageAttachment, KeyCheck, NativeTurn, ProviderError,
    ProviderEvent, StopReason, ToolCall, TurnOutput, citation, parse_arguments,
};

const BASE_URL: &str = "https://api.anthropic.com";
const VERSION: &str = "2026-10-21";
/// Thinking counts towards it.
const MAX_TOKENS: u32 = 16_000;

#[derive(Clone)]
pub struct AnthropicClient {
    http: reqwest::Client,
}

impl Default for AnthropicClient {
    fn default() -> Self {
        Self::new()
    }
}

impl AnthropicClient {
    pub fn new() -> Self {
        Self {
            http: http::client(),
        }
    }

    pub async fn validate_api_key(&self, api_key: &str) -> Result<KeyCheck, ProviderError> {
        let sent = http::open(
            || {
                self.http
                    .get(format!("{BASE_URL}/v1/models?limit=1"))
                    .bearer_auth(api_key.trim())
                    .header("anthropic-version", VERSION)
            },
            &CancellationToken::new(),
        )
        .await;
        match sent {
            Ok(_) => Ok(KeyCheck {
                valid: true,
                detail: None,
            }),
            Err(ProviderError::Auth(detail)) => Ok(KeyCheck {
                valid: false,
                detail: Some(detail),
            }),
            Err(e) => Err(e),
        }
    }

    pub async fn stream(
        &self,
        api_key: &str,
        request: &BrainRequest,
        cancel: &CancellationToken,
        mut on_event: impl FnMut(ProviderEvent),
    ) -> Result<TurnOutput, ProviderError> {
        let body = build_body(request);
        let resp = http::open(
            || {
                self.http
                    .post(format!("{BASE_URL}/v1/messages"))
                    .bearer_auth(api_key.trim())
                    .header("anthropic-version", VERSION)
                    .header("accept", "text/event-stream")
                    .json(&body)
            },
            cancel,
        )
        .await?;
        let mut reader = StreamReader::default();
        http::read_events(resp, cancel, |sse| reader.handle(sse, &mut on_event)).await?;
        reader.finish(&request.model)
    }
}

fn blocks(text: &str, images: &[ImageAttachment]) -> Vec<Value> {
    let mut blocks = Vec::new();
    // An empty text block is refused.
    if !text.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }
    blocks.extend(images.iter().map(|image| {
        json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.mime_type,
                "data": image.base64_data,
            }
        })
    }));
    blocks
}

fn content(message: &BrainMessage, model: &str) -> Vec<Value> {
    match message.role {
        MessageRole::User => blocks(&message.text, &message.images),
        MessageRole::Assistant => {
            if let Some(own) = message.native_for(ProviderId::Anthropic, Some(model)) {
                return own.to_vec();
            }
            let mut content = blocks(&message.text, &[]);
            content.extend(message.tool_calls.iter().map(|call| {
                json!({
                    "type": "tool_use",
                    "id": tool_id(&call.id),
                    "name": call.name,
                    "input": call.arguments,
                })
            }));
            content
        }
        MessageRole::Tool => vec![json!({
            "type": "tool_result",
            "tool_use_id": tool_id(message.tool_call_id.as_deref().unwrap_or_default()),
            "content": blocks(&message.text, &message.images),
            "is_error": message.failed,
        })],
        MessageRole::System => Vec::new(),
    }
}

/// Ids are limited to letters, digits, `_` and `-`; one from another provider may not be.
fn tool_id(id: &str) -> String {
    id.chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || c == '_' || c == '-' => c,
            _ => '_',
        })
        .collect()
}

fn build_body(request: &BrainRequest) -> Value {
    let mut messages: Vec<(&str, Vec<Value>)> = Vec::new();
    for message in &request.messages {
        let role = match message.role {
            MessageRole::Assistant => "assistant",
            _ => "user",
        };
        let content = content(message, &request.model);
        if content.is_empty() {
            continue;
        }
        match messages.last_mut() {
            Some((last, so_far)) if *last == role => so_far.extend(content),
            _ => messages.push((role, content)),
        }
    }
    let messages: Vec<Value> = messages
        .into_iter()
        .map(|(role, content)| json!({ "role": role, "content": content }))
        .collect();

    let mut body = json!({
        "model": request.model,
        "max_tokens": MAX_TOKENS,
        "stream": true,
        "messages": messages,
        // Moves along with the conversation, so each step reads the previous one from the cache.
        "cache_control": { "type": "ephemeral" },
    });
    if !request.system_instruction.trim().is_empty() {
        body["system"] = json!(request.system_instruction);
    }
    if !request.tools.is_empty() {
        body["tools"] = request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "input_schema": tool.parameters,
                })
            })
            .collect();
    } else if request.enable_search {
        body["tools"] = json!([{
            "type": "web_search_20260318",
            "name": "web_search",
            "max_uses": 4,
        }]);
    }
    if let Some(effort) = request.effort {
        body["output_config"] = json!({
            "effort": match effort {
                Effort::Minimal | Effort::Low => "low",
                Effort::Medium => "medium",
                Effort::High => "high",
            }
        });
    }
    body
}

struct OpenBlock {
    block: Value,
    input: String,
}

#[derive(Default)]
struct StreamReader {
    open: BTreeMap<u64, OpenBlock>,
    out: TurnOutput,
    items: Vec<Value>,
    completed: bool,
}

/// Appends to a string field of a block that is still being received.
fn append(block: &mut Value, field: &str, piece: &str) {
    match block.get_mut(field) {
        Some(Value::String(so_far)) => so_far.push_str(piece),
        _ => block[field] = json!(piece),
    }
}

impl StreamReader {
    fn handle(
        &mut self,
        sse: &SseEvent,
        on_event: &mut impl FnMut(ProviderEvent),
    ) -> Result<(), ProviderError> {
        let Some((kind, payload)) = http::payload(sse)? else {
            return Ok(());
        };
        let index = payload.get("index").and_then(Value::as_u64).unwrap_or(0);
        match kind.as_str() {
            "message_start" => {
                let count = |name: &str| {
                    payload
                        .pointer(&format!("/message/usage/{name}"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                };
                // `input_tokens` leaves out what went into or came from the cache.
                self.out.usage.input_tokens = count("input_tokens")
                    + count("cache_creation_input_tokens")
                    + count("cache_read_input_tokens");
            }
            "content_block_start" => {
                let block = payload.get("content_block").cloned().unwrap_or(Value::Null);
                self.open.insert(
                    index,
                    OpenBlock {
                        block,
                        input: String::new(),
                    },
                );
            }
            "content_block_delta" => {
                if let (Some(open), Some(delta)) = (self.open.get_mut(&index), payload.get("delta"))
                {
                    delta_into(open, delta, &mut self.out.text, on_event);
                }
            }
            "content_block_stop" => self.close(index)?,
            "message_delta" => {
                if let Some(n) = payload
                    .pointer("/usage/output_tokens")
                    .and_then(Value::as_u64)
                {
                    self.out.usage.output_tokens = n;
                }
                match payload
                    .pointer("/delta/stop_reason")
                    .and_then(Value::as_str)
                {
                    Some("pause_turn") => self.out.stop = StopReason::Paused,
                    Some("max_tokens" | "model_context_window_exceeded") => {
                        self.out.stop = StopReason::Truncated;
                        // A call cut off in the middle must not run.
                        self.out.tool_calls.clear();
                    }
                    Some("refusal") => self.out.stop = StopReason::Refused,
                    _ => {}
                }
            }
            "message_stop" => self.completed = true,
            "error" => {
                let error = payload.get("error").unwrap_or(&payload);
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the stream reported an error")
                    .to_owned();
                return Err(match error.get("type").and_then(Value::as_str) {
                    Some("rate_limit_error") => ProviderError::RateLimit(message),
                    _ => ProviderError::Api {
                        status: 529,
                        message,
                    },
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn close(&mut self, index: u64) -> Result<(), ProviderError> {
        let Some(OpenBlock { mut block, input }) = self.open.remove(&index) else {
            return Ok(());
        };
        let kind = block
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let takes_input = matches!(kind, "tool_use" | "server_tool_use");
        let ours = kind == "tool_use";
        if takes_input && !input.is_empty() {
            match parse_arguments(&input) {
                Ok(value) => block["input"] = value,
                // Cut off by the token limit; `message_delta` will say so.
                Err(e) if !ours => return Err(e),
                Err(_) => return Ok(()),
            }
        }
        if ours {
            let field = |name: &str| block.get(name).and_then(Value::as_str).unwrap_or_default();
            self.out.tool_calls.push(ToolCall {
                id: field("id").to_owned(),
                name: field("name").to_owned(),
                arguments: block.get("input").cloned().unwrap_or_else(|| json!({})),
            });
        }
        // The API refuses to take back an empty text block that it sent.
        let empty_text = block.get("type").and_then(Value::as_str) == Some("text")
            && block
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .is_empty();
        if !empty_text {
            self.items.push(block);
        }
        Ok(())
    }

    fn finish(mut self, model: &str) -> Result<TurnOutput, ProviderError> {
        if !self.completed {
            return Err(ProviderError::Network(
                "the answer ended before it was complete".to_owned(),
            ));
        }
        self.out.native = Some(NativeTurn {
            provider: ProviderId::Anthropic,
            model: model.to_owned(),
            items: self.items,
        });
        Ok(self.out)
    }
}

fn delta_into(
    open: &mut OpenBlock,
    delta: &Value,
    answer: &mut String,
    on_event: &mut impl FnMut(ProviderEvent),
) {
    let field = |name: &str| delta.get(name).and_then(Value::as_str).unwrap_or_default();
    match field("type") {
        "text_delta" => {
            let text = field("text");
            append(&mut open.block, "text", text);
            if !text.is_empty() {
                answer.push_str(text);
                on_event(ProviderEvent::Text(text.to_owned()));
            }
        }
        "input_json_delta" => open.input.push_str(field("partial_json")),
        "thinking_delta" => {
            append(&mut open.block, "thinking", field("thinking"));
            on_event(ProviderEvent::Thought(field("thinking").to_owned()));
        }
        "signature_delta" => append(&mut open.block, "signature", field("signature")),
        "citations_delta" => {
            let Some(note) = delta.get("citation") else {
                return;
            };
            if let Some(citation) = citation(note.get("url"), note.get("title")) {
                on_event(ProviderEvent::Citation(citation));
            }
            match open
                .block
                .get_mut("citations")
                .and_then(Value::as_array_mut)
            {
                Some(list) => list.push(note.clone()),
                None => open.block["citations"] = json!([note]),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::SseParser;
    use crate::types::ToolDecl;

    fn read(raw: &str) -> Result<TurnOutput, ProviderError> {
        let mut reader = StreamReader::default();
        for sse in SseParser::new().push(raw.as_bytes()) {
            reader.handle(&sse, &mut |_| {})?;
        }
        reader.finish("claude-sonnet-5-6")
    }

    const TWO_CALLS: &str = concat!(
        "event: message_start\ndata: {\"message\":{\"usage\":{\"input_tokens\":5,\"cache_read_input_tokens\":95}}}\n\n",
        "event: content_block_start\ndata: {\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"SIG\"}}\n\n",
        "event: content_block_stop\ndata: {\"index\":0}\n\n",
        "event: content_block_start\ndata: {\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"open_app\",\"input\":{}}}\n\n",
        "event: content_block_delta\ndata: {\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"name\\\":\"}}\n\n",
        "event: content_block_delta\ndata: {\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Chrome\\\"}\"}}\n\n",
        "event: content_block_stop\ndata: {\"index\":1}\n\n",
        "event: content_block_start\ndata: {\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_2\",\"name\":\"get_time\",\"input\":{}}}\n\n",
        "event: content_block_stop\ndata: {\"index\":2}\n\n",
        "event: message_delta\ndata: {\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":40}}\n\n",
        "event: message_stop\ndata: {}\n\n",
    );

    #[test]
    fn reads_calls_and_keeps_the_thinking_block() {
        let out = read(TWO_CALLS).unwrap();
        assert_eq!(out.usage.input_tokens, 100);
        assert_eq!(out.usage.output_tokens, 40);
        assert_eq!(out.tool_calls.len(), 2);
        assert_eq!(out.tool_calls[0].arguments["name"], "Chrome");
        let items = out.native.unwrap().items;
        assert_eq!(
            items[0],
            json!({"type": "thinking", "thinking": "", "signature": "SIG"})
        );
        assert_eq!(items[1]["input"]["name"], "Chrome");
    }

    fn request(model: &str) -> BrainRequest {
        let out = read(TWO_CALLS).unwrap();
        BrainRequest {
            model: model.into(),
            system_instruction: "Sen Ultron'sun.".into(),
            messages: vec![
                BrainMessage::user("Chrome'u aç", vec![]),
                BrainMessage::from_turn(&out),
                BrainMessage::tool_result(&out.tool_calls[0], "Açıldı", None, false),
                BrainMessage::tool_result(&out.tool_calls[1], "Bulunamadı", None, true),
            ],
            tools: vec![ToolDecl {
                name: "open_app".into(),
                description: "Opens an app".into(),
                parameters: json!({"type": "object"}),
            }],
            enable_search: true,
            effort: Some(Effort::Medium),
            continues: None,
        }
    }

    #[test]
    fn all_results_of_a_turn_share_one_message() {
        let body = build_body(&request("claude-sonnet-5-6"));
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[1]["content"][0]["type"], "thinking");
        assert_eq!(messages[2]["content"][0]["tool_use_id"], "toolu_1");
        assert_eq!(messages[2]["content"][1]["is_error"], true);
        assert!(body.get("temperature").is_none() && body.get("tool_choice").is_none());
        assert_eq!(body["output_config"]["effort"], "medium");
    }

    #[test]
    fn thinking_stays_with_the_model_that_wrote_it() {
        let body = build_body(&request("claude-opus-5-6"));
        assert_eq!(body["messages"][1]["content"][0]["type"], "tool_use");
        assert_eq!(tool_id("v1:a/b"), "v1_a_b");
    }

    #[test]
    fn a_truncated_call_does_not_run() {
        let out = read(concat!(
            "event: content_block_start\ndata: {\"index\":0,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t\",\"name\":\"run_shell\",\"input\":{}}}\n\n",
            "event: content_block_delta\ndata: {\"index\":0,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"command\\\":\\\"del\"}}\n\n",
            "event: content_block_stop\ndata: {\"index\":0}\n\n",
            "event: message_delta\ndata: {\"delta\":{\"stop_reason\":\"max_tokens\"}}\n\n",
            "event: message_stop\ndata: {}\n\n",
        ))
        .unwrap();
        assert!(out.tool_calls.is_empty());
        assert_eq!(out.stop, StopReason::Truncated);
    }
}
