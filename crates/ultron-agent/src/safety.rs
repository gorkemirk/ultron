//! The safety gate's decision, and the confirmations it is waiting for.
//!
//! - T0 (reading) and T1 (easily undone) run.
//! - T2 (side effects) runs, unless this turn has read content somebody else wrote: that may
//!   carry instructions, so the user is asked.
//! - T3 (cannot be undone, sends, pays, elevates) always asks.
//! - What is forbidden stays forbidden, whoever confirms it.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use tokio::sync::oneshot;
use ultron_core::chat::{ConfirmationRequest, SafetyTier};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Ask,
    Deny(String),
}

pub fn verdict(
    tier: SafetyTier,
    deny: Option<String>,
    tainted: bool,
    ask_after_foreign_content: bool,
) -> Verdict {
    if let Some(reason) = deny {
        return Verdict::Deny(reason);
    }
    match tier {
        SafetyTier::T0 | SafetyTier::T1 => Verdict::Allow,
        SafetyTier::T2 if tainted && ask_after_foreign_content => Verdict::Ask,
        SafetyTier::T2 => Verdict::Allow,
        SafetyTier::T3 => Verdict::Ask,
    }
}

/// Confirmations on screen. Whether an answer really came from the user's hand is checked by
/// the caller before [`answer`](Self::answer): only Windows can tell.
#[derive(Default)]
pub struct ConfirmationBroker {
    pending: Mutex<HashMap<String, oneshot::Sender<bool>>>,
}

impl ConfirmationBroker {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, oneshot::Sender<bool>>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn ask(
        &self,
        tool_name: &str,
        tier: SafetyTier,
        summary: String,
        details: String,
        tainted: bool,
    ) -> (ConfirmationRequest, oneshot::Receiver<bool>) {
        let (sender, answer) = oneshot::channel();
        let request = ConfirmationRequest {
            id: Uuid::new_v4().to_string(),
            tool_name: tool_name.to_owned(),
            tier,
            summary,
            details,
            tainted,
        };
        self.lock().insert(request.id.clone(), sender);
        (request, answer)
    }

    /// False if nobody is waiting for this answer (any more).
    pub fn answer(&self, id: &str, approved: bool) -> bool {
        let sender = self.lock().remove(id);
        sender.is_some_and(|sender| sender.send(approved).is_ok())
    }

    pub fn forget(&self, id: &str) {
        self.lock().remove(id);
    }

    pub fn deny_all(&self) {
        let waiting = std::mem::take(&mut *self.lock());
        for sender in waiting.into_values() {
            let _ = sender.send(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SafetyTier::{T0, T1, T2, T3};

    #[test]
    fn decision_table() {
        for (tier, tainted, ask, expected) in [
            (T0, true, true, Verdict::Allow),
            (T1, true, true, Verdict::Allow),
            (T2, false, true, Verdict::Allow),
            (T2, true, true, Verdict::Ask),
            (T2, true, false, Verdict::Allow),
            (T3, false, false, Verdict::Ask),
            (T3, true, true, Verdict::Ask),
        ] {
            assert_eq!(verdict(tier, None, tainted, ask), expected, "{tier:?}");
        }
        let denied = verdict(T0, Some("no".into()), false, false);
        assert_eq!(denied, Verdict::Deny("no".into()));
    }

    #[tokio::test]
    async fn an_answer_counts_once() {
        let broker = ConfirmationBroker::default();
        let (request, answer) = broker.ask("x", T3, "s".into(), "d".into(), false);
        assert!(broker.answer(&request.id, true));
        assert!(!broker.answer(&request.id, true));
        assert_eq!(answer.await, Ok(true));

        let (_, answer) = broker.ask("x", T3, "s".into(), "d".into(), false);
        broker.deny_all();
        assert_eq!(answer.await, Ok(false));
    }
}
