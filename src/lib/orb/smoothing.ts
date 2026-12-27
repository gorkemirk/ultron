/**
 * Smoothing that depends on elapsed time, never on the number of frames: the orb has to move
 * the same way at 12, 60 and 144 frames a second.
 */

export function clamp(value: number, low: number, high: number): number {
  return value < low ? low : value > high ? high : value;
}

/** Moves `current` towards `target`. After `tau` seconds 63% of the distance is covered. */
export function approach(current: number, target: number, dt: number, tau: number): number {
  if (!(dt > 0)) return current;
  if (!(tau > 0)) return target;
  return target + (current - target) * Math.exp(-dt / tau);
}

/**
 * Envelope follower for a sound level: quick to rise (`attack`), slow to fall (`release`), both
 * time constants in seconds.
 */
export function follow(
  envelope: number,
  input: number,
  dt: number,
  attack: number,
  release: number,
): number {
  return approach(envelope, input, dt, input > envelope ? attack : release);
}

/** Lets a value that has all but arrived rest exactly on its target, so that "settled" is testable. */
export function rest(value: number, target: number, epsilon: number): number {
  return Math.abs(value - target) < epsilon ? target : value;
}

/** Below this a level counts as room noise and shows as silence. */
export const LEVEL_GATE = 0.02;

/** How strongly quiet levels are lifted. Normal speech sits far below 1; the orb should still move. */
const LEVEL_KNEE = 1.6;

/**
 * Turns a raw level into what the orb shows: anything that is not a number is silence, the
 * range is 0..1, room noise is gated out and quiet sound is lifted (soft-knee compression).
 * Monotonic, 0 stays 0 and 1 stays 1.
 */
export function shapeLevel(raw: number): number {
  if (Number.isNaN(raw)) return 0;
  const level = clamp(raw, 0, 1);
  if (level <= LEVEL_GATE) return 0;
  const open = (level - LEVEL_GATE) / (1 - LEVEL_GATE);
  return ((1 + LEVEL_KNEE) * open) / (1 + LEVEL_KNEE * open);
}

export interface Spring {
  value: number;
  velocity: number;
}

/**
 * A critically damped spring, solved exactly for the step: it starts and stops without a jerk,
 * never oscillates, can be given a new target in mid-flight without a jump in speed, and gives
 * the same curve whatever the step size. `omega` is the stiffness in rad/s; the spring covers
 * 95% of a step change after 4.74 / omega seconds.
 */
export function stepSpring(spring: Spring, target: number, dt: number, omega: number): void {
  if (!(dt > 0)) return;
  const offset = spring.value - target;
  const pull = spring.velocity + omega * offset;
  const decay = Math.exp(-omega * dt);
  spring.value = target + (offset + pull * dt) * decay;
  spring.velocity = (spring.velocity - omega * pull * dt) * decay;
}

/** Adds to a phase and keeps it inside 0..period, so it never loses precision however long it runs. */
export function advance(phase: number, amount: number, period: number): number {
  const next = (phase + amount) % period;
  return next < 0 ? next + period : next;
}
