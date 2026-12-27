//! Durable local data store: conversations with Turkish-aware full-text search, usage ledger,
//! audit log, persistent Markdown memory, and reminders.
//!
//! Uses atomic JSON files + append-only JSONL logs under `%LOCALAPPDATA%\Ultron\store\`, keeping
//! zero C FFI dependencies while guaranteeing crash safety and fast offline search.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use time::OffsetDateTime;
use ultron_core::chat::{
    AuditEntry, ChatMessage, Conversation, ConversationSummary, UsageRecord, UsageSummary,
};
use ultron_core::text::fold_tr;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: String,
    pub text: String,
    pub due_ms: i64,
    pub fired: bool,
    pub created_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchHit {
    pub conversation_id: String,
    pub conversation_title: String,
    pub message_id: String,
    pub snippet: String,
    pub created_ms: i64,
    pub score: u32,
}

#[derive(Clone)]
pub struct AppStore {
    root: PathBuf,
}

impl AppStore {
    pub fn in_dir(data_dir: PathBuf) -> Self {
        Self { root: data_dir }
    }

    fn conv_dir(&self) -> PathBuf {
        self.root.join("conversations")
    }

    fn usage_path(&self) -> PathBuf {
        self.root.join("usage.jsonl")
    }

    fn audit_path(&self) -> PathBuf {
        self.root.join("audit.jsonl")
    }

    pub fn memory_path(&self) -> PathBuf {
        self.root.join("memory.md")
    }

    fn reminders_path(&self) -> PathBuf {
        self.root.join("reminders.json")
    }

    pub fn now_ms() -> i64 {
        (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64
    }

    // ---- Conversations ----

    pub fn new_conversation(&self) -> Conversation {
        let now = Self::now_ms();
        Conversation {
            id: Uuid::new_v4().to_string(),
            title: String::new(),
            created_ms: now,
            updated_ms: now,
            last_interaction_id: None,
            messages: Vec::new(),
        }
    }

    pub fn save_conversation(&self, conv: &Conversation) -> Result<(), StoreError> {
        let dir = self.conv_dir();
        fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{}.json", conv.id));
        let bytes = serde_json::to_vec_pretty(conv)?;
        atomic_write(&path, &bytes)?;
        Ok(())
    }

    pub fn load_conversation(&self, id: &str) -> Result<Option<Conversation>, StoreError> {
        let path = self.conv_dir().join(format!("{id}.json"));
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn list_conversations(&self, limit: usize) -> Result<Vec<ConversationSummary>, StoreError> {
        let dir = self.conv_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(bytes) = fs::read(&path)
                && let Ok(conv) = serde_json::from_slice::<Conversation>(&bytes)
            {
                items.push(ConversationSummary {
                    id: conv.id,
                    title: if conv.title.is_empty() {
                        conv.messages
                            .first()
                            .map(|m| truncate(&m.text, 64))
                            .unwrap_or_default()
                    } else {
                        conv.title
                    },
                    updated_ms: conv.updated_ms,
                    message_count: conv.messages.len(),
                });
            }
        }
        items.sort_by_key(|a| std::cmp::Reverse(a.updated_ms));
        items.truncate(limit);
        Ok(items)
    }

    /// Turkish-aware full-text search across all stored conversations.
    pub fn search_messages(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, StoreError> {
        let folded_query = fold_tr(query);
        let terms: Vec<&str> = folded_query.split_whitespace().collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let dir = self.conv_dir();
        if !dir.exists() {
            return Ok(Vec::new());
        }
        let mut hits = Vec::new();
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(conv) = serde_json::from_slice::<Conversation>(&bytes) else {
                continue;
            };
            for msg in &conv.messages {
                let hay = fold_tr(&msg.text);
                let mut matched_terms = 0u32;
                let mut total_occurrences = 0u32;
                for term in &terms {
                    let count = hay.matches(term).count() as u32;
                    if count > 0 {
                        matched_terms += 1;
                        total_occurrences += count;
                    }
                }
                if matched_terms > 0 {
                    let score = matched_terms * 100 + total_occurrences.min(50);
                    hits.push(SearchHit {
                        conversation_id: conv.id.clone(),
                        conversation_title: conv.title.clone(),
                        message_id: msg.id.clone(),
                        snippet: truncate(&msg.text, 160),
                        created_ms: msg.created_ms,
                        score,
                    });
                }
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.created_ms.cmp(&a.created_ms))
        });
        hits.truncate(limit);
        Ok(hits)
    }

    pub fn append_message(
        &self,
        conv: &mut Conversation,
        message: ChatMessage,
    ) -> Result<(), StoreError> {
        if conv.title.is_empty() && !message.text.trim().is_empty() {
            conv.title = truncate(message.text.trim(), 64);
        }
        conv.updated_ms = message.created_ms;
        conv.messages.push(message);
        self.save_conversation(conv)
    }

    // ---- Usage Ledger ----

    pub fn record_usage(&self, record: &UsageRecord) -> Result<(), StoreError> {
        append_jsonl(&self.usage_path(), record)
    }

