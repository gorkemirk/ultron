//! "Continue with ChatGPT": OpenAI's documented sign-in for local apps that run on the user's
//! own plan (developers.openai.com/siwc/token-sharing-open-source, read 2026-12-27).
//!
//! The first sign-in registers this installation: it starts with the public entry point
//! `dynamic_agent_client`, and the callback brings the client id issued to this app and account.
//! Everything after that (code exchange, refresh, later sign-ins) uses the issued id.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use ultron_store::{OAuthBundle, OAuthRegistration, SecretString};
use url::{Url, form_urlencoded};
use uuid::Uuid;

use crate::http;
use crate::types::ProviderError;

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE_URL: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
const DISCOVERY_URL: &str = "https://auth.openai.com/.well-known/openid-configuration";
/// Where an installation registers. Not an id of ours, and never stored as one.
const REGISTRATION_ENTRY: &str = "dynamic_agent_client";
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const RESOURCE: &str = "https://api.openai.com/v1";
const APP_NAME: &str = "Ultron";
const PREFERRED_PORT: u16 = 1455;
const CALLBACK_PATH: &str = "/auth/callback";
const SIGN_IN_TIME: Duration = Duration::from_secs(300);

/// A sign-in the browser is about to run.
pub struct SignIn {
    /// Open this in the browser. It may carry an identity hint: do not log it.
    pub url: String,
    listener: TcpListener,
    redirect_uri: String,
    verifier: String,
    state: String,
    nonce: String,
    registration: OAuthRegistration,
}

/// What a finished sign-in leaves to be stored.
pub struct SignedIn {
    pub bundle: OAuthBundle,
    pub registration: OAuthRegistration,
}

/// Random enough for a verifier, a state or a nonce: 122 bits per UUID.
fn random(uuids: usize) -> String {
    (0..uuids)
        .map(|_| Uuid::new_v4().simple().to_string())
        .collect()
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl SignIn {
    /// Starts listening for the browser's answer and builds the address to open.
    pub async fn start(
        registration: OAuthRegistration,
        id_token_hint: Option<&SecretString>,
    ) -> Result<Self, ProviderError> {
        let listener = match TcpListener::bind(("127.0.0.1", PREFERRED_PORT)).await {
            Ok(listener) => listener,
            // Only the port may differ between sign-ins.
            Err(_) => TcpListener::bind(("127.0.0.1", 0))
                .await
                .map_err(|e| ProviderError::Network(format!("no local port: {e}")))?,
        };
        let port = listener
            .local_addr()
            .map_err(|e| ProviderError::Network(e.to_string()))?
            .port();
        let mut sign_in = Self {
            url: String::new(),
            listener,
            redirect_uri: format!("http://127.0.0.1:{port}{CALLBACK_PATH}"),
            verifier: random(2),
            state: random(1),
            nonce: random(1),
            registration,
        };
        sign_in.url = sign_in.authorize_url(id_token_hint);
        Ok(sign_in)
    }

    fn authorize_url(&self, id_token_hint: Option<&SecretString>) -> String {
        let mut query = form_urlencoded::Serializer::new(String::new());
        query
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", SCOPES)
            .append_pair("resource", RESOURCE)
            .append_pair("code_challenge", &challenge(&self.verifier))
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &self.state)
            .append_pair("nonce", &self.nonce)
            .append_pair("ext_agent_host_id", &self.registration.host_id);
        match &self.registration.client_id {
            Some(issued) => {
                query.append_pair("client_id", issued);
                if let Some(hint) = id_token_hint {
                    query.append_pair("id_token_hint", hint.expose());
                }
            }
            None => {
                query
                    .append_pair("client_id", REGISTRATION_ENTRY)
                    .append_pair("agent_name_hint", APP_NAME);
            }
        }
        format!("{AUTHORIZE_URL}?{}", query.finish())
    }

    /// Waits for the browser to come back and turns its answer into tokens.
    /// `done_page` is what the browser tab says at the end.
    pub async fn finish(
        self,
        done_page: &str,
        cancel: &CancellationToken,
    ) -> Result<SignedIn, ProviderError> {
        let callback = tokio::select! {
            () = cancel.cancelled() => return Err(ProviderError::Cancelled),
            answer = tokio::time::timeout(SIGN_IN_TIME, self.wait(done_page)) => answer
                .map_err(|_| ProviderError::Auth("the sign-in was not completed".to_owned()))??,
        };
        let client_id = match (&self.registration.client_id, callback.client_id) {
            (Some(known), Some(other)) if *known != other => {
                return Err(ProviderError::Auth(
                    "the answer belongs to another registration".to_owned(),
                ));
            }
            (Some(known), _) => known.clone(),
            (None, Some(issued)) if issued != REGISTRATION_ENTRY => issued,
            (None, _) => {
                return Err(ProviderError::Auth(
                    "the registration is incomplete".to_owned(),
                ));
            }
        };
        let token = token_request(&[
            ("grant_type", "authorization_code"),
            ("client_id", &client_id),
            ("code", &callback.code),
            ("redirect_uri", &self.redirect_uri),
            ("code_verifier", &self.verifier),
            ("resource", RESOURCE),
        ])
        .await?;
        let label = check_id_token(&token, &client_id, &self.nonce)?;
        let bundle = bundle(&token, &client_id, None, label)?;
        let granted = token.get("scope").and_then(Value::as_str).unwrap_or(SCOPES);
        if !granted.split_whitespace().any(|s| s == PLAN_SCOPE) {
            return Err(ProviderError::Auth(
                "using the ChatGPT plan was not allowed".to_owned(),
            ));
        }
        Ok(SignedIn {
            bundle,
            registration: OAuthRegistration {
                client_id: Some(client_id),
                ..self.registration
            },
        })
    }

    async fn wait(&self, done_page: &str) -> Result<Callback, ProviderError> {
        let (tx, mut rx) = mpsc::channel(4);
        loop {
            tokio::select! {
                Some(request) = rx.recv() => {
                    let (path, stream): (String, TcpStream) = request;
                    // Anything on this PC can call a local port. Only the answer to this
                    // sign-in counts, everything else is turned away and waiting goes on.
                    match parse_callback(&path, &self.state) {
                        Some(answer) => {
                            respond(stream, "200 OK", done_page).await;
                            return answer;
                        }
                        None => respond(stream, "404 Not Found", "").await,
                    }
                }
                accepted = self.listener.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    let tx = tx.clone();
                    // Browsers open spare connections that never send anything.
                    tokio::spawn(async move {
                        let read = tokio::time::timeout(Duration::from_secs(20), read_path(stream));
                        if let Ok(Some(request)) = read.await {
                            let _ = tx.send(request).await;
                        }
                    });
                }
            }
        }
    }
}

