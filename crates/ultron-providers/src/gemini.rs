//! Google Gemini, Interactions API (`POST /v1beta/interactions`).
//!
//! Checked against aistudio.google.com/docs on 2026-12-27:
//! - `input` is a list of steps (`user_input`, `model_output`, `function_call`,
//!   `function_result`, `thought`); role/content turns are refused with 400.
//! - Within one task the server keeps the conversation (`previous_interaction_id`), so a step
//!   uploads only the new tool results. If that fails the whole history is sent instead, and
//!   then the model's own steps go back exactly as they came, thoughts included.
//! - Gemini 4 refuses `temperature`, `top_p` and `top_k`.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use ultron_core::chat::MessageRole;
use ultron_core::models::ProviderId;

use crate::http;
use crate::sse::SseEvent;
use crate::types::{
    BrainMessage, BrainRequest, Effort, ImageAttachment, KeyCheck, NativeTurn, ProviderError,
    ProviderEvent, ToolCall, TurnOutput, citation, parse_arguments,
};

const BASE_URL: &str = "https://generativelanguage.googleapis.com";

#[derive(Clone)]
pub struct GeminiClient {
    http: reqwest::Client,
}

impl Default for GeminiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl GeminiClient {
    pub fn new() -> Self {
        Self {
            http: http::client(),
        }
    }

    /// Asks Google whether the key is accepted.
    pub async fn validate_api_key(&self, api_key: &str) -> Result<KeyCheck, ProviderError> {
        let sent = http::open(
            || {
                self.http
                    .get(format!("{BASE_URL}/v1beta/models?pageSize=1"))
                    .header("x-goog-api-key", api_key.trim())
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
        let opened = self.open(api_key, &build_body(request), cancel).await;
        let resp = match opened {
            // The server no longer has the conversation (or never stored it): send all of it.
            Err(ProviderError::Api { status, message })
                if request.continues.is_some() && matches!(status, 400 | 404) =>
            {
                tracing::info!(status, %message, "Gemini cannot continue, sending the history");
                let whole = BrainRequest {
                    continues: None,
                    ..request.clone()
                };
                self.open(api_key, &build_body(&whole), cancel).await?
            }
            other => other?,
        };
        let mut reader = StreamReader::new(&request.model);
        http::read_events(resp, cancel, |sse| reader.handle(sse, &mut on_event)).await?;
        reader.finish()
    }

    async fn open(
        &self,
        api_key: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> Result<reqwest::Response, ProviderError> {
        http::open(
            || {
                self.http
                    .post(format!("{BASE_URL}/v1beta/interactions"))
                    .header("x-goog-api-key", api_key.trim())
                    .header("accept", "text/event-stream")
                    .json(body)
            },
            cancel,
        )
        .await
    }
}

fn content(text: &str, images: &[ImageAttachment]) -> Vec<Value> {
    let mut content = Vec::new();
    if !text.is_empty() {
        content.push(json!({ "type": "text", "text": text }));
    }
    content.extend(images.iter().map(
        |image| json!({ "type": "image", "mime_type": image.mime_type, "data": image.base64_data }),
    ));
    content
}

fn steps(message: &BrainMessage, out: &mut Vec<Value>) {
    match message.role {
        MessageRole::User => out.push(json!({
            "type": "user_input",
            "content": content(&message.text, &message.images),
        })),
        MessageRole::Assistant => {
            if let Some(items) = message.native_for(ProviderId::Gemini, None) {
                out.extend_from_slice(items);
                return;
            }
            if !message.text.is_empty() {
                out.push(json!({
                    "type": "model_output",
                    "content": content(&message.text, &[]),
                }));
            }
            out.extend(message.tool_calls.iter().map(|call| {
                json!({
                    "type": "function_call",
                    "id": call.id,
                    "name": call.name,
                    "arguments": call.arguments,
                })
            }));
        }
        MessageRole::Tool => out.push(json!({
            "type": "function_result",
            "call_id": message.tool_call_id,
            "name": message.tool_name,
            "result": content(&message.text, &message.images),
        })),
        MessageRole::System => {}
    }
}

fn build_body(request: &BrainRequest) -> Value {
    let known = request.continues.as_ref().map_or(0, |c| c.known_messages);
    let mut input = Vec::new();
    for message in request.messages.iter().skip(known) {
        steps(message, &mut input);
    }

    let mut body = json!({ "model": request.model, "input": input, "stream": true });
    if let Some(continues) = &request.continues {
        body["previous_interaction_id"] = json!(continues.interaction_id);
    }
    if !request.system_instruction.trim().is_empty() {
        body["system_instruction"] = json!(request.system_instruction);
    }
    // Search next to our own functions is a preview that free keys do not have.
    let tools: Vec<Value> = if request.tools.is_empty() && request.enable_search {
        vec![json!({ "type": "google_search" })]
    } else {
        request
            .tools
            .iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": tool.parameters,
                })
            })
            .collect()
    };
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
    }
    if let Some(effort) = request.effort {
        body["generation_config"] = json!({
            "thinking_level": match effort {
                Effort::Minimal => "minimal",
                Effort::Low => "low",
                Effort::Medium => "medium",
                Effort::High => "high",
            }
        });
    }
    body
}

