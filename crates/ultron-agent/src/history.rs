//! Keeping a long screen task affordable.

use ultron_core::chat::MessageRole;
use ultron_providers::BrainMessage;

/// Pictures a request may carry before old ones are dropped, and how many stay then. The gap
/// keeps the beginning of the conversation unchanged for several steps, so that the provider's
/// prompt cache goes on working.
const MOST: usize = 9;
const KEEP: usize = 3;

/// Drops the oldest screenshots once there are many; their text (window, elements) stays.
/// Not for models that check that the conversation they replay was not edited.
pub fn prune_images(messages: &mut [BrainMessage]) {
    let shots = |m: &BrainMessage| m.role == MessageRole::Tool && !m.images.is_empty();
    let count = messages.iter().filter(|m| shots(m)).count();
    if count <= MOST {
        return;
    }
    for message in messages.iter_mut().filter(|m| shots(m)).take(count - KEEP) {
        message.images.clear();
        message.text.push_str("\n(This older picture was dropped.)");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ultron_providers::{ImageAttachment, ToolCall};

    #[test]
    fn old_pictures_go_in_batches() {
        let call = ToolCall {
            id: "1".into(),
            name: "take_screenshot".into(),
            arguments: serde_json::json!({}),
        };
        let image = ImageAttachment {
            mime_type: "image/jpeg".into(),
            base64_data: "A".into(),
        };
        let shot = || BrainMessage::tool_result(&call, "ekran", Some(image.clone()), false);
        let mut messages: Vec<BrainMessage> = (0..MOST).map(|_| shot()).collect();
        prune_images(&mut messages);
        assert!(messages.iter().all(|m| m.images.len() == 1));
        messages.push(shot());
        prune_images(&mut messages);
        let left: Vec<usize> = messages.iter().map(|m| m.images.len()).collect();
        assert_eq!(left.iter().sum::<usize>(), KEEP);
        assert_eq!(left[left.len() - KEEP..], [1, 1, 1]);
    }
}
