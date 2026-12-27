//! Which accounts are connected, signing in and out, and the ChatGPT plan's token.

use tauri::{AppHandle, Manager, WebviewWindow};
use tokio::sync::Mutex;
use ultron_bridge::antigravity::{self, AgyStatus};
use ultron_core::chat::AccountStatus;
use ultron_core::models::ProviderId;
use ultron_core::settings::UiLanguage;
use ultron_providers::{CancellationToken, ProviderError, chatgpt_oauth};
use ultron_store::{AppStore, SecretString};

use crate::brain::{self, BrainState};
use crate::i18n::{self, Text};
use crate::ipc::{self, Command, IpcError, IpcErrorCode};
use crate::settings;

/// The name the ChatGPT tokens are stored under.
const CHATGPT: &str = "chatgpt";
/// A token that ends within this time is replaced before it is used.
const EXPIRES_SOON_MS: i64 = 90_000;

/// What has to be remembered about the ChatGPT sign-in while the app runs.
#[derive(Default)]
pub struct ChatGpt {
    /// Every refresh returns a new refresh token and ends the old one: two at once would sign
    /// the user out.
    refreshing: Mutex<()>,
    models: Mutex<Option<Vec<String>>>,
    /// The sign-in that is waiting for the browser.
    signing_in: std::sync::Mutex<Option<CancellationToken>>,
}

/// The accounts that can answer right now, without asking any of them.
pub fn connected(brain: &BrainState) -> Vec<ProviderId> {
    ProviderId::ALL
        .into_iter()
        .filter(|provider| match provider {
            ProviderId::Gemini | ProviderId::OpenAi | ProviderId::Anthropic => {
                matches!(brain.secrets.get_api_key(*provider), Ok(Some(_)))
            }
            ProviderId::ChatGptPlan => matches!(brain.secrets.get_oauth(CHATGPT), Ok(Some(_))),
            ProviderId::Antigravity => antigravity::find_agy_exe().is_some(),
            ProviderId::ClaudeCode => claude_code_installed(),
        })
        .collect()
}

#[cfg(feature = "claude-code-bridge")]
fn claude_code_installed() -> bool {
    ultron_bridge::claude_code::find_claude_exe().is_some()
}

#[cfg(not(feature = "claude-code-bridge"))]
fn claude_code_installed() -> bool {
    false
}

/// A token for the ChatGPT plan, refreshed when it is about to end.
pub async fn chatgpt_token(brain: &BrainState) -> Result<SecretString, ProviderError> {
    let _refreshing = brain.chatgpt.refreshing.lock().await;
    let bundle = brain
        .secrets
        .get_oauth(CHATGPT)
        .map_err(|e| ProviderError::Auth(e.to_string()))?
        .ok_or_else(|| ProviderError::Auth("ChatGPT is not connected".to_owned()))?;
    if bundle.expires_at_ms > AppStore::now_ms() + EXPIRES_SOON_MS {
        return Ok(bundle.access_token);
    }
    match chatgpt_oauth::refresh(&bundle).await {
        Ok(fresh) => {
            if let Err(error) = brain.secrets.set_oauth(CHATGPT, &fresh) {
                tracing::error!(%error, "the new ChatGPT token could not be saved");
            }
            Ok(fresh.access_token)
        }
        Err(error) => {
            if matches!(error, ProviderError::Auth(_)) {
                tracing::warn!("ChatGPT ended the sign-in; the user has to sign in again");
                let _ = brain.secrets.delete_oauth(CHATGPT);
            }
            Err(error)
        }
    }
}

/// The model to use on the plan: the wanted one if the plan has it, else the plan's first.
pub async fn plan_model(brain: &BrainState, token: &SecretString, wanted: &str) -> String {
    let mut models = brain.chatgpt.models.lock().await;
    if models.is_none() {
        match brain.openai.plan_models(token.expose()).await {
            Ok(found) if !found.is_empty() => *models = Some(found),
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "the plan's models could not be listed"),
        }
    }
    match models.as_deref() {
        Some(found) if !found.iter().any(|model| model == wanted) => found[0].clone(),
        _ => wanted.to_owned(),
    }
}

