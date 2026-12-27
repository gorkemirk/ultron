import { call, on, type Unlisten } from './core';

/** Mirrors `OrbState` in crates/ultron-core/src/orb.rs. */
export const ORB_STATES = [
  'idle',
  'muted',
  'listening',
  'thinking',
  'speaking',
  'acting',
  'confirm',
  'error',
] as const;

export type OrbState = (typeof ORB_STATES)[number];

/**
 * Audio levels that move the orb, each from 0 (silence) to 1 (loud).
 * Mirrors `OrbLevels` in crates/ultron-core/src/orb.rs.
 */
export interface OrbLevels {
  /** The user's voice. */
  mic: number;
  /** The assistant's voice. */
  voice: number;
  /** The assistant's voice split into low, middle and high frequencies. */
  bands: [number, number, number];
}

export const SILENCE: OrbLevels = { mic: 0, voice: 0, bands: [0, 0, 0] };

/** Command `orb_state`: the state the main process wants drawn right now. Any window. */
export function currentOrbState(): Promise<OrbState> {
  return call<OrbState>('orb_state');
}

/** Event `orb:state`, sent to the stage and to the panel on every change. */
export function onOrbState(handler: (state: OrbState) => void): Promise<Unlisten> {
  return on<OrbState>('orb:state', handler);
}

/** Event `orb:hover`, sent to the stage: `true` while the mouse is over the orb's core. */
export function onOrbHover(handler: (hovering: boolean) => void): Promise<Unlisten> {
  return on<boolean>('orb:hover', handler);
}

/**
 * Event `orb:levels`, sent to the stage about 30 times a second while there is sound to show
 * (a conversation, or a preview from the settings window). When the events stop, the levels
 * are to be treated as silence after 250 ms.
 */
export function onOrbLevels(handler: (levels: OrbLevels) => void): Promise<Unlisten> {
  return on<OrbLevels>('orb:levels', handler);
}

/**
 * Command `orb_preview`: shows `state` on the real orb for a few seconds, with made-up sound
 * levels and a sample caption where the state has them, then returns to what is really going
 * on. `null` ends the preview at once. Settings window only.
 */
export function previewOrb(state: OrbState | null): Promise<void> {
  return call<void>('orb_preview', { state });
}
