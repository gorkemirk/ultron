import type { OrbLevels, OrbState } from '../ipc/orb';
import { createBlend, mix, snapBlend, STATE_INDEX, stepBlend, type StateBlend } from './blend';
import { LOOKS } from './looks';
import type { Activity } from './pacing';
import { mixColor, type OrbPalette } from './palette';
import { advance, approach, clamp, follow, rest, shapeLevel } from './smoothing';

/**
 * The orb as numbers: what it is blending towards, how loud the room is, where every moving
 * part is in its cycle. `stepOrbModel` moves it forward in time and `writeOrbFrame` turns it
 * into the values the shader draws. No canvas, no clock, no browser: the renderer feeds it real
 * time, the lab and the tests feed it whatever time they like.
 */

const TAU = Math.PI * 2;

/** The shader's noise repeats after this many cells, so a drift can wrap there without a seam. */
export const NOISE_PERIOD = 256;
/** Ticks on the dial of the acting state. */
export const TICK_COUNT = 24;

// Sound. Attack and release are the time constants of the envelope followers, in seconds.
const ATTACK = 0.02;
const RELEASE = 0.22;
/** With reduced motion the orb follows sound slowly enough that nothing flashes. */
const CALM_ATTACK = 0.18;
const CALM_RELEASE = 0.6;
/** Levels older than this are silence: the events stop when the sound does (src/lib/ipc/orb.ts). */
export const LEVELS_EXPIRE_SECONDS = 0.25;
const SILENT = 0.003;

const HOVER_TAU = 0.075;
const CALM_TAU = 0.2;
const ARRIVED = 0.002;

/** The jolt at the start of an error: how long it lasts, how far and how fast it shakes. */
export const JOLT_SECONDS = 0.28;
const JOLT_HZ = 13;
const JOLT_PX = 4.5;

// Speeds of the moving parts, per second, lively and with reduced motion.
const BREATH_HZ = 0.2;
const PULSE_HZ = 0.45;
const PULSE_HZ_CALM = 0.25;
const ORBIT = 2.5;
const ORBIT_CALM = 0.45;
const TICKS_A_SECOND = 9;
const TICKS_A_SECOND_CALM = 1.2;
const PINGS_A_SECOND = 0.45;
const PINGS_A_SECOND_CALM = 0.22;
const WAVE = [0.9, -1.3, 2.1] as const;
const WAVE_GAIN = [2.2, -3.0, 4.2] as const;
const RIPPLE = 1.4;
const RIPPLE_GAIN = 5.5;

/** The states in which sound shows. */
const SHOWS_SOUND: Record<OrbState, boolean> = {
  idle: false,
  muted: false,
  listening: true,
  thinking: false,
  speaking: true,
  acting: false,
  confirm: false,
  error: false,
};

export interface OrbModel {
  /** The state the orb is blending towards. */
  state: OrbState;
  hovering: boolean;
  reducedMotion: boolean;

  blend: StateBlend;
  /** 0..1, follows `hovering`. */
  hover: number;
  /** 0..1, follows `reducedMotion`: how much of the motion is taken away. */
  calm: number;

  /** The levels as last reported, shaped, and how long ago that was. */
  heardMic: number;
  heardVoice: number;
  readonly heardBands: Float32Array;
  heardAge: number;
  /** The envelopes the picture follows. */
  mic: number;
  voice: number;
  readonly bands: Float32Array;

  // Phases. Every speed change goes through one of these, so nothing can jump.
  breath: number;
  pulse: number;
  readonly drift: Float32Array;
  churn: number;
  turn: number;
  orbit: number;
  readonly wave: Float32Array;
  ripple: number;
  tick: number;
  ping: number;

  /** Seconds since the last error began, capped at `JOLT_SECONDS`. */
  joltAge: number;
}

export function createOrbModel(state: OrbState = 'idle', reducedMotion = false): OrbModel {
  return {
    state,
    hovering: false,
    reducedMotion,
    blend: createBlend(state),
    hover: 0,
    calm: reducedMotion ? 1 : 0,
    heardMic: 0,
    heardVoice: 0,
    heardBands: new Float32Array(3),
    heardAge: LEVELS_EXPIRE_SECONDS,
    mic: 0,
    voice: 0,
    bands: new Float32Array(3),
    breath: 0,
    pulse: 0,
    drift: new Float32Array(2),
    churn: 0,
    // Idle's edge light starts low on the right, opposite the reflection on the upper left.
    turn: 0.9,
    orbit: 0,
    wave: new Float32Array([0, 2.1, 4.2]),
    ripple: 0,
    tick: 0,
    ping: 0,
    joltAge: JOLT_SECONDS,
  };
}