fn status(provider: ProviderId, connected: bool) -> AccountStatus {
    AccountStatus {
        provider,
        connected,
        label: None,
        free_tier: false,
        warning: None,
    }
}

fn list(brain: &BrainState, agy: &AgyStatus, language: UiLanguage) -> Vec<AccountStatus> {
    let text = |key| Some(i18n::text(language, key));
    ProviderId::ALL
        .into_iter()
        .filter(|provider| {
            *provider != ProviderId::ClaudeCode || cfg!(feature = "claude-code-bridge")
        })
        .map(|provider| match provider {
            ProviderId::Gemini | ProviderId::OpenAi | ProviderId::Anthropic => {
                let key = brain.secrets.get_api_key(provider).ok().flatten();
                AccountStatus {
                    label: key.as_ref().map(SecretString::masked_suffix),
                    ..status(provider, key.is_some())
                }
            }
            ProviderId::ChatGptPlan => {
                let bundle = brain.secrets.get_oauth(CHATGPT).ok().flatten();
                AccountStatus {
                    label: bundle.as_ref().and_then(|b| b.account_label.clone()),
                    ..status(provider, bundle.is_some())
                }
            }
            ProviderId::Antigravity => AccountStatus {
                warning: if !agy.installed {
                    text(Text::AntigravityMissing)
                } else if !agy.signed_in {
                    text(Text::AntigravitySignedOut)
                } else {
                    None
                },
                ..status(provider, agy.installed && agy.signed_in)
            },
            ProviderId::ClaudeCode => {
                let installed = claude_code_installed();
                AccountStatus {
                    warning: (!installed).then(|| i18n::text(language, Text::ClaudeCodeMissing)),
                    ..status(provider, installed)
                }
            }
        })
        .collect()
}