/// One step being received. `step.start` brings its skeleton, deltas fill it in.
struct OpenStep {
    step: Value,
    arguments: String,
}

struct StreamReader {
    model: String,
    open: BTreeMap<u64, OpenStep>,
    out: TurnOutput,
    items: Vec<Value>,
    completed: bool,
}

impl StreamReader {
    fn new(model: &str) -> Self {
        Self {
            model: model.to_owned(),
            open: BTreeMap::new(),
            out: TurnOutput::default(),
            items: Vec::new(),
            completed: false,
        }
    }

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
            "interaction.created" => {
                self.out.interaction_id = payload
                    .pointer("/interaction/id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                    .map(str::to_owned);
            }
            "step.start" => {
                let step = payload.get("step").cloned().unwrap_or_else(|| json!({}));
                // A step may already carry its first piece of text.
                if let Some(blocks) = step.get("content").and_then(Value::as_array) {
                    for block in blocks {
                        self.text(block, on_event);
                    }
                }
                self.open.insert(
                    index,
                    OpenStep {
                        step,
                        arguments: String::new(),
                    },
                );
            }
            "step.delta" => {
                if let Some(delta) = payload.get("delta") {
                    self.delta(index, delta, on_event);
                }
            }
            "step.stop" => self.close(index)?,
            "interaction.completed" => {
                let interaction = payload.get("interaction").unwrap_or(&payload);
                let count = |name: &str| {
                    interaction
                        .pointer(&format!("/usage/{name}"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                };
                self.out.usage.input_tokens = count("total_input_tokens");
                // Thinking is billed as output.
                self.out.usage.output_tokens =
                    count("total_output_tokens") + count("total_thought_tokens");
                if interaction.get("status").and_then(Value::as_str) == Some("failed") {
                    return Err(ProviderError::Protocol("the interaction failed".to_owned()));
                }
                self.completed = true;
            }
            "error" => {
                let error = payload.get("error").unwrap_or(&payload);
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("the stream reported an error")
                    .to_owned();
                let code = error.get("code");
                let status = code.and_then(Value::as_u64).unwrap_or(500) as u16;
                let limited = status == 429
                    || code.and_then(Value::as_str).is_some_and(|c| {
                        c.contains("exhausted") || c.contains("rate") || c.contains("quota")
                    });
                return Err(if limited {
                    ProviderError::RateLimit(message)
                } else {
                    http::classify(status, &message)
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, block: &Value, on_event: &mut impl FnMut(ProviderEvent)) {
        if let Some(text) = block.get("text").and_then(Value::as_str)
            && !text.is_empty()
        {
            self.out.text.push_str(text);
            on_event(ProviderEvent::Text(text.to_owned()));
        }
        for note in block
            .get("annotations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(citation) = citation(note.get("url"), note.get("title")) {
                on_event(ProviderEvent::Citation(citation));
            }
        }
    }

    fn delta(&mut self, index: u64, delta: &Value, on_event: &mut impl FnMut(ProviderEvent)) {
        let kind = delta
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if kind == "text" || kind.contains("annotation") {
            self.text(delta, on_event);
        }
        let Some(open) = self.open.get_mut(&index) else {
            return;
        };
        let step = &mut open.step;
        match kind {
            "text" => {
                let text = delta
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match step.pointer_mut("/content/0/text") {
                    Some(Value::String(so_far)) => so_far.push_str(text),
                    _ => step["content"] = json!([{ "type": "text", "text": text }]),
                }
            }
            "arguments_delta" => {
                if let Some(piece) = delta.get("arguments").and_then(Value::as_str) {
                    open.arguments.push_str(piece);
                }
            }
            "thought_signature" => step["signature"] = delta["signature"].clone(),
            "thought_summary" => {
                let block = delta.get("content").unwrap_or(delta);
                if let Some(text) = block.get("text").and_then(Value::as_str) {
                    on_event(ProviderEvent::Thought(text.to_owned()));
                }
                if let Some(summary) = step.get_mut("summary").and_then(Value::as_array_mut) {
                    summary.push(block.clone());
                } else {
                    step["summary"] = json!([block]);
                }
            }
            // The built-in tools send whole fields (`arguments`, `signature`, `result`) at once.
            _ => {
                if let (Some(step), Some(fields)) = (step.as_object_mut(), delta.as_object()) {
                    for (name, value) in fields.iter().filter(|(name, _)| *name != "type") {
                        step.insert(name.clone(), value.clone());
                    }
                }
            }
        }
    }

    fn close(&mut self, index: u64) -> Result<(), ProviderError> {
        let Some(OpenStep {
            mut step,
            arguments,
        }) = self.open.remove(&index)
        else {
            return Ok(());
        };
        if step.get("type").and_then(Value::as_str) == Some("function_call") {
            if !arguments.is_empty() {
                step["arguments"] = parse_arguments(&arguments)?;
            }
            let name = step.get("name").and_then(Value::as_str).unwrap_or_default();
            let id = step.get("id").and_then(Value::as_str).unwrap_or_default();
            if name.is_empty() || id.is_empty() {
                return Err(ProviderError::Protocol(
                    "a tool call came without a name or an id".to_owned(),
                ));
            }
            self.out.tool_calls.push(ToolCall {
                id: id.to_owned(),
                name: name.to_owned(),
                arguments: step.get("arguments").cloned().unwrap_or_else(|| json!({})),
            });
        }
        self.items.push(step);
        Ok(())
    }

    fn finish(mut self) -> Result<TurnOutput, ProviderError> {
        if !self.completed {
            return Err(ProviderError::Network(
                "the answer ended before it was complete".to_owned(),
            ));
        }
        self.out.native = Some(NativeTurn {
            provider: ProviderId::Gemini,
            model: self.model,
            items: self.items,
        });
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::SseParser;
    use crate::types::{Continuation, ToolDecl};

    fn read(raw: &str) -> (Result<TurnOutput, ProviderError>, Vec<ProviderEvent>) {
        let mut reader = StreamReader::new("gemini-helium");
        let mut events = Vec::new();
        for sse in SseParser::new().push(raw.as_bytes()) {
            if let Err(e) = reader.handle(&sse, &mut |e| events.push(e)) {
                return (Err(e), events);
            }
        }
        (reader.finish(), events)
    }

    /// The stream of the documentation: a thought, two calls whose pieces are interleaved.
    const TWO_CALLS: &str = concat!(
        "event: interaction.created\n",
        "data: {\"interaction\":{\"id\":\"v1_a\",\"status\":\"in_progress\"},\"event_type\":\"interaction.created\"}\n\n",
        "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"thought\"}}\n\n",
        "event: step.delta\ndata: {\"index\":0,\"delta\":{\"signature\":\"SIG\",\"type\":\"thought_signature\"}}\n\n",
        "event: step.stop\ndata: {\"index\":0}\n\n",
        "event: step.start\ndata: {\"index\":1,\"step\":{\"id\":\"c1\",\"type\":\"function_call\",\"name\":\"open_app\",\"arguments\":{}}}\n\n",
        "event: step.start\ndata: {\"index\":2,\"step\":{\"id\":\"c2\",\"type\":\"function_call\",\"name\":\"get_time\",\"arguments\":{}}}\n\n",
        "event: step.delta\ndata: {\"index\":1,\"delta\":{\"arguments\":\"{\\\"name\\\":\\\"Not \",\"type\":\"arguments_delta\"}}\n\n",
        "event: step.delta\ndata: {\"index\":1,\"delta\":{\"arguments\":\"Defteri\\\"}\",\"type\":\"arguments_delta\"}}\n\n",
        "event: step.stop\ndata: {\"index\":2}\n\n",
        "event: step.stop\ndata: {\"index\":1}\n\n",
        "event: interaction.completed\n",
        "data: {\"interaction\":{\"id\":\"v1_a\",\"status\":\"requires_action\",\"usage\":{\"total_input_tokens\":138,\"total_output_tokens\":20,\"total_thought_tokens\":141}}}\n\n",
        "event: done\ndata: [DONE]\n\n",
    );

    #[test]
    fn interleaved_calls_keep_their_own_arguments() {
        let (out, _) = read(TWO_CALLS);
        let out = out.unwrap();
        assert_eq!(out.interaction_id.as_deref(), Some("v1_a"));
        assert_eq!(out.usage.input_tokens, 138);
        assert_eq!(out.usage.output_tokens, 161);
        let app = out.tool_calls.iter().find(|c| c.id == "c1").unwrap();
        assert_eq!(app.arguments["name"], "Not Defteri");
        let time = out.tool_calls.iter().find(|c| c.id == "c2").unwrap();
        assert_eq!(time.arguments, json!({}));
        let items = &out.native.as_ref().unwrap().items;
        assert_eq!(items[0], json!({"type": "thought", "signature": "SIG"}));
    }

    #[test]
    fn text_arrives_in_pieces_with_sources() {
        let (out, events) = read(concat!(
            "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"model_output\"}}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Merhaba \"}}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"dünya\",\"annotations\":[{\"type\":\"url_citation\",\"url\":\"https://tcmb.gov.tr\",\"title\":\"TCMB\"}]}}\n\n",
            "event: step.stop\ndata: {\"index\":0}\n\n",
            "event: interaction.completed\ndata: {\"interaction\":{\"status\":\"completed\"}}\n\n",
        ));
        let out = out.unwrap();
        assert_eq!(out.text, "Merhaba dünya");
        assert_eq!(
            out.native.unwrap().items,
            [
                json!({"type": "model_output", "content": [{"type": "text", "text": "Merhaba dünya"}]})
            ]
        );
        assert!(matches!(&events[2], ProviderEvent::Citation(c) if c.url == "https://tcmb.gov.tr"));
    }

    #[test]
    fn a_cut_off_stream_is_an_error() {
        let (out, _) =
            read("event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"thought\"}}\n\n");
        assert!(matches!(out, Err(ProviderError::Network(_))));
        let (out, _) = read(
            "event: error\ndata: {\"error\":{\"message\":\"Quota\",\"code\":\"resource_exhausted\"}}\n\n",
        );
        assert!(matches!(out, Err(ProviderError::RateLimit(_))));
    }

    fn request() -> BrainRequest {
        let call = ToolCall {
            id: "c1".into(),
            name: "take_screenshot".into(),
            arguments: json!({}),
        };
        let mut asked = BrainMessage::assistant("");
        asked.tool_calls.push(call.clone());
        let image = ImageAttachment {
            mime_type: "image/jpeg".into(),
            base64_data: "AAAA".into(),
        };
        BrainRequest {
            model: "gemini-helium".into(),
            system_instruction: "Sen Ultron'sun.".into(),
            messages: vec![
                BrainMessage::user("Ekranda ne var?", vec![]),
                asked,
                BrainMessage::tool_result(&call, "Masaüstü", Some(image), false),
            ],
            tools: vec![ToolDecl {
                name: "take_screenshot".into(),
                description: "Looks at the screen".into(),
                parameters: json!({"type": "object"}),
            }],
            enable_search: true,
            effort: Some(Effort::Low),
            continues: None,
        }
    }

    #[test]
    fn the_history_is_sent_as_steps() {
        let body = build_body(&request());
        let kinds: Vec<_> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["user_input", "function_call", "function_result"]);
        assert_eq!(body["input"][2]["result"][1]["type"], "image");
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert_eq!(body["generation_config"], json!({"thinking_level": "low"}));
    }

    #[test]
    fn continuing_sends_only_what_is_new() {
        let mut request = request();
        request.continues = Some(Continuation {
            interaction_id: "v1_a".into(),
            known_messages: 2,
        });
        let body = build_body(&request);
        assert_eq!(body["previous_interaction_id"], "v1_a");
        assert_eq!(body["input"].as_array().unwrap().len(), 1);
        // Instructions and tools are not remembered by the server.
        assert!(body.get("system_instruction").is_some() && body.get("tools").is_some());
    }

    #[test]
    fn own_steps_go_back_untouched() {
        let (out, _) = read(TWO_CALLS);
        let mut request = request();
        request.messages[1] = BrainMessage::from_turn(&out.unwrap());
        let body = build_body(&request);
        assert_eq!(body["input"][1]["type"], "thought");
        assert_eq!(body["input"][1]["signature"], "SIG");
    }
}
