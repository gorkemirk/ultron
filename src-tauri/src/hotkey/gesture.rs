//! What the talk shortcut means: a tap starts a conversation and another tap ends it; holding
//! the shortcut talks for as long as it is held.
//!
//! The decision is made from two moments only, the press and the release, so it is a small
//! state machine without timers:
//!
//! - A press while no conversation is open starts one at once. Nobody waits to see whether the
//!   press becomes a tap or a hold: the microphone must be open before the first word.
//! - If that press is released quickly it was a tap, and the conversation stays open.
//! - If it is held longer it was push-to-talk, and letting go ends the conversation.
//! - A press while a conversation is open ends it, when the shortcut is let go.

use std::time::{Duration, Instant};

/// The longest press that still counts as a tap.
pub const TAP_MAX: Duration = Duration::from_millis(350);

/// What the gesture asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TalkCommand {
    Start,
    Stop,
}

#[derive(Debug, Default)]
pub struct TalkGesture {
    /// The press that has not been released yet.
    press: Option<Press>,
}

#[derive(Debug, Clone, Copy)]
struct Press {
    at: Instant,
    /// Whether this press started the conversation (as opposed to finding one open).
    started: bool,
}

impl TalkGesture {
    /// The shortcut went down at `now`. `conversation_open` is whether a conversation is open
    /// at this moment, however it was started (the orb, the wake word, this shortcut).
    pub fn press(&mut self, now: Instant, conversation_open: bool) -> Option<TalkCommand> {
        let started = !conversation_open;
        self.press = Some(Press { at: now, started });
        started.then_some(TalkCommand::Start)
    }

    /// The shortcut was let go at `now`.
    pub fn release(&mut self, now: Instant) -> Option<TalkCommand> {
        let press = self.press.take()?;
        if !press.started {
            // The press found a conversation open: this is the tap that ends it.
            return Some(TalkCommand::Stop);
        }
        let held = now.saturating_duration_since(press.at);
        // A tap leaves the conversation it started open; a hold was push-to-talk.
        (held > TAP_MAX).then_some(TalkCommand::Stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn a_press_starts_a_conversation_at_once() {
        let mut gesture = TalkGesture::default();
        assert_eq!(
            gesture.press(Instant::now(), false),
            Some(TalkCommand::Start)
        );
    }

    #[test]
    fn a_tap_leaves_the_conversation_open() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start, false);
        assert_eq!(gesture.release(start + ms(120)), None);
    }

    #[test]
    fn a_second_tap_ends_it() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start, false);
        gesture.release(start + ms(120));
        // The conversation is open now.
        assert_eq!(gesture.press(start + ms(5000), true), None);
        assert_eq!(gesture.release(start + ms(5100)), Some(TalkCommand::Stop));
    }

    #[test]
    fn holding_is_push_to_talk() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        assert_eq!(gesture.press(start, false), Some(TalkCommand::Start));
        assert_eq!(gesture.release(start + ms(2400)), Some(TalkCommand::Stop));
        // Afterwards everything starts over.
        assert_eq!(
            gesture.press(start + ms(9000), false),
            Some(TalkCommand::Start)
        );
    }

    #[test]
    fn the_limit_between_a_tap_and_a_hold() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start, false);
        assert_eq!(gesture.release(start + TAP_MAX), None);
        gesture.press(start, false);
        assert_eq!(
            gesture.release(start + TAP_MAX + ms(1)),
            Some(TalkCommand::Stop)
        );
    }

    #[test]
    fn a_long_press_on_an_open_conversation_ends_it_on_release() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        assert_eq!(gesture.press(start, true), None);
        assert_eq!(gesture.release(start + ms(3000)), Some(TalkCommand::Stop));
    }

    #[test]
    fn a_release_without_a_press_means_nothing() {
        let mut gesture = TalkGesture::default();
        assert_eq!(gesture.release(Instant::now()), None);
        // And a release is used up once.
        let start = Instant::now();
        gesture.press(start, true);
        assert_eq!(gesture.release(start + ms(50)), Some(TalkCommand::Stop));
        assert_eq!(gesture.release(start + ms(60)), None);
    }

    #[test]
    fn a_conversation_that_ended_by_itself_during_a_hold_is_not_ended_twice_wrongly() {
        // Push-to-talk: the release asks to stop even if the conversation already ended; the
        // receiver of `Stop` has to accept that (stopping nothing is not an error).
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start, false);
        assert_eq!(gesture.release(start + ms(900)), Some(TalkCommand::Stop));
    }

    #[test]
    fn a_release_that_seems_to_come_before_its_press_counts_as_a_tap() {
        // Clocks read on two threads can disagree by a hair.
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start + ms(5), false);
        assert_eq!(gesture.release(start), None);
    }

    #[test]
    fn a_new_press_replaces_one_whose_release_was_lost() {
        let start = Instant::now();
        let mut gesture = TalkGesture::default();
        gesture.press(start, false);
        // No release arrived; the conversation was closed some other way.
        assert_eq!(
            gesture.press(start + ms(60_000), false),
            Some(TalkCommand::Start)
        );
        assert_eq!(gesture.release(start + ms(60_100)), None);
    }
}