/**
 * Gives the orb a new state to blend towards. While nobody can see the orb (`visible` false:
 * it is paused, or has not been drawn yet) the change is immediate, and an error does not jolt.
 */
export function setOrbState(model: OrbModel, state: OrbState, visible: boolean): void {
  if (!visible) {
    model.state = state;
    snapBlend(model.blend, state);
    model.joltAge = JOLT_SECONDS;
    return;
  }
  if (state === model.state) return;
  model.state = state;
  if (state === 'error') model.joltAge = 0;
}

export function setOrbLevels(model: OrbModel, levels: OrbLevels): void {
  model.heardMic = shapeLevel(levels.mic);
  model.heardVoice = shapeLevel(levels.voice);
  for (let band = 0; band < 3; band += 1) {
    model.heardBands[band] = shapeLevel(levels.bands[band] ?? 0);
  }
  model.heardAge = 0;
}

/** Forgets the sound: for a pause, after which whatever was sounding is over. */
export function silenceOrb(model: OrbModel): void {
  model.heardMic = 0;
  model.heardVoice = 0;
  model.heardBands.fill(0);
  model.heardAge = LEVELS_EXPIRE_SECONDS;
  model.mic = 0;
  model.voice = 0;
  model.bands.fill(0);
}

function lerp(from: number, to: number, amount: number): number {
  return from + (to - from) * amount;
}

function smoothstep(low: number, high: number, value: number): number {
  const t = clamp((value - low) / (high - low), 0, 1);
  return t * t * (3 - 2 * t);
}

function weight(model: OrbModel, state: OrbState): number {
  return model.blend.weights[STATE_INDEX[state]] ?? 0;
}

/** Moves the orb `dt` seconds forward. */
export function stepOrbModel(model: OrbModel, dt: number): void {
  if (!(dt > 0)) return;

  stepBlend(model.blend, model.state, dt);
  const weights = model.blend.weights;

  const hoverTarget = model.hovering ? 1 : 0;
  model.hover = rest(approach(model.hover, hoverTarget, dt, HOVER_TAU), hoverTarget, ARRIVED);
  const calmTarget = model.reducedMotion ? 1 : 0;
  model.calm = rest(approach(model.calm, calmTarget, dt, CALM_TAU), calmTarget, ARRIVED);
  const calm = model.calm;

  // Sound.
  model.heardAge = Math.min(model.heardAge + dt, LEVELS_EXPIRE_SECONDS);
  const heard = model.heardAge < LEVELS_EXPIRE_SECONDS;
  const attack = lerp(ATTACK, CALM_ATTACK, calm);
  const release = lerp(RELEASE, CALM_RELEASE, calm);
  const track = (envelope: number, level: number) =>
    rest(follow(envelope, heard ? level : 0, dt, attack, release), 0, SILENT);
  model.mic = track(model.mic, model.heardMic);
  model.voice = track(model.voice, model.heardVoice);
  for (let band = 0; band < 3; band += 1) {
    model.bands[band] = track(model.bands[band] ?? 0, model.heardBands[band] ?? 0);
  }
  // Where sound does not show, start the next conversation from silence, not from an echo.
  if (model.blend.settled && !SHOWS_SOUND[model.state]) {
    model.mic = 0;
    model.voice = 0;
    model.bands.fill(0);
  }

  // Motion. Sound changes the speed, never the position.
  const listen = weight(model, 'listening');
  const speak = weight(model, 'speaking');
  const stir = 1 + speak * 3 * model.voice + listen * 1.2 * model.mic;
  const drift = mix(weights, LOOKS.drift) * stir * (1 - 0.6 * calm);
  model.drift[0] = advance(model.drift[0] ?? 0, dt * drift, NOISE_PERIOD);
  model.drift[1] = advance(model.drift[1] ?? 0, dt * drift * 0.618, NOISE_PERIOD);
  model.churn = advance(model.churn, dt * mix(weights, LOOKS.churn) * stir * (1 - 0.7 * calm), TAU);
  model.turn = advance(model.turn, dt * mix(weights, LOOKS.turn) * (1 - 0.75 * calm), TAU);

  model.breath = advance(model.breath, dt * TAU * BREATH_HZ, TAU);
  model.pulse = advance(model.pulse, dt * TAU * lerp(PULSE_HZ, PULSE_HZ_CALM, calm), TAU);
  model.orbit = advance(model.orbit, dt * lerp(ORBIT, ORBIT_CALM, calm), TAU);
  for (let band = 0; band < 3; band += 1) {
    const speed = (WAVE[band] ?? 0) + (WAVE_GAIN[band] ?? 0) * (model.bands[band] ?? 0);
    model.wave[band] = advance(model.wave[band] ?? 0, dt * speed * (1 - 0.8 * calm), TAU);
  }
  const ripple = (RIPPLE + RIPPLE_GAIN * model.mic) * (1 - 0.8 * calm);
  model.ripple = advance(model.ripple, dt * ripple, TAU);
  const ticks = lerp(TICKS_A_SECOND, TICKS_A_SECOND_CALM, calm);
  model.tick = advance(model.tick, dt * ticks, TICK_COUNT);
  model.ping = advance(model.ping, dt * lerp(PINGS_A_SECOND, PINGS_A_SECOND_CALM, calm), 1);

  model.joltAge = Math.min(model.joltAge + dt, JOLT_SECONDS);
}

