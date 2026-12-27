import { ORB_STATES, type OrbLevels, type OrbState } from '../../src/lib/ipc/orb';
import { orbBox } from '../../src/lib/orb/box';
import {
  createOrbFrame,
  createOrbModel,
  setOrbLevels,
  setOrbState,
  stepOrbModel,
  type OrbModel,
} from '../../src/lib/orb/model';
import { writeOrbFrame } from '../../src/lib/orb/model';
import { createOrbPainter, type OrbPainter } from '../../src/lib/orb/painter';
import { buildPalette, orbColorToken, type OrbPalette } from '../../src/lib/orb/palette';
import { isBackdrop, paintBackdrop, type Backdrop } from './backdrops';

/**
 * Contact sheets: the orb at chosen moments, each drawn by the real shader and laid over a
 * backdrop the way the desktop compositor would lay it. Everything is computed from the query
 * string, so the same address always gives the same picture.
 *
 *   ?sheet=states   one row per state, a few moments each, over each backdrop
 *   ?sheet=levels   listening and speaking from silence to loud
 *   ?sheet=blend    the frames between two states
 *   ?sheet=motion   one state, many moments close together
 *
 * Options: states=idle,muted  bgs=white,black,blue,busy  t=0.6,1.8,3.1  tile=300x130  zoom=2
 * dpr=2  grey=1  reduced=1  hover=1  detail=0  step=0.05  from=idle  to=listening
 */

/** The simulation advances in steps of this size, whatever the moment asked for. */
const STEP = 1 / 120;

interface Shot {
  label: string;
  /** Brings a fresh model to the moment to draw. */
  stage(model: OrbModel): void;
}

interface Row {
  label: string;
  shots: Shot[];
}

interface SheetOptions {
  backdrops: Backdrop[];
  tileWidth: number;
  tileHeight: number;
  zoom: number;
  pixelRatio: number;
  grey: boolean;
  reduced: boolean;
  hover: boolean;
  detail: number;
}

function run(model: OrbModel, seconds: number, levels?: OrbLevels): void {
  for (let elapsed = 0; elapsed < seconds - 1e-9; elapsed += STEP) {
    // Levels expire when they stop coming, as they do in the app.
    if (levels) setOrbLevels(model, levels);
    stepOrbModel(model, Math.min(STEP, seconds - elapsed));
  }
}

function numbers(text: string | null, fallback: number[]): number[] {
  if (!text) return fallback;
  const parsed = text
    .split(',')
    .map(Number)
    .filter((value) => Number.isFinite(value));
  return parsed.length > 0 ? parsed : fallback;
}

function states(text: string | null): OrbState[] {
  if (!text) return [...ORB_STATES];
  const wanted = text.split(',');
  return ORB_STATES.filter((state) => wanted.includes(state));
}

function oneState(text: string | null, fallback: OrbState): OrbState {
  return ORB_STATES.find((state) => state === text) ?? fallback;
}

function level(amount: number): OrbLevels {
  return { mic: amount, voice: amount, bands: [amount, amount * 0.7, amount * 0.45] };
}

/** A state that has been showing for `seconds`, with sound where the state shows sound. */
function settled(state: OrbState, seconds: number, levels?: OrbLevels): Shot {
  return {
    label: `${seconds.toFixed(2)} s`,
    stage(model) {
      setOrbState(model, state, false);
      run(model, seconds, levels);
    },
  };
}

/** `seconds` into the change from one state to another. */
function changing(from: OrbState, to: OrbState, seconds: number): Shot {
  return {
    label: `+${Math.round(seconds * 1000)} ms`,
    stage(model) {
      setOrbState(model, from, false);
      run(model, 2, from === 'speaking' || from === 'listening' ? level(0.5) : undefined);
      setOrbState(model, to, true);
      run(model, seconds, to === 'speaking' || to === 'listening' ? level(0.5) : undefined);
    },
  };
}

