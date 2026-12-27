//! When an autonomous turn has to end.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::{Duration, Instant};

/// Model turns in one task. Working through a settings dialog takes about fifteen.
pub const MAX_STEPS: usize = 40;
/// A task that takes longer has gone astray, and the user is locked out of their screen.
const MAX_TIME: Duration = Duration::from_secs(12 * 60);
/// From here on the model is told to come to an end.
const LAST_STEPS: usize = 3;
/// The same call with the same result this many times in a row.
const HINT_AFTER: usize = 3;
const STOP_AFTER: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    Fine,
    /// Few steps left: the model should finish and report.
    Wrap(usize),
    Over,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    No,
    /// Going round in circles: tell the model.
    Hint,
    Stop,
}

#[derive(Debug)]
pub struct LoopGuard {
    started: Instant,
    steps: usize,
    last: Option<u64>,
    same: usize,
}

impl Default for LoopGuard {
    fn default() -> Self {
        Self {
            started: Instant::now(),
            steps: 0,
            last: None,
            same: 0,
        }
    }
}

impl LoopGuard {
    /// Call before each model turn.
    pub fn next_step(&mut self) -> Pace {
        self.steps += 1;
        if self.steps > MAX_STEPS || self.started.elapsed() > MAX_TIME {
            Pace::Over
        } else if self.steps + LAST_STEPS > MAX_STEPS {
            Pace::Wrap(MAX_STEPS - self.steps)
        } else {
            Pace::Fine
        }
    }

    /// Call after each tool call. Looking at a changing screen again and again is fine; what
    /// counts is the same call that keeps giving the same answer.
    pub fn after_call(&mut self, name: &str, arguments: &str, result: &str) -> Repeat {
        let mut hasher = DefaultHasher::new();
        (name, arguments, result).hash(&mut hasher);
        let key = Some(hasher.finish());
        self.same = if self.last == key { self.same + 1 } else { 1 };
        self.last = key;
        match self.same {
            n if n >= STOP_AFTER => Repeat::Stop,
            n if n >= HINT_AFTER => Repeat::Hint,
            _ => Repeat::No,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_are_noticed_and_progress_is_not() {
        let mut guard = LoopGuard::default();
        for i in 0..20 {
            let screen = format!("screen {i}");
            assert_eq!(
                guard.after_call("take_screenshot", "{}", &screen),
                Repeat::No
            );
        }
        let mut click = || guard.after_call("ui_click", r#"{"id":4}"#, "nothing changed");
        assert_eq!(click(), Repeat::No);
        assert_eq!(click(), Repeat::No);
        assert_eq!(click(), Repeat::Hint);
        assert_eq!(click(), Repeat::Hint);
        assert_eq!(click(), Repeat::Stop);
        assert_eq!(guard.after_call("get_time", "{}", "12:00"), Repeat::No);
    }

    #[test]
    fn a_turn_ends_after_a_warning() {
        let mut guard = LoopGuard::default();
        let paces: Vec<Pace> = (0..=MAX_STEPS).map(|_| guard.next_step()).collect();
        assert_eq!(paces[0], Pace::Fine);
        assert_eq!(paces[MAX_STEPS - LAST_STEPS - 1], Pace::Fine);
        assert_eq!(paces[MAX_STEPS - 1], Pace::Wrap(0));
        assert_eq!(paces[MAX_STEPS], Pace::Over);
    }
}
