import type { OrbState } from '../ipc/orb';
import { inStateOrder } from './blend';

/**
 * The art direction: what each state looks like at rest, as numbers the shader understands.
 * Between two states every number is the weighted mean of the two, so nothing can pop.
 *
 * These carry the shape of a state. Its motion (what orbits, what follows the voice) is in
 * model.ts, and what is drawn with the numbers is in shader.ts.
 */
export interface Look {
  /** Radius of the body in CSS px. */
  radius: number;
  /** How opaque the dark glass of the body is, 0..1. */
  shell: number;
  /** How much of that opacity the middle of the body gives up, 0..1: an open eye, a ring. */
  hollow: number;
  /** Brightness of the drifting light inside the body. */
  plasma: number;
  /** Brightness of the glow at the very centre. */
  core: number;
  /** Brightness of the edge of the body. */
  rim: number;
  /** 0: the edge is lit all the way round. 1: its light gathers on one side, as in a glass bead. */
  rimFocus: number;
  /** Brightness of the glow around the body. */
  halo: number;
  /** How far that glow reaches, CSS px. */
  haloLength: number;
  /** Brightness of the light the orb throws on the top edge of the screen. */
  wash: number;
  /** Strength of the small reflection on the upper left of the body. */
  gloss: number;
  /** How fast the light inside drifts, noise cells a second. */
  drift: number;
  /** How fast it churns in place, rad/s. */
  churn: number;
  /** How fast the lit side of the edge goes round, rad/s. */
  turn: number;
}

export const LOOK: Record<OrbState, Look> = {
  // A glass bead with a slow light in it. Quiet: this is on screen all day.
  idle: {
    radius: 27,
    shell: 0.9,
    hollow: 0.08,
    plasma: 0.6,
    core: 0.1,
    rim: 0.85,
    rimFocus: 0.7,
    halo: 0.24,
    haloLength: 14,
    wash: 0.09,
    gloss: 1,
    drift: 0.035,
    churn: 0.22,
    turn: 0.1,
  },
  // Switched off: no light inside, no glow, nothing moves. A grey ring, struck through.
  muted: {
    radius: 25,
    shell: 0.84,
    hollow: 0.12,
    plasma: 0,
    core: 0,
    rim: 0.52,
    rimFocus: 0,
    halo: 0,
    haloLength: 8,
    wash: 0,
    gloss: 0.5,
    drift: 0,
    churn: 0,
    turn: 0,
  },
  // An open eye: the middle clears, the light moves into a ring that the voice fills.
  listening: {
    radius: 28.5,
    shell: 0.8,
    hollow: 0.6,
    plasma: 0.05,
    core: 0,
    rim: 0.95,
    rimFocus: 0,
    halo: 0.32,
    haloLength: 16,
    wash: 0.2,
    gloss: 0.6,
    drift: 0.06,
    churn: 0.4,
    turn: 0.25,
  },
  // Turned inward: the glow sinks, streaks of light circle inside.
  thinking: {
    radius: 27,
    shell: 0.9,
    hollow: 0,
    plasma: 0.3,
    core: 0.06,
    rim: 0.9,
    rimFocus: 0,
    halo: 0.24,
    haloLength: 15,
    wash: 0.13,
    gloss: 0.8,
    drift: 0.12,
    churn: 0.8,
    turn: 0.5,
  },
  // Lit from inside and never round for long: the liveliest.
  speaking: {
    radius: 28,
    shell: 0.88,
    hollow: 0,
    plasma: 0.62,
    core: 0.3,
    rim: 0.9,
    rimFocus: 0.2,
    halo: 0.36,
    haloLength: 18,
    wash: 0.24,
    gloss: 0.7,
    drift: 0.09,
    churn: 0.55,
    turn: 0.3,
  },
  // An instrument: small, sharp, evenly lit, inside a dial of ticks.
  acting: {
    radius: 21.5,
    shell: 0.9,
    hollow: 0.1,
    plasma: 0.1,
    core: 0,
    rim: 1,
    rimFocus: 0,
    halo: 0.2,
    haloLength: 8,
    wash: 0.18,
    gloss: 0.45,
    drift: 0.03,
    churn: 0.15,
    turn: 0.18,
  },
  // A beacon: a full, warm centre that sends rings outward.
  confirm: {
    radius: 24,
    shell: 0.86,
    hollow: 0,
    plasma: 0.2,
    core: 0.62,
    rim: 0.8,
    rimFocus: 0,
    halo: 0.3,
    haloLength: 13,
    wash: 0.2,
    gloss: 0.5,
    drift: 0.04,
    churn: 0.25,
    turn: 0,
  },
  // Spent: a dim ring with an ember in it. Nothing moves once the jolt is over.
  error: {
    radius: 25,
    shell: 0.7,
    hollow: 0.35,
    plasma: 0,
    core: 0.16,
    rim: 0.6,
    rimFocus: 0,
    halo: 0.1,
    haloLength: 8,
    wash: 0.03,
    gloss: 0.4,
    drift: 0,
    churn: 0,
    turn: 0,
  },
};

/** One list per number, in weight order, ready for `mix`. */
export type LookTable = { readonly [Key in keyof Look]: readonly number[] };

function column(key: keyof Look): number[] {
  return inStateOrder(LOOK).map((look) => look[key]);
}

export const LOOKS: LookTable = {
  radius: column('radius'),
  shell: column('shell'),
  hollow: column('hollow'),
  plasma: column('plasma'),
  core: column('core'),
  rim: column('rim'),
  rimFocus: column('rimFocus'),
  halo: column('halo'),
  haloLength: column('haloLength'),
  wash: column('wash'),
  gloss: column('gloss'),
  drift: column('drift'),
  churn: column('churn'),
  turn: column('turn'),
};
