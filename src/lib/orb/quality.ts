/**
 * Adaptive quality. Nobody can measure the GPU from inside a page, but the time between two
 * animation frames tells when the machine cannot keep up. Then the orb gets cheaper: first
 * fewer pixels, then less noise.
 */

export interface QualityLevel {
  /** The most device pixels per CSS pixel the canvas may have. */
  pixelRatioCap: number;
  /** 1: the full shader (three noise evaluations a pixel). 0: one evaluation. */
  detail: number;
}

/** Best first. Cost falls with the square of the pixel ratio, so that goes before the detail. */
export const QUALITY_LEVELS: readonly QualityLevel[] = [
  { pixelRatioCap: 2, detail: 1 },
  { pixelRatioCap: 1.5, detail: 1 },
  { pixelRatioCap: 1, detail: 1 },
  { pixelRatioCap: 1, detail: 0 },
];

/** A frame that took longer than this is slow. */
export const SLOW_FRAME_LIMIT_MS = 20;
/** This many slow frames in a row step the quality down. */
export const SLOW_FRAME_RUN = 30;
/** A gap this long is a stall (the window was dragged, the machine slept), not a slow frame. */
const STALL_MS = 250;
/** Frames have to get at least this much shorter before the orb's own cost is to blame. */
const WORTHWHILE = 0.85;

export interface Quality {
  /** Index into `QUALITY_LEVELS`. */
  level: number;
  /** Slow frames in a row so far, and their total time. */
  run: number;
  runMs: number;
  /** Mean frame time of the run that caused the first step down. */
  baselineMs: number;
  /** True once there is nothing left to learn: no more steps until `resetQuality`. */
  decided: boolean;
}

export function createQuality(): Quality {
  return { level: 0, run: 0, runMs: 0, baselineMs: 0, decided: false };
}

/** Back to full quality and an open mind: after a pause, or when the context was restored. */
export function resetQuality(quality: Quality): void {
  quality.level = 0;
  quality.run = 0;
  quality.runMs = 0;
  quality.baselineMs = 0;
  quality.decided = false;
}

/**
 * Takes the time between two consecutive frames that were drawn at the display's rate, and
 * returns true when the level changed.
 *
 * Thirty slow frames in a row step the quality down one level. If the frames are just as slow
 * at the lowest level as they were at the highest, the orb was never the reason (a 30 Hz
 * display, another program loading the GPU): full quality comes back and the measuring stops,
 * instead of leaving the orb blurred for nothing.
 */
export function observeFrame(quality: Quality, frameMs: number): boolean {
  if (quality.decided || !(frameMs > 0) || frameMs > STALL_MS) return false;
  if (frameMs <= SLOW_FRAME_LIMIT_MS) {
    quality.run = 0;
    quality.runMs = 0;
    return false;
  }
  quality.run += 1;
  quality.runMs += frameMs;
  if (quality.run < SLOW_FRAME_RUN) return false;

  const meanMs = quality.runMs / quality.run;
  quality.run = 0;
  quality.runMs = 0;
  if (quality.level === 0) quality.baselineMs = meanMs;

  const last = QUALITY_LEVELS.length - 1;
  if (quality.level < last) {
    quality.level += 1;
    return true;
  }
  quality.decided = true;
  if (meanMs > quality.baselineMs * WORTHWHILE) {
    quality.level = 0;
    return true;
  }
  return false;
}

export function qualityLevel(quality: Quality): QualityLevel {
  // The index is kept inside the table by `observeFrame`; the fallback is for the type checker.
  return QUALITY_LEVELS[quality.level] ?? { pixelRatioCap: 1, detail: 0 };
}
