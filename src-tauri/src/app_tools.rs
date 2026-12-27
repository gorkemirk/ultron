//! The tools that need the app itself: its panel, its memory, its reminders.

use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Manager};
use ultron_core::chat::{ChatMessage, Citation, MessageRole, ResultCard};
use ultron_store::AppStore;
use ultron_tools::ToolExecution;
use uuid::Uuid;

use crate::brain::BrainState;
use crate::i18n::{self, Text};
use crate::{agent, brain, overlay, panel, reminders, settings, voice};

/// Long enough for a short goodbye.
const GOODBYE: Duration = Duration::from_millis(1200);

fn required<'a>(args: &'a Value, name: &str) -> Result<&'a str, String> {
    args.get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| format!("missing `{name}`"))
}

pub async fn run(app: &AppHandle, name: &str, args: &Value) -> Result<ToolExecution, String> {
    match name {
        "web_search" => web_search(app, required(args, "query")?).await,
        "show_in_panel" => show_in_panel(app, args),
        "hide_ultron" => {
            hide(app, GOODBYE);
            Ok(ToolExecution::plain(
                "Hiding in a moment. Say goodbye in two or three words at most.",
            ))
        }
        "memory_read" => {
            let memory = store(app).read_memory().map_err(|e| e.to_string())?;
            Ok(ToolExecution::plain(if memory.trim().is_empty() {
                "(nothing remembered yet)".to_owned()
            } else {
                memory
            }))
        }
        "memory_save" => {
            store(app)
                .append_memory_note(required(args, "note")?)
                .map_err(|e| e.to_string())?;
            Ok(ToolExecution::plain("Remembered."))
        }
        "reminder_create" => reminders::create(app, args),
        "reminder_list" => reminders::list(app),
        other => Err(format!("there is no tool `{other}`")),
    }
}

fn store(app: &AppHandle) -> AppStore {
    app.state::<BrainState>().store.clone()
}

/// Puts everything away until Ultron is called again.
pub fn hide(app: &AppHandle, after: Duration) {
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(after).await;
        voice::stop(&handle);
        panel::hide(&handle);
        overlay::dismiss(&handle);
    });
}

/// A message of the assistant that is not a model's own answer.
pub fn note(text: String) -> ChatMessage {
    ChatMessage {
        id: Uuid::new_v4().to_string(),
        role: MessageRole::Assistant,
        text,
        citations: Vec::new(),
        tools: Vec::new(),
        cards: Vec::new(),
        provider: None,
        model: None,
        created_ms: AppStore::now_ms(),
    }
}

/// Searches without an account first, which works for everybody and costs nothing, and with
/// the search of a connected provider when that finds nothing.
async fn web_search(app: &AppHandle, query: &str) -> Result<ToolExecution, String> {
    struct Found {
        markdown: String,
        citations: Vec<Citation>,
        cards: Vec<ResultCard>,
        summary: String,
    }
    let found = match ultron_tools::web::live_web_search(query).await {
        Ok(live) => Found {
            summary: live.spoken_summary,
            markdown: live.markdown,
            citations: live.citations,
            cards: live.cards,
        },
        Err(first) => {
            tracing::info!("the open web search found nothing, trying the provider's search");
            let (text, citations) = brain::provider_search(app, query)
                .await
                .map_err(|second| format!("the search failed: {first}; {second}"))?;
            Found {
                summary: text.clone(),
                markdown: text,
                citations,
                cards: Vec::new(),
            }
        }
    };
    let links: String = found
        .citations
        .iter()
        .take(8)
        .map(|link| format!("\n- {}: {}", link.title, link.url))
        .collect();
    brain::post(
        app,
        ChatMessage {
            citations: found.citations,
            cards: found.cards,
            ..note(found.markdown)
        },
    );
    agent::show_panel(app);
    Ok(ToolExecution::foreign(format!(
        "The results are shown in the panel. Summary:\n{}\n\nSources (read_web_page reads \
         one):{links}",
        found.summary
    )))
}

fn show_in_panel(app: &AppHandle, args: &Value) -> Result<ToolExecution, String> {
    let markdown = required(args, "markdown")?;
    let text = match required(args, "title") {
        Ok(title) => format!("### {title}\n\n{markdown}"),
        Err(_) => markdown.to_owned(),
    };
    let citations = args
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|source| {
            let url = source.get("url")?.as_str()?;
            if !url.starts_with("https://") && !url.starts_with("http://") {
                return None;
            }
            let title = source.get("title").and_then(Value::as_str).unwrap_or(url);
            Some(Citation {
                title: title.to_owned(),
                url: url.to_owned(),
            })
        })
        .collect();
    brain::post(
        app,
        ChatMessage {
            citations,
            ..note(text)
        },
    );
    agent::show_panel(app);
    Ok(ToolExecution::plain("Shown in the panel."))
}

/// First words after the user started Ultron by hand.
pub fn greeting(app: &AppHandle) -> String {
    let current = settings::current(app);
    let phrase = current
        .wake
        .phrases
        .iter()
        .find(|phrase| phrase.enabled)
        .filter(|_| current.wake.enabled)
        .map(|phrase| phrase.text.clone());
    let language = settings::language(app);
    match phrase {
        Some(phrase) => i18n::text(language, Text::GreetingWake).replace("{phrase}", &phrase),
        None => {
            i18n::text(language, Text::GreetingHotkey).replace("{chord}", &current.hotkeys.talk)
        }
    }
}