#[tauri::command]
pub async fn accounts_list(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Vec<AccountStatus>, IpcError> {
    ipc::guard(&window, Command::AccountsList)?;
    let agy = antigravity::check_status().await;
    Ok(list(
        &app.state::<BrainState>(),
        &agy,
        settings::language(&app),
    ))
}

/// Checks a key with its provider and stores it. Without a connection it is stored unchecked.
#[tauri::command]
pub async fn account_set_api_key(
    window: WebviewWindow,
    app: AppHandle,
    provider: ProviderId,
    api_key: String,
) -> Result<AccountStatus, IpcError> {
    ipc::guard(&window, Command::AccountSetApiKey)?;
    let key = SecretString::new(api_key.trim());
    if key.expose().is_empty() {
        return Err(IpcError::invalid("the key is empty"));
    }
    let brain = app.state::<BrainState>();
    let language = settings::language(&app);
    let checked = match provider {
        ProviderId::Gemini => brain.gemini.validate_api_key(key.expose()).await,
        ProviderId::OpenAi => brain.openai.validate_api_key(key.expose()).await,
        ProviderId::Anthropic => brain.anthropic.validate_api_key(key.expose()).await,
        _ => return Err(IpcError::invalid("this account does not use a key")),
    };
    let warning = match checked {
        Ok(check) if check.valid => None,
        Ok(check) => {
            tracing::info!(provider = provider.as_str(), detail = ?check.detail, "key refused");
            return Err(IpcError::invalid(i18n::text(language, Text::KeyRefused)));
        }
        Err(error) => {
            tracing::warn!(%error, provider = provider.as_str(), "a key was stored unchecked");
            Some(i18n::text(language, Text::KeyUnchecked))
        }
    };
    brain
        .secrets
        .set_api_key(provider, key.expose())
        .map_err(|e| IpcError::internal("could not save the key", &e))?;
    tracing::info!(provider = provider.as_str(), "key saved");
    Ok(AccountStatus {
        label: Some(key.masked_suffix()),
        warning,
        ..status(provider, true)
    })
}

/// Signs in with ChatGPT in the user's browser. Returns when the browser is done.
#[tauri::command]
pub async fn account_login_chatgpt(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<AccountStatus, IpcError> {
    ipc::guard(&window, Command::AccountLoginChatGpt)?;
    let brain = app.state::<BrainState>();
    let language = settings::language(&app);
    let failed = |error: &ProviderError| {
        IpcError::new(IpcErrorCode::Unavailable, brain::explain(language, error))
    };

    // Clicking the button again starts over: the port is needed again.
    let cancel = CancellationToken::new();
    let previous = brain
        .chatgpt
        .signing_in
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .replace(cancel.clone());
    if let Some(previous) = previous {
        previous.cancel();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }

    let registration = brain
        .secrets
        .registration(CHATGPT)
        .map_err(|e| IpcError::internal("could not prepare the sign-in", &e))?;
    let earlier = brain.secrets.get_oauth(CHATGPT).ok().flatten();
    let hint = earlier.as_ref().and_then(|b| b.id_token.as_ref());
    let sign_in = chatgpt_oauth::SignIn::start(registration, hint)
        .await
        .map_err(|e| failed(&e))?;
    ultron_tools::apps::open_url(&sign_in.url, false)
        .map_err(|e| IpcError::new(IpcErrorCode::Unavailable, e))?;

    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Ultron</title><body style=\"font:18px \
         'Segoe UI',sans-serif;background:#0b0d14;color:#e8ecf4;display:grid;place-items:center;\
         height:100vh;margin:0\"><p>{}</p>",
        i18n::text(language, Text::BrowserDone)
    );
    let signed_in = sign_in.finish(&page, &cancel).await.map_err(|error| {
        tracing::warn!(%error, "the ChatGPT sign-in did not finish");
        failed(&error)
    })?;
    brain
        .secrets
        .set_registration(CHATGPT, &signed_in.registration)
        .and_then(|()| brain.secrets.set_oauth(CHATGPT, &signed_in.bundle))
        .map_err(|e| IpcError::internal("could not save the sign-in", &e))?;
    *brain.chatgpt.models.lock().await = None;
    tracing::info!("signed in with ChatGPT");
    Ok(AccountStatus {
        label: signed_in.bundle.account_label,
        ..status(ProviderId::ChatGptPlan, true)
    })
}

/// Signs in to Google through Antigravity's own program.
#[tauri::command]
pub async fn account_login_antigravity(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<AgyStatus, IpcError> {
    ipc::guard(&window, Command::AccountLoginAntigravity)?;
    let Some(exe) = antigravity::find_agy_exe() else {
        return Err(IpcError::new(
            IpcErrorCode::Unavailable,
            i18n::text(settings::language(&app), Text::AntigravityMissing),
        ));
    };
    antigravity::login_and_check(&exe)
        .await
        .map_err(|e| IpcError::new(IpcErrorCode::Unavailable, e))
}

#[tauri::command]
pub async fn account_remove(
    window: WebviewWindow,
    app: AppHandle,
    provider: ProviderId,
) -> Result<(), IpcError> {
    ipc::guard(&window, Command::AccountRemove)?;
    let brain = app.state::<BrainState>();
    if provider == ProviderId::ChatGptPlan {
        let _refreshing = brain.chatgpt.refreshing.lock().await;
        if let Ok(Some(bundle)) = brain.secrets.get_oauth(CHATGPT)
            && let Err(error) = chatgpt_oauth::revoke(&bundle).await
        {
            // Signing out here must work without a connection too.
            tracing::warn!(%error, "ChatGPT was not told about the sign-out");
        }
        brain
            .secrets
            .delete_oauth(CHATGPT)
            .map_err(|e| IpcError::internal("could not remove the sign-in", &e))?;
        *brain.chatgpt.models.lock().await = None;
    } else if provider.uses_api_key() {
        brain
            .secrets
            .delete_api_key(provider)
            .map_err(|e| IpcError::internal("could not remove the key", &e))?;
    }
    tracing::info!(provider = provider.as_str(), "account removed");
    Ok(())
}