function rowsFor(query: URLSearchParams): Row[] {
  const kind = query.get('sheet');
  const picked = states(query.get('states'));

  if (kind === 'levels') {
    const amounts = numbers(query.get('levels'), [0, 0.12, 0.3, 0.6, 1]);
    const moment = numbers(query.get('t'), [2.4])[0] ?? 2.4;
    const rows: Row[] = [];
    for (const state of ['listening', 'speaking'] as const) {
      if (!picked.includes(state)) continue;
      rows.push({
        label: state,
        shots: amounts.map((amount) => ({
          ...settled(state, moment, level(amount)),
          label: `level ${amount}`,
        })),
      });
    }
    if (picked.includes('speaking')) {
      const single: Array<[string, [number, number, number]]> = [
        ['low band', [1, 0, 0]],
        ['middle band', [0, 1, 0]],
        ['high band', [0, 0, 1]],
        ['all bands', [1, 1, 1]],
        ['voice, no bands', [0, 0, 0]],
      ];
      rows.push({
        label: 'speaking, bands',
        shots: single.map(([label, bands]) => ({
          ...settled('speaking', moment, { mic: 0, voice: 0.6, bands }),
          label,
        })),
      });
    }
    return rows;
  }

  if (kind === 'blend') {
    const moments = numbers(query.get('t'), [0, 0.05, 0.1, 0.15, 0.22, 0.3, 0.45]);
    const from = query.get('from');
    const to = query.get('to');
    const pairs: Array<[OrbState, OrbState]> =
      from && to
        ? [[oneState(from, 'idle'), oneState(to, 'listening')]]
        : [
            ['idle', 'listening'],
            ['listening', 'thinking'],
            ['thinking', 'speaking'],
            ['speaking', 'idle'],
            ['idle', 'acting'],
            ['acting', 'confirm'],
            ['confirm', 'error'],
            ['error', 'idle'],
            ['idle', 'muted'],
          ];
    return pairs.map(([a, b]) => ({
      label: `${a} → ${b}`,
      shots: moments.map((moment) => changing(a, b, moment)),
    }));
  }

  if (kind === 'motion') {
    const start = numbers(query.get('t'), [1])[0] ?? 1;
    const step = numbers(query.get('step'), [1 / 12])[0] ?? 1 / 12;
    const count = Math.round(numbers(query.get('count'), [8])[0] ?? 8);
    const amount = numbers(query.get('level'), [0.5])[0] ?? 0.5;
    return picked.map((state) => ({
      label: state,
      shots: Array.from({ length: count }, (_, index) =>
        settled(state, start + index * step, level(amount)),
      ),
    }));
  }

  // states
  const moments = numbers(query.get('t'), [0.6, 1.85, 3.1]);
  const amount = numbers(query.get('level'), [0.45])[0] ?? 0.45;
  return picked.map((state) => ({
    label: state,
    shots:
      state === 'error'
        ? // The error look is a jolt and then stillness: show both.
          [0.06, 0.16, 1.5].slice(0, moments.length).map((moment) => changing('idle', 'error', moment))
        : moments.map((moment) => settled(state, moment, level(amount))),
  }));
}

function optionsFor(query: URLSearchParams): SheetOptions {
  const backdrops = (query.get('bgs') ?? 'white,black,blue,busy').split(',').filter(isBackdrop);
  const tile = /^(\d+)x(\d+)$/.exec(query.get('tile') ?? '');
  return {
    backdrops: backdrops.length > 0 ? backdrops : ['white', 'black'],
    tileWidth: tile ? Number(tile[1]) : 300,
    tileHeight: tile ? Number(tile[2]) : 130,
    zoom: numbers(query.get('zoom'), [1])[0] ?? 1,
    pixelRatio: numbers(query.get('dpr'), [1])[0] ?? 1,
    grey: query.get('grey') === '1',
    reduced: query.get('reduced') === '1',
    hover: query.get('hover') === '1',
    detail: query.get('detail') === '0' ? 0 : 1,
  };
}

function readPalette(): OrbPalette {
  const style = getComputedStyle(document.documentElement);
  return buildPalette((state) => style.getPropertyValue(orbColorToken(state)));
}