/** What the picture is doing, for the frame-rate decision. */
export function orbActivity(model: OrbModel): Activity {
  if (!model.blend.settled) return 'live';
  if (model.hover !== (model.hovering ? 1 : 0)) return 'live';
  if (model.calm !== (model.reducedMotion ? 1 : 0)) return 'live';
  switch (model.state) {
    case 'idle':
      return 'slow';
    case 'muted':
      return 'still';
    case 'error':
      return model.joltAge < JOLT_SECONDS ? 'live' : 'still';
    default:
      return 'live';
  }
}

/** Everything the shader needs for one frame. Field `x` feeds uniform `uX`. */
export interface OrbFrame {
  readonly tint: Float32Array;
  readonly companion: Float32Array;

  radius: number;
  shell: number;
  hollow: number;
  plasma: number;
  core: number;
  rim: number;
  rimFocus: number;
  halo: number;
  haloLength: number;
  wash: number;
  gloss: number;

  /** How much of each state's own figure shows, 0..1. */
  muted: number;
  listen: number;
  think: number;
  speak: number;
  act: number;
  confirm: number;
  error: number;

  mic: number;
  voice: number;
  readonly bands: Float32Array;

  readonly drift: Float32Array;
  churn: number;
  turn: number;
  orbit: number;
  readonly wave: Float32Array;
  ripple: number;
  tick: number;
  ping: number;
  calm: number;

  /** Sideways offset of the whole orb in CSS px: the error jolt. Not a uniform; moves the centre. */
  shakeX: number;
}

export function createOrbFrame(): OrbFrame {
  return {
    tint: new Float32Array(3),
    companion: new Float32Array(3),
    radius: 0,
    shell: 0,
    hollow: 0,
    plasma: 0,
    core: 0,
    rim: 0,
    rimFocus: 0,
    halo: 0,
    haloLength: 1,
    wash: 0,
    gloss: 0,
    muted: 0,
    listen: 0,
    think: 0,
    speak: 0,
    act: 0,
    confirm: 0,
    error: 0,
    mic: 0,
    voice: 0,
    bands: new Float32Array(3),
    drift: new Float32Array(2),
    churn: 0,
    turn: 0,
    orbit: 0,
    wave: new Float32Array(3),
    ripple: 0,
    tick: 0,
    ping: 0,
    calm: 0,
    shakeX: 0,
  };
}

/** How strong the error jolt is `age` seconds after it began: up in 40 ms, gone by `JOLT_SECONDS`. */
export function joltStrength(age: number): number {
  if (!(age >= 0) || age >= JOLT_SECONDS) return 0;
  const fall = 1 - age / JOLT_SECONDS;
  return smoothstep(0, 0.04, age) * fall * fall;
}

