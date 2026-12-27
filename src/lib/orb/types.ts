import type { OrbLevels, OrbState } from '../ipc/orb';

/**
 * What the stage needs from the orb, whatever draws it. The stage owns the canvas element and
 * its size; the renderer owns everything inside it.
 */
export interface OrbRenderer {
  /** Blends towards another state; never jumps. */
  setState(state: OrbState): void;
  /** The mouse is over the orb's core. */
  setHover(hovering: boolean): void;
  /** Audio levels, each 0..1. Call at any rate: the renderer does its own smoothing. */
  setLevels(levels: OrbLevels): void;
  /** Calm animation: no fast motion, no flashes. */
  setReducedMotion(reduced: boolean): void;
  /**
   * Stops drawing and the animation loop (the overlay is hidden), or starts them again.
   * While paused the renderer must not hold a pending animation frame or a timer.
   */
  setPaused(paused: boolean): void;
  /** Releases the WebGL resources and every listener. The renderer is unusable afterwards. */
  dispose(): void;
}

export interface OrbRendererOptions {
  reducedMotion?: boolean;
}
