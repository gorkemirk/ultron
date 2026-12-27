//! What the three clients share: one connection pool each, retries before a stream opens, and
//! reading a stream so that cancelling takes effect at once and a dead connection is noticed.

use std::time::Duration;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::sse::{SseEvent, SseParser};
use crate::types::ProviderError;

/// Models that think hard can be silent for a while, but not for this long.
const STALL: Duration = Duration::from_secs(120);
const ATTEMPTS: u32 = 3;

pub(crate) fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("Ultron/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        // Fails only if the TLS backend cannot start; the default client has the same need.
        .unwrap_or_default()
}

/// Sends a request until it is accepted, retrying what is worth retrying. Nothing has been shown
/// to the user yet at this point, so a repeat is invisible.
pub(crate) async fn open(
    request: impl Fn() -> reqwest::RequestBuilder,
    cancel: &CancellationToken,
) -> Result<reqwest::Response, ProviderError> {
    let mut attempt = 1;
    loop {
        let sent = tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            sent = request().send() => sent,
        };
        let (error, wait) = match sent {
            Ok(resp) if resp.status().is_success() => return Ok(resp),
            Ok(resp) => {
                let asked = retry_after(resp.headers());
                let status = resp.status().as_u16();
                let body = resp.text().await.unwrap_or_default();
                let error = classify(status, &body);
                let retry = matches!(status, 500 | 502 | 503 | 504 | 529)
                    // A short wait on a per-minute limit is better than an error message.
                    || (status == 429 && asked.is_some_and(|d| d <= Duration::from_secs(4)));
                if !retry {
                    return Err(error);
                }
                (error, asked)
            }
            Err(e) if e.is_builder() => return Err(e.into()),
            Err(e) => (e.into(), None),
        };
        if attempt == ATTEMPTS {
            return Err(error);
        }
        let wait = wait
            .unwrap_or(Duration::from_millis(400 * (1 << attempt)))
            .min(Duration::from_secs(5));
        tracing::info!(%error, attempt, "provider request failed, trying again");
        tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            () = tokio::time::sleep(wait) => {}
        }
        attempt += 1;
    }
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let seconds: f64 = headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (0.0..3600.0)
        .contains(&seconds)
        .then(|| Duration::from_secs_f64(seconds))
}

pub(crate) async fn read_events(
    mut resp: reqwest::Response,
    cancel: &CancellationToken,
    mut on_event: impl FnMut(&SseEvent) -> Result<(), ProviderError>,
) -> Result<(), ProviderError> {
    let mut parser = SseParser::new();
    loop {
        let chunk = tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            chunk = tokio::time::timeout(STALL, resp.chunk()) => chunk
                .map_err(|_| ProviderError::Network("the answer stopped arriving".to_owned()))??,
        };
        let Some(chunk) = chunk else { break };
        for event in parser.push(&chunk) {
            on_event(&event)?;
        }
    }
    for event in parser.finish() {
        on_event(&event)?;
    }
    Ok(())
}

/// The event's JSON with its type, or `None` for keep-alives and end markers.
pub(crate) fn payload(sse: &SseEvent) -> Result<Option<(String, Value)>, ProviderError> {
    let data = sse.data.trim();
    if data.is_empty() || data == "[DONE]" {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(data).map_err(|e| ProviderError::Protocol(e.to_string()))?;
    let kind = sse
        .event
        .as_deref()
        .or_else(|| value.get("type").and_then(Value::as_str))
        .or_else(|| value.get("event_type").and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned();
    Ok(Some((kind, value)))
}

pub(crate) fn classify(status: u16, body: &str) -> ProviderError {
    let message = error_message(body);
    match status {
        401 | 403 => ProviderError::Auth(message),
        429 => ProviderError::RateLimit(message),
        // Google answers a wrong key with 400, Anthropic an empty balance likewise.
        400 if message.contains("API key not valid") || message.contains("API key expired") => {
            ProviderError::Auth(message)
        }
        400 if message.contains("credit balance is too low") => ProviderError::RateLimit(message),
        _ => ProviderError::Api { status, message },
    }
}

/// The human-readable part of an error body. All three providers use `error.message`; some
/// gateways answer with `detail`, an array around the object, or plain text.
fn error_message(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let message = parsed.as_ref().and_then(|v| {
        let v = v.get(0).unwrap_or(v);
        let text = v
            .pointer("/error/message")
            .or_else(|| v.get("detail"))
            .or_else(|| v.get("message"))
            .and_then(Value::as_str)?;
        let code = v
            .pointer("/error/code")
            .and_then(Value::as_str)
            .map(|c| format!(" ({c})"))
            .unwrap_or_default();
        Some(format!("{text}{code}"))
    });
    message
        .unwrap_or_else(|| body.trim().to_owned())
        .chars()
        .take(500)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_bodies_become_readable() {
        let google = r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key."}}]"#;
        assert!(
            matches!(classify(400, google), ProviderError::Auth(m) if m.starts_with("API key"))
        );
        let openai =
            r#"{"error":{"message":"Limit","code":"subscription_sharing_usage_limit_exceeded"}}"#;
        assert_eq!(
            classify(429, openai).to_string(),
            "limit reached: Limit (subscription_sharing_usage_limit_exceeded)"
        );
        assert!(matches!(
            classify(503, r#"{"detail":"Not enabled"}"#),
            ProviderError::Api { status: 503, message } if message == "Not enabled"
        ));
        assert!(matches!(classify(502, "<html>"), ProviderError::Api { .. }));
    }

    #[test]
    fn event_type_comes_from_the_event_line_or_the_body() {
        let named = SseEvent {
            event: Some("a".into()),
            data: r#"{"type":"b"}"#.into(),
        };
        assert_eq!(payload(&named).unwrap().unwrap().0, "a");
        let typed = SseEvent {
            event: None,
            data: r#"{"event_type":"step.stop"}"#.into(),
        };
        assert_eq!(payload(&typed).unwrap().unwrap().0, "step.stop");
        let end = SseEvent {
            event: Some("done".into()),
            data: "[DONE]".into(),
        };
        assert!(payload(&end).unwrap().is_none());
    }
}