/** Writes the picture of this moment into `frame`. */
export function writeOrbFrame(model: OrbModel, palette: OrbPalette, frame: OrbFrame): void {
  const weights = model.blend.weights;
  const idle = weight(model, 'idle');
  const listen = weight(model, 'listening');
  const think = weight(model, 'thinking');
  const speak = weight(model, 'speaking');
  const confirm = weight(model, 'confirm');
  const error = weight(model, 'error');

  const calm = model.calm;
  const lively = 1 - calm;
  const { mic, voice, hover } = model;

  const breath = Math.sin(model.breath);
  const pulse = Math.sin(model.pulse);
  // The confirm beacon beats each time a ring leaves it: twice a `ping` cycle. With reduced
  // motion it only swells and fades.
  const sinceRing = (model.ping * 2) % 1;
  const beat = lerp((1 - sinceRing) * (1 - sinceRing), 0.5 + 0.5 * Math.sin(TAU * model.ping), calm);
  // The jolt is the one thing that is meant to be abrupt, and reduced motion removes it whole.
  const jolt = joltStrength(model.joltAge) * lively;

  mixColor(weights, palette.tint, frame.tint);
  mixColor(weights, palette.companion, frame.companion);
  if (jolt > 0) {
    // The jolt is over before the blend to the error look is: it brings its own red.
    const red = STATE_INDEX.error * 3;
    const pull = 0.85 * jolt;
    for (let channel = 0; channel < 3; channel += 1) {
      const target = palette.tint[red + channel] ?? 0;
      frame.tint[channel] = lerp(frame.tint[channel] ?? 0, target, pull);
      frame.companion[channel] = lerp(frame.companion[channel] ?? 0, target, pull);
    }
  }

  frame.radius =
    mix(weights, LOOKS.radius) +
    idle * 0.8 * breath +
    think * 0.4 * pulse +
    listen * 1.6 * mic +
    speak * 5 * voice +
    1.3 * hover;
  frame.shell = mix(weights, LOOKS.shell);
  frame.hollow = mix(weights, LOOKS.hollow);
  frame.plasma =
    mix(weights, LOOKS.plasma) + idle * 0.1 * breath + think * 0.14 * pulse + speak * 0.25 * voice;
  frame.core =
    mix(weights, LOOKS.core) +
    idle * 0.03 * breath +
    speak * 0.55 * voice +
    confirm * 0.3 * beat +
    0.4 * jolt;
  frame.rim =
    mix(weights, LOOKS.rim) +
    idle * 0.08 * breath +
    listen * 0.15 * mic +
    speak * 0.2 * voice +
    0.25 * hover +
    0.7 * jolt;
  frame.rimFocus = mix(weights, LOOKS.rimFocus);
  frame.halo =
    mix(weights, LOOKS.halo) +
    idle * 0.06 * breath +
    think * 0.07 * pulse +
    listen * 0.3 * mic +
    speak * 0.45 * voice +
    confirm * 0.12 * beat +
    0.08 * hover +
    0.5 * jolt;
  frame.haloLength = mix(weights, LOOKS.haloLength) + listen * 4 * mic + speak * 9 * voice;
  frame.wash =
    mix(weights, LOOKS.wash) +
    idle * 0.03 * breath +
    think * 0.05 * pulse +
    listen * 0.35 * mic +
    speak * 0.5 * voice +
    confirm * 0.1 * beat +
    0.3 * jolt;
  frame.gloss = mix(weights, LOOKS.gloss) + 0.35 * hover;

  frame.muted = weight(model, 'muted');
  frame.listen = listen;
  frame.think = think;
  frame.speak = speak;
  frame.act = weight(model, 'acting');
  frame.confirm = confirm;
  frame.error = error;

  frame.mic = mic;
  frame.voice = voice;
  for (let band = 0; band < 3; band += 1) {
    // A voice without band levels still moves all three lobes; a silent one keeps a trace of
    // them, so the speaking orb is never a plain circle. Reduced motion leaves only the trace.
    const loud = Math.max(model.bands[band] ?? 0, 0.55 * voice) + 0.1;
    frame.bands[band] = lerp(loud, 0.12, calm);
  }

  frame.drift.set(model.drift);
  frame.churn = model.churn;
  frame.turn = model.turn;
  frame.orbit = model.orbit;
  frame.wave.set(model.wave);
  frame.ripple = model.ripple;
  // The lit tick rests on a mark, then snaps to the next: a mechanism, not a glide. Reduced
  // motion lets it glide.
  const mark = Math.floor(model.tick);
  const snapped = mark + smoothstep(0, 0.35, model.tick - mark);
  frame.tick = lerp(snapped, model.tick, calm);
  frame.ping = model.ping;
  frame.calm = calm;

  frame.shakeX = JOLT_PX * jolt * Math.sin(TAU * JOLT_HZ * model.joltAge);
}