struct Callback {
    code: String,
    client_id: Option<String>,
}

async fn read_path(mut stream: TcpStream) -> Option<(String, TcpStream)> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 2048];
    while !head.contains(&b'\n') && head.len() < 16 * 1024 {
        match stream.read(&mut chunk).await.ok()? {
            0 => return None,
            n => head.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next()?.split_whitespace();
    let path = (words.next()? == "GET").then(|| words.next())??.to_owned();
    Some((path, stream))
}

async fn respond(mut stream: TcpStream, status: &str, body: &str) {
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// `None` if the request is not the answer to this sign-in.
fn parse_callback(path: &str, state: &str) -> Option<Result<Callback, ProviderError>> {
    let url = Url::parse("http://127.0.0.1").ok()?.join(path).ok()?;
    if url.path() != CALLBACK_PATH {
        return None;
    }
    let find = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    if find("state")? != state {
        return None;
    }
    if let Some(error) = find("error") {
        return Some(Err(ProviderError::Auth(match error.as_str() {
            "access_denied" => "the sign-in was declined".to_owned(),
            _ => error,
        })));
    }
    Some(Ok(Callback {
        code: find("code")?,
        client_id: find("client_id"),
    }))
}

fn form(pairs: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

async fn token_request(pairs: &[(&str, &str)]) -> Result<Value, ProviderError> {
    let resp = http::client()
        .post(TOKEN_URL)
        .timeout(Duration::from_secs(30))
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(pairs))
        .send()
        .await?;
    let status = resp.status();
    let body = resp.text().await?;
    if status.is_success() {
        return serde_json::from_str(&body).map_err(|e| ProviderError::Protocol(e.to_string()));
    }
    Err(token_error(status.as_u16(), &body))
}

/// `Auth` means the stored tokens are of no use any more; anything else may pass by itself.
fn token_error(status: u16, body: &str) -> ProviderError {
    let parsed: Value = serde_json::from_str(body).unwrap_or_default();
    let code = parsed
        .pointer("/error/code")
        .or_else(|| parsed.get("error"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    match code {
        "invalid_grant"
        | "invalid_refresh_token"
        | "token_expired"
        | "refresh_token_expired"
        | "refresh_token_invalidated"
        | "refresh_token_reused" => ProviderError::Auth(code.to_owned()),
        "" => ProviderError::Api {
            status,
            message: format!("the sign-in server answered {status}"),
        },
        _ => ProviderError::Api {
            status,
            message: code.to_owned(),
        },
    }
}

/// Renews the access token. The refresh token changes every time, so the result must be stored
/// before anything else happens, and two refreshes must never run at once (the caller's lock).
pub async fn refresh(current: &OAuthBundle) -> Result<OAuthBundle, ProviderError> {
    let (Some(refresh), Some(client_id)) = (&current.refresh_token, &current.client_id) else {
        return Err(ProviderError::Auth(
            "no way to renew the sign-in".to_owned(),
        ));
    };
    let token = token_request(&[
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", refresh.expose()),
        ("resource", RESOURCE),
    ])
    .await?;
    bundle(&token, client_id, Some(current), None)
}

/// Ends the session at OpenAI when the user signs out.
pub async fn revoke(bundle: &OAuthBundle) -> Result<(), ProviderError> {
    let (Some(refresh), Some(client_id)) = (&bundle.refresh_token, &bundle.client_id) else {
        return Ok(());
    };
    let client = http::client();
    let limit = Duration::from_secs(10);
    let discovery: Value = client
        .get(DISCOVERY_URL)
        .timeout(limit)
        .send()
        .await?
        .json()
        .await?;
    let endpoint = discovery
        .get("revocation_endpoint")
        .and_then(Value::as_str)
        // The token goes nowhere but to its issuer.
        .filter(|url| url.starts_with("https://auth.openai.com/"))
        .ok_or_else(|| ProviderError::Protocol("no revocation endpoint".to_owned()))?;
    let resp = client
        .post(endpoint)
        .timeout(limit)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(form(&[
            ("token", refresh.expose()),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id),
        ]))
        .send()
        .await?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(token_error(resp.status().as_u16(), ""))
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Checks who the token is about and for, and returns the account's e-mail address as its label.
/// The token came straight from the issuer over TLS, which OpenID Connect (core, 3.1.3.7)
/// accepts in place of checking its signature.
fn check_id_token(
    token: &Value,
    client_id: &str,
    nonce: &str,
) -> Result<Option<String>, ProviderError> {
    let refuse = |what: &str| ProviderError::Auth(format!("identity check failed: {what}"));
    let raw = token
        .get("id_token")
        .and_then(Value::as_str)
        .ok_or_else(|| refuse("no identity"))?;
    let claims: Value = raw
        .split('.')
        .nth(1)
        .and_then(|part| URL_SAFE_NO_PAD.decode(part).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| refuse("unreadable"))?;
    if claims.get("iss").and_then(Value::as_str) != Some(ISSUER) {
        return Err(refuse("issuer"));
    }
    let for_us = match claims.get("aud") {
        Some(Value::String(one)) => one == client_id,
        Some(Value::Array(many)) => many.iter().any(|a| a.as_str() == Some(client_id)),
        _ => false,
    };
    if !for_us {
        return Err(refuse("audience"));
    }
    if claims.get("nonce").and_then(Value::as_str) != Some(nonce) {
        return Err(refuse("nonce"));
    }
    // Clocks differ a little.
    if claims.get("exp").and_then(Value::as_i64).unwrap_or(0) + 300 < now() {
        return Err(refuse("expired"));
    }
    Ok(claims
        .get("email")
        .and_then(Value::as_str)
        .map(str::to_owned))
}

fn bundle(
    token: &Value,
    client_id: &str,
    previous: Option<&OAuthBundle>,
    label: Option<String>,
) -> Result<OAuthBundle, ProviderError> {
    let secret = |name: &str| {
        token
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(SecretString::new)
    };
    let lifetime = token
        .get("expires_in")
        .and_then(Value::as_i64)
        .unwrap_or(3600);
    Ok(OAuthBundle {
        access_token: secret("access_token")
            .ok_or_else(|| ProviderError::Protocol("no access token in the answer".to_owned()))?,
        refresh_token: secret("refresh_token")
            .or_else(|| previous.and_then(|p| p.refresh_token.clone())),
        id_token: secret("id_token").or_else(|| previous.and_then(|p| p.id_token.clone())),
        expires_at_ms: (now() + lifetime) * 1000,
        client_id: Some(client_id.to_owned()),
        account_label: label.or_else(|| previous.and_then(|p| p.account_label.clone())),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn registration(client_id: Option<&str>) -> OAuthRegistration {
        OAuthRegistration {
            host_id: "urn:uuid:1".into(),
            client_id: client_id.map(str::to_owned),
        }
    }

    #[test]
    fn challenge_matches_the_rfc_example() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert!((43..=128).contains(&random(2).len()));
    }

    #[tokio::test]
    async fn the_first_sign_in_registers_and_later_ones_reuse_the_id() {
        let hint = SecretString::new("ID");
        let first = SignIn::start(registration(None), Some(&hint))
            .await
            .unwrap();
        assert!(first.url.contains("client_id=dynamic_agent_client"));
        assert!(first.url.contains("agent_name_hint=Ultron"));
        assert!(first.url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A"));
        assert!(!first.url.contains("id_token_hint"));
        let again = SignIn::start(registration(Some("oaiapp_1")), Some(&hint))
            .await
            .unwrap();
        assert!(again.url.contains("client_id=oaiapp_1"));
        assert!(again.url.contains("id_token_hint=ID"));
        assert!(!again.url.contains("agent_name_hint"));
    }

    #[test]
    fn only_the_answer_to_this_sign_in_counts() {
        assert!(parse_callback("/favicon.ico", "s").is_none());
        assert!(parse_callback("/auth/callback?code=c&state=other", "s").is_none());
        let ok = parse_callback("/auth/callback?code=a%2Bb&state=s&client_id=oaiapp_1", "s");
        let ok = ok.unwrap().unwrap();
        assert_eq!(ok.code, "a+b");
        assert_eq!(ok.client_id.as_deref(), Some("oaiapp_1"));
        let denied = parse_callback("/auth/callback?error=access_denied&state=s", "s");
        assert!(matches!(denied, Some(Err(ProviderError::Auth(_)))));
    }

    #[tokio::test]
    async fn a_stray_request_does_not_end_the_wait() {
        let sign_in = SignIn::start(registration(None), None).await.unwrap();
        let address = sign_in.redirect_uri["http://".len()..].to_owned();
        let host = address.split('/').next().unwrap().to_owned();
        let state = sign_in.state.clone();
        let browser = tokio::spawn(async move {
            let _idle = TcpStream::connect(&host).await.unwrap();
            for path in [
                "/favicon.ico".to_owned(),
                format!("/auth/callback?code=c&state={state}"),
            ] {
                let mut stream = TcpStream::connect(&host).await.unwrap();
                let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
                stream.write_all(request.as_bytes()).await.unwrap();
                let mut answer = String::new();
                stream.read_to_string(&mut answer).await.unwrap();
                if path.starts_with("/auth") {
                    return answer;
                }
            }
            String::new()
        });
        assert_eq!(sign_in.wait("Tamam").await.unwrap().code, "c");
        assert!(browser.await.unwrap().ends_with("Tamam"));
    }

    #[test]
    fn identity_is_checked() {
        let token = |claims: Value| {
            let body = URL_SAFE_NO_PAD.encode(claims.to_string());
            json!({ "id_token": format!("h.{body}.s") })
        };
        let good = json!({
            "iss": ISSUER, "aud": ["oaiapp_1"], "nonce": "n", "exp": now() + 60, "email": "a@b.c"
        });
        assert_eq!(
            check_id_token(&token(good.clone()), "oaiapp_1", "n").unwrap(),
            Some("a@b.c".to_owned())
        );
        assert!(check_id_token(&token(good.clone()), "oaiapp_2", "n").is_err());
        assert!(check_id_token(&token(good), "oaiapp_1", "m").is_err());
    }

    #[test]
    fn only_dead_tokens_ask_for_a_new_sign_in() {
        assert!(matches!(
            token_error(400, r#"{"error":"invalid_grant"}"#),
            ProviderError::Auth(_)
        ));
        assert!(matches!(
            token_error(503, "<html>"),
            ProviderError::Api { status: 503, .. }
        ));
    }
}
