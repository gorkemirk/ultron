import type { ChatMessage } from './brain';
import { call, on, type Unlisten } from './core';

/**
 * Command `panel_hide`: hides the panel. Panel window only (its close button and Esc); the
 * orb, the tray and the shortcut open and close the panel from Rust.
 */
export function hidePanel(): Promise<void> {
  return call<void>('panel_hide');
}

/**
 * Event `panel:visible`, sent to the panel and to the stage: `true` right after the panel was
 * shown, `false` right after it was hidden. The panel starts hidden.
 *
 * The panel plays its entrance and focuses its text box on `true`, and must stop every
 * animation and timer on `false`: a hidden WebView keeps running otherwise. The stage hides its
 * captions while the panel is open, because the panel shows the same text.
 */
export function onPanelVisible(handler: (visible: boolean) => void): Promise<Unlisten> {
  return on<boolean>('panel:visible', handler);
}

/** Command `panel_visible`: the current value, for a window that has just loaded. */
export function isPanelVisible(): Promise<boolean> {
  return call<boolean>('panel_visible');
}

/**
 * Command `conversation_send`: sends what the user typed to the assistant. Panel window only.
 *
 * Until an AI account is connected this rejects with the code `not_connected`; the panel then
 * shows how to connect one instead of an error.
 */
export function sendMessage(text: string): Promise<ChatMessage> {
  return call<ChatMessage>('conversation_send', { text });
}
