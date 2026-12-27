//! A browser window of Ultron's own, driven through the DevTools protocol.
//!
//! It runs with a separate profile under Ultron's data folder: no sign-ins and no cookies of the
//! user, and it never attaches to a browser that somebody else started.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::process::Command;
use ultron_voice::{WsClient, WsMessage};

use crate::apps::web_address;

const START_LIMIT: Duration = Duration::from_secs(10);
const ANSWER_LIMIT: Duration = Duration::from_secs(20);
const LOAD_LIMIT: Duration = Duration::from_secs(12);
const MAX_TEXT: usize = 24_000;

pub struct Request<'a> {
    pub action: &'a str,
    pub url: Option<&'a str>,
    pub selector: Option<&'a str>,
    pub text: Option<&'a str>,
    pub script: Option<&'a str>,
}

fn browser_program() -> Option<std::path::PathBuf> {
    let folders = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"];
    let programs = [
        r"Google\Chrome\Application\chrome.exe",
        r"Microsoft\Edge\Application\msedge.exe",
        r"BraveSoftware\Brave-Browser\Application\brave.exe",
    ];
    programs.iter().find_map(|program| {
        folders
            .iter()
            .filter_map(std::env::var_os)
            .map(|folder| Path::new(&folder).join(program))
            .find(|path| path.exists())
    })
}

/// The address of an open page. The port is the one our own browser wrote into its profile, so
/// a debugging port of any other browser is never touched.
async fn page_address(http: &reqwest::Client, profile: &Path) -> Option<String> {
    let port_file = tokio::fs::read_to_string(profile.join("DevToolsActivePort"))
        .await
        .ok()?;
    let port: u16 = port_file.lines().next()?.trim().parse().ok()?;
    let pages: Vec<Value> = http
        .get(format!("http://127.0.0.1:{port}/json/list"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    pages
        .iter()
        .find(|page| page["type"] == "page")?
        .get("webSocketDebuggerUrl")?
        .as_str()
        .map(str::to_owned)
}

async fn open_browser(profile: &Path) -> Result<String, String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(2))
        .no_proxy()
        .build()
        .map_err(|error| error.to_string())?;
    if let Some(address) = page_address(&http, profile).await {
        return Ok(address);
    }
    let program = browser_program().ok_or("neither Chrome nor Edge is installed")?;
    tokio::fs::create_dir_all(profile)
        .await
        .map_err(|error| error.to_string())?;
    // Left over from the last run: it would name a port that is gone or somebody else's by now.
    let _ = tokio::fs::remove_file(profile.join("DevToolsActivePort")).await;
    Command::new(program)
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "about:blank",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("the browser could not be started: {error}"))?;
    let deadline = Instant::now() + START_LIMIT;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Some(address) = page_address(&http, profile).await {
            return Ok(address);
        }
    }
    Err("the browser did not start in time".to_owned())
}

struct Page {
    socket: WsClient,
    next_id: u64,
}

impl Page {
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({ "id": id, "method": method, "params": params });
        self.socket
            .send_text(&message.to_string())
            .await
            .map_err(|error| error.to_string())?;
        let answer = async {
            loop {
                match self
                    .socket
                    .recv()
                    .await
                    .map_err(|error| error.to_string())?
                {
                    WsMessage::Text(text) => {
                        let Ok(mut answer) = serde_json::from_str::<Value>(&text) else {
                            continue;
                        };
                        // Everything without our number is an event.
                        if answer["id"] != id {
                            continue;
                        }
                        if let Some(message) = answer["error"]["message"].as_str() {
                            return Err(message.to_owned());
                        }
                        return Ok(answer["result"].take());
                    }
                    WsMessage::Close(..) => return Err("the page was closed".to_owned()),
                    WsMessage::Binary(_) => {}
                }
            }
        };
        tokio::time::timeout(ANSWER_LIMIT, answer)
            .await
            .map_err(|_| "the page did not answer in time".to_owned())?
    }

    async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let mut result = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": true,
                }),
            )
            .await?;
        if let Some(problem) = result.get("exceptionDetails") {
            let text = problem["exception"]["description"]
                .as_str()
                .or_else(|| problem["text"].as_str())
                .unwrap_or("unknown error");
            return Err(format!("the script failed: {text}"));
        }
        Ok(result["result"]["value"].take())
    }

    /// Waits until the document is there and its text has stopped growing.
    async fn wait_until_loaded(&mut self) {
        let deadline = Instant::now() + LOAD_LIMIT;
        let mut before = String::new();
        while Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(350)).await;
            let state = self
                .evaluate(
                    "document.readyState + ':' + location.href + ':' + \
                     (document.body ? document.body.innerText.length : 0)",
                )
                .await
                .unwrap_or_default();
            let state = state.as_str().unwrap_or_default().to_owned();
            if state.starts_with("complete") && state == before {
                return;
            }
            before = state;
        }
    }

    async fn text(&mut self) -> Result<String, String> {
        let text = self
            .evaluate(&format!(
                "(document.title + '\\n' + location.href + '\\n\\n' + \
                 (document.body ? document.body.innerText : '')).slice(0, {MAX_TEXT})"
            ))
            .await?;
        Ok(text.as_str().unwrap_or_default().to_owned())
    }
}

