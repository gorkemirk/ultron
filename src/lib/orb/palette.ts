import type { OrbState } from '../ipc/orb';
import { STATE_COUNT, STATE_ORDER } from './blend';

/**
 * The orb's colours. Each state has one colour, the `--color-orb-*` token of src/app.css.
 * Everything else the shader paints with is derived from it here.
 */

/** Red, green and blue, each 0..1, in sRGB as CSS writes it. */
export type Rgb = readonly [number, number, number];

/** The tokens' values, for a document that does not carry them. Keep in step with src/app.css. */
export const ORB_COLOR_FALLBACKS: Record<OrbState, string> = {
  idle: '#4aa8ff',
  muted: '#7d8698',
  listening: '#3ee0ff',
  thinking: '#9b8cff',
  speaking: '#9eeaff',
  acting: '#3df0b0',
  confirm: '#ffb84d',
  error: '#ff5a6a',
};

/** The custom property that holds a state's colour. */
export function orbColorToken(state: OrbState): string {
  return `--color-orb-${state}`;
}

/**
 * How far each state's second colour is turned from its token, in degrees of hue. One flat
 * colour looks like a sticker; a neighbouring hue in the depths makes it look lit. Warm states
 * turn towards red, because amber turned the other way goes a sickly green.
 */
const COMPANION_TURN: Record<OrbState, number> = {
  idle: 34,
  muted: 0,
  listening: 30,
  thinking: 40,
  speaking: 34,
  acting: 30,
  confirm: -18,
  error: -16,
};

function channel(text: string): number | null {
  const percent = text.endsWith('%');
  const value = Number(percent ? text.slice(0, -1) : text);
  if (text === '' || !Number.isFinite(value)) return null;
  return Math.min(Math.max(percent ? value / 100 : value / 255, 0), 1);
}

/**
 * Reads the colour notations a design token is written in: `#rgb`, `#rrggbb` (with or without
 * alpha digits) and `rgb()` / `rgba()` with commas or spaces. Alpha is ignored: the shader
 * decides how transparent things are. Anything else gives `null`.
 */
export function parseCssColor(text: string): Rgb | null {
  const value = text.trim().toLowerCase();

  const hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(value)?.[1];
  if (hex) {
    const short = hex.length <= 4;
    const read = (index: number) => {
      const digits = short ? hex.charAt(index).repeat(2) : hex.slice(index * 2, index * 2 + 2);
      return Number.parseInt(digits, 16) / 255;
    };
    return [read(0), read(1), read(2)];
  }

  const body = /^rgba?\(([^()]*)\)$/.exec(value)?.[1];
  if (body) {
    const parts = body.split(/[\s,/]+/).filter((part) => part !== '');
    if (parts.length < 3) return null;
    const red = channel(parts[0] ?? '');
    const green = channel(parts[1] ?? '');
    const blue = channel(parts[2] ?? '');
    if (red === null || green === null || blue === null) return null;
    return [red, green, blue];
  }

  return null;
}

/** Turns the hue by `degrees`, keeping HSL saturation and lightness. */
export function turnHue(color: Rgb, degrees: number): Rgb {
  const [red, green, blue] = color;
  const high = Math.max(red, green, blue);
  const low = Math.min(red, green, blue);
  const chroma = high - low;
  if (chroma === 0 || degrees === 0) return color;

  let hue: number;
  if (high === red) hue = ((green - blue) / chroma) % 6;
  else if (high === green) hue = (blue - red) / chroma + 2;
  else hue = (red - green) / chroma + 4;
  hue = (((hue * 60 + degrees) % 360) + 360) % 360;

  // Rebuild with the same lightness and chroma (so the same HSL saturation) at the new hue.
  const sector = hue / 60;
  const second = chroma * (1 - Math.abs((sector % 2) - 1));
  let rebuilt: [number, number, number];
  if (sector < 1) rebuilt = [chroma, second, 0];
  else if (sector < 2) rebuilt = [second, chroma, 0];
  else if (sector < 3) rebuilt = [0, chroma, second];
  else if (sector < 4) rebuilt = [0, second, chroma];
  else if (sector < 5) rebuilt = [second, 0, chroma];
  else rebuilt = [chroma, 0, second];
  return [rebuilt[0] + low, rebuilt[1] + low, rebuilt[2] + low];
}

export interface OrbPalette {
  /** The token colour of each state, three numbers per state in weight order. */
  readonly tint: Float32Array;
  /** The companion hue of each state, same layout. */
  readonly companion: Float32Array;
  /** Which states took their colour from the built-in fallback, for diagnostics. */
  readonly fallbacks: readonly OrbState[];
}

/**
 * Builds the palette. `lookup` returns the text of a state's token, or nothing when the
 * document does not have it; `resolve`, when given, gets a second chance at notations
 * `parseCssColor` does not read (the renderer passes one that asks the browser).
 */
export function buildPalette(
  lookup: (state: OrbState) => string | null | undefined,
  resolve?: (text: string) => Rgb | null,
): OrbPalette {
  const tint = new Float32Array(STATE_COUNT * 3);
  const companion = new Float32Array(STATE_COUNT * 3);
  const fallbacks: OrbState[] = [];

  STATE_ORDER.forEach((state, index) => {
    const text = lookup(state)?.trim() ?? '';
    let color = text === '' ? null : (parseCssColor(text) ?? resolve?.(text) ?? null);
    if (!color) {
      fallbacks.push(state);
      // The fallbacks are hex literals in this file; the last resort is for the type checker.
      color = parseCssColor(ORB_COLOR_FALLBACKS[state]) ?? [1, 1, 1];
    }
    tint.set(color, index * 3);
    companion.set(turnHue(color, COMPANION_TURN[state]), index * 3);
  });

  return { tint, companion, fallbacks };
}

/** The palette of the built-in fallback colours. */
export function fallbackPalette(): OrbPalette {
  return buildPalette(() => null);
}

/** The weighted mean colour of a palette row (`tint` or `companion`), written into `out`. */
export function mixColor(weights: Float32Array, colors: Float32Array, out: Float32Array): void {
  let red = 0;
  let green = 0;
  let blue = 0;
  for (let index = 0; index < STATE_COUNT; index += 1) {
    const weight = weights[index] ?? 0;
    red += weight * (colors[index * 3] ?? 0);
    green += weight * (colors[index * 3 + 1] ?? 0);
    blue += weight * (colors[index * 3 + 2] ?? 0);
  }
  out[0] = red;
  out[1] = green;
  out[2] = blue;
}
