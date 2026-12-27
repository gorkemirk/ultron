/**
 * How often the orb is drawn. The orb is on screen all day and nearly always idle, so the rule
 * is: draw only when the picture changes, and never faster than the change needs.
 */

/**
 * What the picture is doing right now:
 * - `still`: drawing it again would give the same pixels (muted, or an error that has settled);
 * - `slow`: only slow breathing moves (idle);
 * - `live`: a blend, a hover change, sound, or a state with motion of its own.
 */
export type Activity = 'still' | 'slow' | 'live';

/**
 * What the renderer keeps pending:
 * - `off`: it cannot or must not draw. No animation frame, no timer;
 * - `rest`: the picture on screen is right and will stay right. No animation frame, no timer;
 * - `once`: one frame, then decide again;
 * - `slow`: a frame every `SLOW_FRAME_MS`, woken by a timer;
 * - `display`: every frame the display shows.
 */
export type Pace = 'off' | 'rest' | 'once' | 'slow' | 'display';

export interface PaceInputs {
  /** `setPaused(true)`: the overlay is hidden. */
  paused: boolean;
  /** The document is hidden, or the canvas has scrolled out of sight. */
  hidden: boolean;
  /** The WebGL context is lost; there is nothing to draw with until it is restored. */
  contextLost: boolean;
  /** The canvas has no area. */
  empty: boolean;
  /** The picture on screen is out of date for a reason other than time: first frame, resize. */
  dirty: boolean;
  activity: Activity;
}

/**
 * Delay of the timer between two slow frames. The frame itself waits for the display's next
 * refresh, so at 60 Hz the breathing orb gets 12 to 14 frames a second.
 */
export const SLOW_FRAME_MS = 68;

export function decidePace(inputs: PaceInputs): Pace {
  if (inputs.paused || inputs.hidden || inputs.contextLost || inputs.empty) return 'off';
  if (inputs.activity === 'live') return 'display';
  if (inputs.dirty) return 'once';
  return inputs.activity === 'slow' ? 'slow' : 'rest';
}

/** The longest step the animation takes in one frame, in seconds; a longer gap was a stall. */
export const MAX_STEP_SECONDS = 0.25;

/**
 * Seconds of animation between two frames. A first frame, a clock that ran backwards and
 * anything that is not a number advance nothing; a stall advances `MAX_STEP_SECONDS`.
 */
export function stepSeconds(previousMs: number | null, nowMs: number): number {
  if (previousMs === null) return 0;
  const seconds = (nowMs - previousMs) / 1000;
  if (!(seconds > 0)) return 0;
  return Math.min(seconds, MAX_STEP_SECONDS);
}