/** Builds the sheet into `root`. */
export function mountSheet(root: HTMLElement, query: URLSearchParams): void {
  const options = optionsFor(query);
  const rows = rowsFor(query);
  const { tileWidth, tileHeight, zoom, pixelRatio } = options;

  // The page scrolls and is as large as the sheet; app.css fixes both for the app's windows.
  document.documentElement.style.cssText = 'height:auto;overflow:auto;background:#3a3d46';
  document.body.style.cssText = 'height:auto;overflow:visible;user-select:text';
  root.style.cssText = `display:inline-block;padding:10px;font:11px/1.3 ui-monospace,Consolas,monospace;color:#e9edf6;${options.grey ? 'filter:grayscale(1);' : ''}`;

  // One WebGL canvas draws every tile. It is the size of the orb's corner of the stage.
  const source = document.createElement('canvas');
  source.width = Math.round(tileWidth * pixelRatio);
  source.height = Math.round(tileHeight * pixelRatio);
  const gl = source.getContext('webgl2', {
    alpha: true,
    premultipliedAlpha: true,
    antialias: false,
    depth: false,
    stencil: false,
  });
  let painter: OrbPainter | null = null;
  let failure = '';
  try {
    if (!gl) throw new Error('WebGL2 is not available');
    painter = createOrbPainter(gl);
  } catch (error) {
    failure = String(error);
  }
  const palette = readPalette();
  const box = orbBox(
    { width: tileWidth, height: tileHeight },
    { width: source.width, height: source.height },
  );
  const frame = createOrbFrame();

  const note = document.createElement('p');
  note.id = 'sheet-note';
  note.style.cssText = 'margin:0 0 8px';
  note.textContent = failure
    ? `NOT RENDERED: ${failure}`
    : `sheet=${query.get('sheet')} tile=${tileWidth}x${tileHeight} css px, drawn at ${pixelRatio}x, shown at ${zoom}x; ` +
      `shaded ${box.width}x${box.height} = ${box.width * box.height} device px` +
      `${options.reduced ? '; reduced motion' : ''}${options.hover ? '; hover' : ''}${options.detail === 0 ? '; detail 0' : ''}` +
      `${palette.fallbacks.length > 0 ? `; colours from fallbacks: ${palette.fallbacks.join(' ')}` : '; colours from the tokens'}`;
  root.append(note);
  if (!painter || !gl) return;

  const table = document.createElement('div');
  table.style.cssText = 'display:grid;gap:4px 6px;align-items:center';
  table.style.gridTemplateColumns = `max-content repeat(${(rows[0]?.shots.length ?? 1) * options.backdrops.length}, max-content)`;
  root.append(table);

  for (const row of rows) {
    const name = document.createElement('div');
    name.textContent = row.label;
    table.append(name);

    for (const backdrop of options.backdrops) {
      for (const shot of row.shots) {
        const model = createOrbModel('idle', options.reduced);
        model.hovering = options.hover;
        if (options.hover) model.hover = 1;
        shot.stage(model);
        writeOrbFrame(model, palette, frame);
        painter.draw(frame, box, options.detail);

        const tile = document.createElement('canvas');
        tile.width = Math.round(tileWidth * zoom);
        tile.height = Math.round(tileHeight * zoom);
        tile.style.cssText = 'display:block';
        const ctx = tile.getContext('2d');
        if (!ctx) continue;
        ctx.save();
        ctx.scale(zoom, zoom);
        paintBackdrop(ctx, backdrop, tileWidth, tileHeight);
        ctx.restore();
        // Straight after drawing, in the same task: the WebGL canvas still holds the frame,
        // and drawImage lays it over the backdrop with its alpha, as the desktop would.
        ctx.imageSmoothingEnabled = zoom / pixelRatio < 1.5;
        ctx.drawImage(source, 0, 0, tile.width, tile.height);

        const cell = document.createElement('figure');
        cell.style.cssText = 'margin:0';
        const caption = document.createElement('figcaption');
        caption.textContent = `${shot.label} · ${backdrop}`;
        caption.style.cssText = 'color:#a3abc0';
        cell.append(tile, caption);
        table.append(cell);
      }
    }
  }

  const error = gl.getError();
  if (error !== gl.NO_ERROR) note.textContent += `; WebGL error 0x${error.toString(16)}`;
  document.title = 'sheet ready';
}
