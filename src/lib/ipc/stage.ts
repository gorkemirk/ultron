import { call, on, type Unlisten } from './core';

/** A line of the conversation shown under the orb while people talk. */
export interface Caption {
  /** Who is speaking. */
  role: 'user' | 'assistant';
  /** Everything said in this turn so far; each event replaces the previous text. */
  text: string;
  /** False while the turn is still being spoken or recognised. */
  final: boolean;
}

/**
 * Event `stage:caption`, sent to the stage. `null` clears the caption at once. A final caption
 * stays until the next one arrives or for a few seconds, whichever comes first; the stage
 * decides how long and fades it out.
 */
export function onCaption(handler: (caption: Caption | null) => void): Promise<Unlisten> {
  return on<Caption | null>('stage:caption', handler);
}

/**
 * Event `overlay:visible`, sent to the stage: `false` when the overlay was hidden (a full-screen
 * app came to the front), `true` when it is back. The stage stops drawing while hidden.
 */
export function onOverlayVisible(handler: (visible: boolean) => void): Promise<Unlisten> {
  return on<boolean>('overlay:visible', handler);
}

/** Command `overlay_visible`: the current value, for a stage that has just loaded. */
export function isOverlayVisible(): Promise<boolean> {
  return call<boolean>('overlay_visible');
}
