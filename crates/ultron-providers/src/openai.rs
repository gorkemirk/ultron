//! OpenAI, Responses API (`POST /v1/responses`), with an API key or with the token of "Continue
//! with ChatGPT".
//!
//! Every request carries the whole conversation and `store: false`: a ChatGPT-plan token accepts
//! nothing else, and with one way of working both kinds of sign-in behave the same. The model's
//! own output items, encrypted reasoning included, go back untouched.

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

const BASE_URL: &str = "https://api.openai.com";

/// Whose allowance pays for the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAiAccess {
    ApiKey,
    ChatGptPlan,
}

impl OpenAiAccess {
    fn provider(self) -> ProviderId {
        match self {
            Self::ApiKey => ProviderId::OpenAi,
            Self::ChatGptPlan => ProviderId::ChatGptPlan,
        }
    }
}

#[derive(Clone)]
pub struct OpenAiClient {
    http: reqwest::Client,
}

impl Default for OpenAiClient {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenAiClient {
    pub fn new() -> Self {
        Self {
            http: http::client(),
        }
    }

    pub async fn validate_api_key(&self, api_key: &str) -> Result<KeyCheck, ProviderError> {
        let sent = http::open(
            || {
                self.http
                    .get(format!("{BASE_URL}/v1/models"))
                    .bearer_auth(api_key.trim())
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

    /// The models a ChatGPT plan may use, best first as the server lists them.
    pub async fn plan_models(&self, token: &str) -> Result<Vec<String>, ProviderError> {
        let resp = http::open(
            || {
                self.http
                    .get(format!("{BASE_URL}/v1/models"))
                    .bearer_auth(token.trim())
            },
            &CancellationToken::new(),
        )
        .await?;
        let list: Value = resp.json().await?;
        Ok(listed_models(&list))
    }

    pub async fn stream(
        &self,
        bearer: &str,
        access: OpenAiAccess,
        request: &BrainRequest,
        cancel: &CancellationToken,
        mut on_event: impl FnMut(ProviderEvent),
    ) -> Result<TurnOutput, ProviderError> {
        let body = build_body(request, access);
        let resp = http::open(
            || {
                self.http
                    .post(format!("{BASE_URL}/v1/responses"))
                    .bearer_auth(bearer.trim())
                    .header("accept", "text/event-stream")
                    .json(&body)
            },
            cancel,
        )
        .await?;
        let mut reader = StreamReader::default();
        http::read_events(resp, cancel, |sse| reader.handle(sse, &mut on_event)).await?;
        reader.finish(access.provider(), &request.model)
    }
}

fn listed_models(list: &Value) -> Vec<String> {
    list.get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| m.get("visibility").and_then(Value::as_str) == Some("list"))
        .filter_map(|m| m.get("slug").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

fn image_part(image: &ImageAttachment) -> Value {
    json!({
        "type": "input_image",
        "image_url": format!("data:{};base64,{}", image.mime_type, image.base64_data),
        // Without it the picture is shrunk and the numbers drawn on a screenshot get lost.
        "detail": "original",
    })
}

fn parts(text: &str, images: &[ImageAttachment]) -> Vec<Value> {
    let mut parts = Vec::new();
    if !text.is_empty() {
        parts.push(json!({ "type": "input_text", "text": text }));
    }
    parts.extend(images.iter().map(image_part));
    parts
}

fn items(message: &BrainMessage, access: OpenAiAccess, model: &str, out: &mut Vec<Value>) {
    match message.role {
        MessageRole::User => {
            out.push(json!({ "role": "user", "content": parts(&message.text, &message.images) }));
        }
        MessageRole::Assistant => {
            if let Some(own) = message.native_for(access.provider(), Some(model)) {
                out.extend_from_slice(own);
                return;
            }
            if !message.text.is_empty() {
                out.push(json!({ "role": "assistant", "content": message.text }));
            }
            out.extend(message.tool_calls.iter().map(|call| {
                let mut item = json!({
                    "type": "function_call",
                    "call_id": call.id,
                    "name": call.name,
                    "arguments": call.arguments.to_string(),
                });
                if access == OpenAiAccess::ChatGptPlan {
                    item["namespace"] = json!(NAMESPACE);
                }
                item
            }));
        }
        MessageRole::Tool => {
            let output = if message.images.is_empty() {
                json!(message.text)
            } else {
                Value::Array(parts(&message.text, &message.images))
            };
            out.push(json!({
                "type": "function_call_output",
                "call_id": message.tool_call_id,
                "output": output,
            }));
        }
        MessageRole::System => {}
    }
}

/// Plan tokens accept functions only inside a namespace.
const NAMESPACE: &str = "ultron";

fn effort(model: &str, effort: Effort) -> &'static str {
    match effort {
        // The small models can answer without thinking at all; the large ones refuse `none`.
        Effort::Minimal if model.contains("terra") || model.contains("luna") => "none",
        Effort::Minimal | Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
    }
}

fn build_body(request: &BrainRequest, access: OpenAiAccess) -> Value {
    let mut input = Vec::new();
    for message in &request.messages {
        items(message, access, &request.model, &mut input);
    }
    let mut body = json!({
        "model": request.model,
        "instructions": request.system_instruction,
        "input": input,
        "stream": true,
        "store": false,
    });
    let functions: Vec<Value> = request
        .tools
        .iter()
        .map(|tool| {
            json!({
                "type": "function",
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
                // Our schemas have optional fields, which strict mode does not allow.
                "strict": false,
            })
        })
        .collect();
    if !functions.is_empty() {
        body["tools"] = match access {
            OpenAiAccess::ApiKey => Value::Array(functions),
            OpenAiAccess::ChatGptPlan => json!([{
                "type": "namespace",
                "name": NAMESPACE,
                "description": "Controls the user's Windows PC and looks things up.",
                "tools": functions,
            }]),
        };
    } else if request.enable_search {
        body["tools"] = json!([{ "type": "web_search" }]);
    }
    if let Some(level) = request.effort {
        body["reasoning"] = json!({ "effort": effort(&request.model, level) });
    }
    body
}

#[derive(Default)]
struct StreamReader {
    out: TurnOutput,
    items: Vec<Value>,
    completed: bool,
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
        match kind.as_str() {
            "response.output_text.delta" | "response.refusal.delta" => {
                if let Some(text) = payload.get("delta").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    self.out.text.push_str(text);
                    on_event(ProviderEvent::Text(text.to_owned()));
                }
            }
            "response.reasoning_summary_text.delta" => {
                if let Some(text) = payload.get("delta").and_then(Value::as_str) {
                    on_event(ProviderEvent::Thought(text.to_owned()));
                }
            }
            "response.output_text.annotation.added" => {
                if let Some(note) = payload.get("annotation")
                    && let Some(citation) = citation(note.get("url"), note.get("title"))
                {
                    on_event(ProviderEvent::Citation(citation));
                }
            }
            "response.output_item.done" => {
                if let Some(item) = payload.get("item") {
                    self.item(item)?;
                }
            }
            "response.completed" => {
                self.usage(&payload);
                self.completed = true;
            }
            "response.incomplete" => {
                self.usage(&payload);
                self.completed = true;
                self.out.stop = match payload
                    .pointer("/response/incomplete_details/reason")
                    .and_then(Value::as_str)
                {
                    Some("content_filter") => StopReason::Refused,
                    _ => StopReason::Truncated,
                };
                // A call cut off in the middle must not run.
                self.out.tool_calls.clear();
            }
            "response.failed" => {
                return Err(stream_error(
                    payload.pointer("/response/error").unwrap_or(&Value::Null),
                ));
            }
            "error" => return Err(stream_error(payload.get("error").unwrap_or(&payload))),
            _ => {}
        }
        Ok(())
    }

    fn item(&mut self, item: &Value) -> Result<(), ProviderError> {
        if item.get("type").and_then(Value::as_str) == Some("function_call") {
            let field = |name: &str| item.get(name).and_then(Value::as_str).unwrap_or_default();
            let (id, name) = (field("call_id"), field("name"));
            if id.is_empty() || name.is_empty() {
                return Err(ProviderError::Protocol(
                    "a tool call came without a name or an id".to_owned(),
                ));
            }
            self.out.tool_calls.push(ToolCall {
                id: id.to_owned(),
                name: name.to_owned(),
                arguments: parse_arguments(field("arguments"))?,
            });
        }
        self.items.push(item.clone());
        Ok(())
    }

    fn usage(&mut self, payload: &Value) {
        let count = |name: &str| {
            payload
                .pointer(&format!("/response/usage/{name}"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        self.out.usage.input_tokens = count("input_tokens");
        self.out.usage.output_tokens = count("output_tokens");
    }

    fn finish(mut self, provider: ProviderId, model: &str) -> Result<TurnOutput, ProviderError> {
        if !self.completed {
            return Err(ProviderError::Network(
                "the answer ended before it was complete".to_owned(),
            ));
        }
        self.out.native = Some(NativeTurn {
            provider,
            model: model.to_owned(),
            items: self.items,
        });
        Ok(self.out)
    }
}

fn stream_error(error: &Value) -> ProviderError {
    let field = |name: &str| error.get(name).and_then(Value::as_str).unwrap_or_default();
    let code = field("code");
    let message = match field("message") {
        "" => code.to_owned(),
        text => text.to_owned(),
    };
    if code.contains("limit") || code.contains("quota") {
        ProviderError::RateLimit(message)
    } else {
        ProviderError::Api {
            status: 500,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sse::SseParser;
    use crate::types::ToolDecl;

    fn read(raw: &str) -> (Result<TurnOutput, ProviderError>, Vec<ProviderEvent>) {
        let mut reader = StreamReader::default();
        let mut events = Vec::new();
        for sse in SseParser::new().push(raw.as_bytes()) {
            if let Err(e) = reader.handle(&sse, &mut |e| events.push(e)) {
                return (Err(e), events);
            }
        }
        (reader.finish(ProviderId::OpenAi, "gpt-6.1-terra"), events)
    }

    const CALL: &str = concat!(
        "event: response.output_item.done\n",
        "data: {\"item\":{\"type\":\"reasoning\",\"id\":\"rs_1\",\"encrypted_content\":\"ENC\"}}\n\n",
        "event: response.output_text.delta\ndata: {\"delta\":\"Açıyorum.\"}\n\n",
        "event: response.output_item.done\n",
        "data: {\"item\":{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_1\",\"name\":\"open_app\",\"arguments\":\"{\\\"name\\\":\\\"Chrome\\\"}\"}}\n\n",
        "event: response.completed\n",
        "data: {\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":4}}}\n\n",
    );

    #[test]
    fn reads_a_call_and_keeps_the_reasoning() {
        let (out, _) = read(CALL);
        let out = out.unwrap();
        assert_eq!(out.text, "Açıyorum.");
        assert_eq!(out.tool_calls[0].id, "call_1");
        assert_eq!(out.tool_calls[0].arguments["name"], "Chrome");
        assert_eq!(out.usage.input_tokens, 10);
        assert_eq!(out.native.unwrap().items[0]["encrypted_content"], "ENC");
    }

    #[test]
    fn a_plan_limit_inside_the_stream_is_a_limit() {
        let (out, _) = read(
            "event: response.failed\ndata: {\"response\":{\"error\":{\"code\":\"subscription_sharing_usage_limit_exceeded\",\"message\":\"\"}}}\n\n",
        );
        assert!(matches!(out, Err(ProviderError::RateLimit(_))));
    }

    fn request() -> BrainRequest {
        let (out, _) = read(CALL);
        let out = out.unwrap();
        let image = ImageAttachment {
            mime_type: "image/jpeg".into(),
            base64_data: "AAAA".into(),
        };
        BrainRequest {
            model: "gpt-6.1-terra".into(),
            system_instruction: "Sen Ultron'sun.".into(),
            messages: vec![
                BrainMessage::user("Chrome'u aç", vec![]),
                BrainMessage::from_turn(&out),
                BrainMessage::tool_result(&out.tool_calls[0], "Açıldı", Some(image), false),
            ],
            tools: vec![ToolDecl {
                name: "open_app".into(),
                description: "Opens an app".into(),
                parameters: json!({"type": "object"}),
            }],
            enable_search: false,
            effort: Some(Effort::Minimal),
            continues: None,
        }
    }

    #[test]
    fn a_result_follows_its_call_with_the_picture() {
        let body = build_body(&request(), OpenAiAccess::ApiKey);
        let input = body["input"].as_array().unwrap();
        assert_eq!(input[1]["type"], "reasoning");
        assert_eq!(input[2]["type"], "function_call");
        assert_eq!(input[3]["type"], "function_call_output");
        assert_eq!(input[3]["output"][1]["type"], "input_image");
        assert_eq!(body["reasoning"]["effort"], "none");
        assert_eq!(body["store"], false);
    }

    #[test]
    fn another_model_gets_the_call_without_foreign_reasoning() {
        let mut request = request();
        request.model = "gpt-6.2-sol".into();
        let body = build_body(&request, OpenAiAccess::ApiKey);
        let input = body["input"].as_array().unwrap();
        assert!(input.iter().all(|i| i["type"] != "reasoning"));
        assert_eq!(input[2]["arguments"], "{\"name\":\"Chrome\"}");
        assert_eq!(body["reasoning"]["effort"], "low");
    }

    #[test]
    fn plan_requests_group_the_functions() {
        let body = build_body(&request(), OpenAiAccess::ChatGptPlan);
        assert_eq!(body["tools"][0]["type"], "namespace");
        assert_eq!(body["tools"][0]["tools"][0]["name"], "open_app");
        for refused in ["previous_response_id", "max_output_tokens", "temperature"] {
            assert!(body.get(refused).is_none());
        }
    }

    #[test]
    fn plan_models_keep_the_servers_order() {
        let list = json!({"models": [
            {"slug": "gpt-6.2-sol", "visibility": "list"},
            {"slug": "internal", "visibility": "hide"},
            {"slug": "gpt-6-luna", "visibility": "list"},
        ]});
        assert_eq!(listed_models(&list), ["gpt-6.2-sol", "gpt-6-luna"]);
    }
}
