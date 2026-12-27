import type { OrbState } from '../ipc/orb';
import { stepSpring, type Spring } from './smoothing';

/**
 * The blend between states: one weight per state, the weights always add up to 1. A state
 * change does not switch anything; it only moves the target, and the weights follow on
 * springs, so the picture never pops and a change in the middle of a change is as smooth as
 * any other.
 */

/** The position of each state's weight. `Record` makes a state added to the contract a compile error here. */
export const STATE_INDEX: Record<OrbState, number> = {
  idle: 0,
  muted: 1,
  listening: 2,
  thinking: 3,
  speaking: 4,
  acting: 5,
  confirm: 6,
  error: 7,
};

/** The states in weight order. */
export const STATE_ORDER: readonly OrbState[] = (Object.keys(STATE_INDEX) as OrbState[]).sort(
  (a, b) => STATE_INDEX[a] - STATE_INDEX[b],
);

export const STATE_COUNT = STATE_ORDER.length;

/** Spring stiffness of the blend in rad/s: 90% after 240 ms, 95% after 300 ms, 99% after 415 ms. */
export const BLEND_OMEGA = 16;

/** How close a weight has to be to its target, and how slow, to count as arrived. */
const WEIGHT_EPSILON = 0.002;
const SPEED_EPSILON = 0.02;

export interface StateBlend {
  /** One spring per state, in `STATE_INDEX` order. */
  readonly springs: readonly Spring[];
  /** The weights as the shader may use them: each 0..1, adding up to 1. */
  readonly weights: Float32Array;
  settled: boolean;
}

export function createBlend(state: OrbState): StateBlend {
  const springs: Spring[] = [];
  for (let i = 0; i < STATE_COUNT; i += 1) springs.push({ value: 0, velocity: 0 });
  const blend: StateBlend = { springs, weights: new Float32Array(STATE_COUNT), settled: true };
  snapBlend(blend, state);
  return blend;
}

/** Shows `state` at once. Only for moments when nobody can see the jump. */
export function snapBlend(blend: StateBlend, state: OrbState): void {
  const target = STATE_INDEX[state];
  blend.springs.forEach((spring, index) => {
    spring.value = index === target ? 1 : 0;
    spring.velocity = 0;
    blend.weights[index] = spring.value;
  });
  blend.settled = true;
}

/** Moves the weights towards `state` for `dt` seconds. */
export function stepBlend(blend: StateBlend, state: OrbState, dt: number): void {
  const target = STATE_INDEX[state];
  let arrived = true;
  blend.springs.forEach((spring, index) => {
    const goal = index === target ? 1 : 0;
    stepSpring(spring, goal, dt, BLEND_OMEGA);
    if (
      Math.abs(spring.value - goal) > WEIGHT_EPSILON ||
      Math.abs(spring.velocity) > SPEED_EPSILON
    ) {
      arrived = false;
    }
  });
  if (arrived) {
    snapBlend(blend, state);
    return;
  }
  blend.settled = false;

  // A spring that was sent back in mid-flight can pass its target by a hair. The shader wants
  // honest weights, so cut what is below zero and share out the rest.
  let sum = 0;
  blend.springs.forEach((spring, index) => {
    const weight = Math.max(spring.value, 0);
    blend.weights[index] = weight;
    sum += weight;
  });
  // The springs are linear and share one stiffness, so their sum stays 1 and `sum` cannot
  // come near zero; the guard is for a NaN that slipped in from outside.
  if (!(sum > 0)) {
    snapBlend(blend, state);
    return;
  }
  for (let index = 0; index < STATE_COUNT; index += 1) {
    blend.weights[index] = (blend.weights[index] ?? 0) / sum;
  }
}

/** The weighted mean of one number per state. */
export function mix(weights: Float32Array, perState: readonly number[]): number {
  let total = 0;
  for (let index = 0; index < STATE_COUNT; index += 1) {
    total += (weights[index] ?? 0) * (perState[index] ?? 0);
  }
  return total;
}

/** Lays a per-state table out in weight order. */
export function inStateOrder<T>(table: Record<OrbState, T>): T[] {
  return STATE_ORDER.map((state) => table[state]);
}
