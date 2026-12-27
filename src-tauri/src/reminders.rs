//! Reminders: set by a tool, shown, written into the conversation and read out when due.

use std::time::Duration;

use serde_json::Value;
use tauri::{AppHandle, Manager};
use ultron_store::AppStore;
use ultron_tools::ToolExecution;

use crate::brain::BrainState;
use crate::i18n::{self, Text};
use crate::{app_tools, brain, overlay, settings, voice};

const CHECK_EVERY: Duration = Duration::from_secs(10);
const ON_SCREEN: Duration = Duration::from_secs(12);
const LONGEST_MINUTES: i64 = 60 * 24 * 366;

pub fn create(app: &AppHandle, args: &Value) -> Result<ToolExecution, String> {
    let text = args
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or("missing `text`")?;
    let minutes = args
        .get("in_minutes")
        .and_then(|value| {
            value
                .as_i64()
                .or_else(|| value.as_f64().map(|n| n.round() as i64))
                .or_else(|| value.as_str()?.trim().parse().ok())
        })
        .ok_or("missing `in_minutes`")?
        .clamp(1, LONGEST_MINUTES);
    app.state::<BrainState>()
        .store
        .add_reminder(text.to_owned(), AppStore::now_ms() + minutes * 60_000)
        .map_err(|e| e.to_string())?;
    Ok(ToolExecution::plain(format!(
        "The reminder is set, {minutes} minutes from now."
    )))
}

pub fn list(app: &AppHandle) -> Result<ToolExecution, String> {
    let now = AppStore::now_ms();
    let mut open: Vec<_> = app
        .state::<BrainState>()
        .store
        .list_reminders()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|reminder| !reminder.fired)
        .collect();
    open.sort_by_key(|reminder| reminder.due_ms);
    if open.is_empty() {
        return Ok(ToolExecution::plain("There are no reminders."));
    }
    let lines: Vec<String> = open
        .iter()
        .map(|reminder| {
            let minutes = ((reminder.due_ms - now) / 60_000).max(0);
            format!("- in {minutes} minutes: {}", reminder.text)
        })
        .collect();
    Ok(ToolExecution::plain(lines.join("\n")))
}

/// Looks for due reminders for as long as the app runs.
pub fn watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut tick = tokio::time::interval(CHECK_EVERY);
        loop {
            tick.tick().await;
            fire_due(&app);
        }
    });
}

fn fire_due(app: &AppHandle) {
    let store = app.state::<BrainState>().store.clone();
    let Ok(mut all) = store.list_reminders() else {
        return;
    };
    let now = AppStore::now_ms();
    let mut due = Vec::new();
    for reminder in &mut all {
        if !reminder.fired && reminder.due_ms <= now {
            reminder.fired = true;
            due.push(reminder.text.clone());
        }
    }
    if due.is_empty() {
        return;
    }
    if let Err(error) = store.save_reminders(&all) {
        // Not shown now, or it would come back every few seconds.
        tracing::error!(%error, "the reminders could not be saved");
        return;
    }
    tracing::info!(count = due.len(), "reminders are due");
    let text =
        i18n::text(settings::language(app), Text::Reminder).replace("{text}", &due.join("; "));
    brain::post(app, app_tools::note(format!("⏰ {text}")));
    overlay::show_for(app, ON_SCREEN);
    voice::announce(app, &text);
}
