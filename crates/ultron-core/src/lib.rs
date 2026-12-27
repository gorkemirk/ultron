//! Shared types with no platform or network dependencies.

pub mod app;
pub mod chat;
pub mod geom;
pub mod hotkey;
pub mod models;
pub mod orb;
pub mod paths;
pub mod settings;
pub mod text;

pub use geom::Rect;
pub use hotkey::Chord;
pub use orb::{Activity, OrbLevels, OrbState};
pub use settings::Settings;