/// Script that finds an element by CSS selector or by its visible text.
fn find_element(selector: &str) -> String {
    let wanted = Value::from(selector).to_string();
    format!(
        r#"((wanted) => {{
            let found = null;
            try {{ found = document.querySelector(wanted); }} catch {{}}
            if (!found) {{
                const clean = (text) => (text || '').trim().toLocaleLowerCase('tr');
                const all = [...document.querySelectorAll(
                    'a,button,input,textarea,select,[role=button],[role=link],[role=tab],[onclick]')];
                const label = (e) => clean(e.innerText || e.value || e.ariaLabel || e.placeholder);
                found = all.find((e) => label(e) === clean(wanted))
                    || all.find((e) => label(e).includes(clean(wanted)));
            }}
            return found;
        }})({wanted})"#
    )
}

/// Carries out one action and returns what the page says afterwards.
pub async fn run(profile: &Path, request: &Request<'_>) -> Result<String, String> {
    let need = |value: Option<&str>, name: &str| {
        value
            .map(str::to_owned)
            .ok_or_else(|| format!("`{}` needs `{name}`", request.action))
    };
    // Mistakes are reported before a browser opens.
    let step = match request.action {
        "navigate" => {
            let url = need(request.url, "url")?;
            web_address(&url).ok_or_else(|| format!("`{url}` is not a web address"))?
        }
        "read_text" => String::new(),
        "click" => format!(
            "(() => {{ const e = {}; if (!e) return false; \
             e.scrollIntoView({{block: 'center'}}); e.click(); return true; }})()",
            find_element(&need(request.selector, "selector")?)
        ),
        "type" => format!(
            "(() => {{ const e = {}; if (!e) return false; e.scrollIntoView({{block: 'center'}}); \
             e.focus(); if (e.select) e.select(); return true; }})()",
            find_element(&need(request.selector, "selector")?)
        ),
        "eval" => need(request.script, "script")?,
        other => return Err(format!("unknown action `{other}`")),
    };
    let typed = match request.action {
        "type" => need(request.text, "text")?,
        _ => String::new(),
    };

    let socket = WsClient::connect(&open_browser(profile).await?, &[])
        .await
        .map_err(|error| format!("the browser cannot be reached: {error}"))?;
    let mut page = Page { socket, next_id: 0 };
    let result = match request.action {
        "navigate" => {
            let answer = page.call("Page.navigate", json!({ "url": step })).await?;
            if let Some(error) = answer["errorText"].as_str().filter(|text| !text.is_empty()) {
                Err(format!("the page did not load: {error}"))
            } else {
                page.wait_until_loaded().await;
                page.text().await
            }
        }
        "read_text" => page.text().await,
        "eval" => page.evaluate(&step).await.map(|value| {
            let text = match value {
                Value::String(text) => text,
                other => other.to_string(),
            };
            text.chars().take(MAX_TEXT).collect()
        }),
        _ => {
            if page.evaluate(&step).await? != Value::Bool(true) {
                Err("no element matches that selector or text".to_owned())
            } else {
                if !typed.is_empty() {
                    page.call("Input.insertText", json!({ "text": typed }))
                        .await?;
                }
                page.wait_until_loaded().await;
                page.text().await
            }
        }
    };
    let _ = page.socket.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mistakes_are_reported_before_a_browser_opens() {
        let nowhere = Path::new("Z:\\does-not-exist");
        for (action, url) in [
            ("navigate", None),
            ("navigate", Some("file:///C:/a.txt")),
            ("click", None),
            ("dance", None),
        ] {
            let request = Request {
                action,
                url,
                selector: None,
                text: None,
                script: None,
            };
            assert!(run(nowhere, &request).await.is_err(), "{action}");
        }
    }

    #[test]
    fn a_selector_cannot_break_out_of_the_script() {
        let script = find_element(r#""); alert(1); (""#);
        assert!(script.contains(r#""\"); alert(1); (\"""#), "{script}");
    }
}
