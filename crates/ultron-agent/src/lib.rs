//! The rules an autonomous turn runs under, outside the model: what needs the user's word, how
//! long a turn may go on, and what of a long conversation is still worth sending.

mod history;
mod limits;
mod safety;

pub use history::prune_images;
pub use limits::{LoopGuard, MAX_STEPS, Pace, Repeat};
pub use safety::{ConfirmationBroker, Verdict, verdict};
