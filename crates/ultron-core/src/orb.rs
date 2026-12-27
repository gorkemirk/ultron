//! The orb's state: the one visible summary of what the assistant is doing.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// What the orb shows. The main process owns the current value and broadcasts every change
/// to the windows; the frontend only renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbState {
    /// Waiting for the wake word or the hotkey.
    #[default]
    Idle,
    /// The microphone is off; the wake word does not work.
    Muted,
    /// A voice session is open and the user has the floor.
    Listening,
    /// The model is working on an answer.
    Thinking,
    /// The assistant is talking.
    Speaking,
    /// The agent is operating the computer.
    Acting,
    /// A risky action waits for the user's confirmation.
    Confirm,
    /// Something failed; details are in the panel.
    Error,
}

impl OrbState {
    pub const ALL: [OrbState; 8] = [
        OrbState::Idle,
        OrbState::Muted,
        OrbState::Listening,
        OrbState::Thinking,
        OrbState::Speaking,
        OrbState::Acting,
        OrbState::Confirm,
        OrbState::Error,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            OrbState::Idle => "idle",
            OrbState::Muted => "muted",
            OrbState::Listening => "listening",
            OrbState::Thinking => "thinking",
            OrbState::Speaking => "speaking",
            OrbState::Acting => "acting",
            OrbState::Confirm => "confirm",
            OrbState::Error => "error",
        }
    }
}

impl fmt::Display for OrbState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "unknown orb state `{0}` (expected one of: idle, muted, listening, thinking, speaking, acting, confirm, error)"
)]
pub struct UnknownOrbState(pub String);

impl FromStr for OrbState {
    type Err = UnknownOrbState;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        OrbState::ALL
            .into_iter()
            .find(|state| state.as_str() == s)
            .ok_or_else(|| UnknownOrbState(s.to_owned()))
    }
}

/// Everything that can claim the orb at one moment. Each subsystem owns one flag (the voice
/// session sets `listening` and `speaking`, the agent sets `acting` and `confirm`, ...); the
/// orb shows the most urgent one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Activity {
    /// The microphone is off on purpose (privacy switch).
    pub muted: bool,
    pub listening: bool,
    pub thinking: bool,
    pub speaking: bool,
    pub acting: bool,
    /// A risky action waits for the user.
    pub confirm: bool,
    /// Something just failed. The owner clears this after a moment.
    pub error: bool,
}

impl Activity {
    /// What the orb shows: the user's attention matters most (an error, then a pending
    /// confirmation), then what the assistant is doing, then what it is waiting for.
    pub fn orb_state(self) -> OrbState {
        if self.error {
            OrbState::Error
        } else if self.confirm {
            OrbState::Confirm
        } else if self.acting {
            OrbState::Acting
        } else if self.speaking {
            OrbState::Speaking
        } else if self.thinking {
            OrbState::Thinking
        } else if self.listening {
            OrbState::Listening
        } else if self.muted {
            OrbState::Muted
        } else {
            OrbState::Idle
        }
    }
}

/// Audio levels that move the orb, each from 0.0 (silence) to 1.0 (loud).
/// Sent to the stage as the `orb:levels` event while a conversation is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct OrbLevels {
    /// The user's voice.
    pub mic: f32,
    /// The assistant's voice.
    pub voice: f32,
    /// The assistant's voice split into low, middle and high frequencies.
    pub bands: [f32; 3],
}

impl OrbLevels {
    /// Forces every level into 0.0..=1.0; a NaN becomes silence.
    pub fn clamped(self) -> Self {
        let clamp = |level: f32| {
            if level.is_nan() {
                0.0
            } else {
                level.clamp(0.0, 1.0)
            }
        };
        OrbLevels {
            mic: clamp(self.mic),
            voice: clamp(self.voice),
            bands: self.bands.map(clamp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_going_on_is_idle() {
        assert_eq!(Activity::default().orb_state(), OrbState::Idle);
    }

    #[test]
    fn the_most_urgent_activity_wins() {
        // Each row: the flags that are set, and the state that must show.
        let everything = Activity {
            muted: true,
            listening: true,
            thinking: true,
            speaking: true,
            acting: true,
            confirm: true,
            error: true,
        };
        assert_eq!(everything.orb_state(), OrbState::Error);
        let no_error = Activity {
            error: false,
            ..everything
        };
        assert_eq!(no_error.orb_state(), OrbState::Confirm);
        let no_confirm = Activity {
            confirm: false,
            ..no_error
        };
        assert_eq!(no_confirm.orb_state(), OrbState::Acting);
        let no_acting = Activity {
            acting: false,
            ..no_confirm
        };
        assert_eq!(no_acting.orb_state(), OrbState::Speaking);
        let no_speaking = Activity {
            speaking: false,
            ..no_acting
        };
        assert_eq!(no_speaking.orb_state(), OrbState::Thinking);
        let no_thinking = Activity {
            thinking: false,
            ..no_speaking
        };
        assert_eq!(no_thinking.orb_state(), OrbState::Listening);
        let no_listening = Activity {
            listening: false,
            ..no_thinking
        };
        assert_eq!(no_listening.orb_state(), OrbState::Muted);
    }

    #[test]
    fn a_muted_microphone_does_not_hide_a_conversation_started_by_hand() {
        let activity = Activity {
            muted: true,
            listening: true,
            ..Activity::default()
        };
        assert_eq!(activity.orb_state(), OrbState::Listening);
    }

    #[test]
    fn levels_are_clamped() {
        let levels = OrbLevels {
            mic: 1.7,
            voice: -0.2,
            bands: [f32::NAN, 0.5, f32::INFINITY],
        }
        .clamped();
        assert_eq!(levels.mic, 1.0);
        assert_eq!(levels.voice, 0.0);
        assert_eq!(levels.bands, [0.0, 0.5, 1.0]);
    }

    #[test]
    fn names_round_trip_through_from_str() {
        for state in OrbState::ALL {
            assert_eq!(state.as_str().parse::<OrbState>().unwrap(), state);
        }
    }

    #[test]
    fn serde_uses_the_same_names_as_as_str() {
        for state in OrbState::ALL {
            let json = serde_json::to_string(&state).unwrap();
            assert_eq!(json, format!("\"{}\"", state.as_str()));
            assert_eq!(serde_json::from_str::<OrbState>(&json).unwrap(), state);
        }
    }

    #[test]
    fn unknown_name_is_rejected() {
        assert!("sleeping".parse::<OrbState>().is_err());
    }
}