    /// `utc_offset_ms` is how far the user's clock is ahead of UTC: their day starts at midnight.
    pub fn usage_summary(
        &self,
        daily_limit_usd: f64,
        utc_offset_ms: i64,
    ) -> Result<UsageSummary, StoreError> {
        let now = Self::now_ms();
        let day_ms = 24 * 60 * 60 * 1000i64;
        let today_start = now - (now + utc_offset_ms).rem_euclid(day_ms);
        let month_start = now - 30 * day_ms;

        let mut summary = UsageSummary {
            daily_limit_usd,
            ..UsageSummary::default()
        };

        let path = self.usage_path();
        if !path.exists() {
            return Ok(summary);
        }
        let raw = fs::read_to_string(&path)?;
        for line in raw.lines() {
            if let Ok(rec) = serde_json::from_str::<UsageRecord>(line) {
                if rec.timestamp_ms >= month_start {
                    summary.month_usd += rec.cost_usd;
                }
                if rec.timestamp_ms >= today_start {
                    summary.today_usd += rec.cost_usd;
                    summary.today_requests += 1;
                    summary.today_input_tokens += rec.input_tokens + rec.audio_in_tokens;
                    summary.today_output_tokens += rec.output_tokens + rec.audio_out_tokens;
                }
            }
        }
        Ok(summary)
    }

    // ---- Audit Log ----

    pub fn record_audit(&self, entry: &AuditEntry) -> Result<(), StoreError> {
        append_jsonl(&self.audit_path(), entry)
    }

    pub fn recent_audit(&self, limit: usize) -> Result<Vec<AuditEntry>, StoreError> {
        let path = self.audit_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)?;
        let mut entries: Vec<AuditEntry> = raw
            .lines()
            .filter_map(|line| serde_json::from_str::<AuditEntry>(line).ok())
            .collect();
        entries.reverse();
        entries.truncate(limit);
        Ok(entries)
    }

    // ---- Memory (editable Markdown) ----

    pub fn read_memory(&self) -> Result<String, StoreError> {
        let path = self.memory_path();
        match fs::read_to_string(&path) {
            Ok(text) => Ok(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn write_memory(&self, content: &str) -> Result<(), StoreError> {
        fs::create_dir_all(&self.root)?;
        atomic_write(&self.memory_path(), content.as_bytes())?;
        Ok(())
    }

    pub fn append_memory_note(&self, note: &str) -> Result<String, StoreError> {
        let mut existing = self.read_memory()?;
        if !existing.is_empty() && !existing.ends_with('\n') {
            existing.push('\n');
        }
        existing.push_str("- ");
        existing.push_str(note.trim());
        existing.push('\n');
        self.write_memory(&existing)?;
        Ok(existing)
    }

    // ---- Reminders ----

    pub fn list_reminders(&self) -> Result<Vec<Reminder>, StoreError> {
        let path = self.reminders_path();
        match fs::read(&path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save_reminders(&self, reminders: &[Reminder]) -> Result<(), StoreError> {
        fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_vec_pretty(reminders)?;
        atomic_write(&self.reminders_path(), &bytes)?;
        Ok(())
    }

    pub fn add_reminder(&self, text: String, due_ms: i64) -> Result<Reminder, StoreError> {
        let mut all = self.list_reminders()?;
        let reminder = Reminder {
            id: Uuid::new_v4().to_string(),
            text,
            due_ms,
            fired: false,
            created_ms: Self::now_ms(),
        };
        all.push(reminder.clone());
        self.save_reminders(&all)?;
        Ok(reminder)
    }
}

fn append_jsonl<T: Serialize>(path: &Path, item: &T) -> Result<(), StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut line = serde_json::to_string(item)?;
    line.push('\n');
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())?;
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().nth(max_chars).is_some() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_core::chat::{AuditDecision, MessageRole, SafetyTier};
    use ultron_core::models::ProviderId;

    fn temp_store() -> (PathBuf, AppStore) {
        let dir = std::env::temp_dir().join(format!("ultron-db-test-{}", Uuid::new_v4()));
        (dir.clone(), AppStore::in_dir(dir))
    }

    #[test]
    fn conversations_persist_and_support_turkish_search() {
        let (dir, store) = temp_store();
        let mut conv = store.new_conversation();
        store
            .append_message(
                &mut conv,
                ChatMessage {
                    id: "m1".to_owned(),
                    role: MessageRole::User,
                    text: "İstanbul'da yarın hava nasıl olacak?".to_owned(),
                    citations: vec![],
                    tools: vec![],
                    cards: vec![],
                    provider: None,
                    model: None,
                    created_ms: AppStore::now_ms(),
                },
            )
            .unwrap();

        let hits = store.search_messages("istanbul hava", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].message_id, "m1");
        assert_eq!(store.list_conversations(10).unwrap().len(), 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn usage_audit_memory_and_reminders_round_trip() {
        let (dir, store) = temp_store();
        store
            .record_usage(&UsageRecord {
                timestamp_ms: AppStore::now_ms(),
                provider: ProviderId::Gemini,
                model: "gemini-helium".to_owned(),
                input_tokens: 1000,
                output_tokens: 500,
                audio_in_tokens: 0,
                audio_out_tokens: 0,
                cost_usd: 0.00525,
            })
            .unwrap();
        let summary = store.usage_summary(5.0, 0).unwrap();
        assert_eq!(summary.today_requests, 1);
        assert!((summary.today_usd - 0.00525).abs() < 1e-6);

        store
            .record_audit(&AuditEntry {
                timestamp_ms: AppStore::now_ms(),
                tool_name: "open_app".to_owned(),
                tier: SafetyTier::T1,
                tainted: false,
                decision: AuditDecision::Allowed,
                summary: "Opened Notepad".to_owned(),
            })
            .unwrap();
        assert_eq!(store.recent_audit(5).unwrap().len(), 1);

        store
            .append_memory_note("Kullanıcı kahveyi şekersiz içer")
            .unwrap();
        assert!(store.read_memory().unwrap().contains("şekersiz"));

        let rem = store
            .add_reminder("Su iç".to_owned(), AppStore::now_ms() + 60_000)
            .unwrap();
        assert_eq!(store.list_reminders().unwrap()[0].id, rem.id);

        let _ = fs::remove_dir_all(dir);
    }
}
