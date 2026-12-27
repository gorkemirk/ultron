import type { OrbLevels } from '../../src/lib/ipc/orb';

const TAU = Math.PI * 2;

function smoothstep(low: number, high: number, value: number): number {
  const t = Math.min(Math.max((value - low) / (high - low), 0), 1);
  return t * t * (3 - 2 * t);
}

/**
 * Levels that move like speech: bursts of syllables a few times a second, grouped in phrases
 * with pauses between them. A function of time alone, so a lab run can be repeated.
 */
export function fakeSpeech(seconds: number): OrbLevels {
  const t = seconds;
  const phrase = smoothstep(-0.25, 0.15, Math.sin(TAU * 0.31 * t + 0.6 * Math.sin(TAU * 0.07 * t)));
  const syllable = 0.5 + 0.5 * Math.sin(TAU * 4.3 * t + 1.3 * Math.sin(TAU * 0.9 * t));
  const stress = 0.6 + 0.4 * Math.sin(TAU * 0.53 * t + 1);
  const loud = phrase * (0.18 + 0.7 * syllable * stress);

  const low = loud * (0.7 + 0.3 * Math.sin(TAU * 1.1 * t));
  const middle = loud * (0.5 + 0.5 * Math.sin(TAU * 2.7 * t + 1));
  const hiss = Math.max(0, Math.sin(TAU * 6.1 * t + 2));
  const high = loud * (0.25 + 0.75 * hiss * hiss);

  return { mic: loud, voice: loud, bands: [low, middle, high] };
}
