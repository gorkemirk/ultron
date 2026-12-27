import { ORB_STATES, type OrbLevels, type OrbState } from '../../src/lib/ipc/orb';
import { ORB_FLOOR_Y, ORB_REACH_X } from '../../src/lib/orb/box';
import { ORB_CENTER_Y } from '../../src/lib/orb/layout';
import type { Pace } from '../../src/lib/orb/pacing';
import { QUALITY_LEVELS } from '../../src/lib/orb/quality';
import { createOrbRenderer, type OrbFrameReport } from '../../src/lib/orb/renderer';
import { BACKDROPS, isBackdrop, paintBackdrop, type Backdrop } from './backdrops';
import { fakeSpeech } from './voices';

/**
 * The live orb with controls: the real renderer on a canvas the size of the stage, over a
 * backdrop of your choice, with the numbers that stand in for a GPU measurement.
 *
 *   ?state=speaking  bg=busy  speech=1  hover=1  reduced=1  paused=1  guides=1
 *   ?auto=cost       runs through every state and writes frames per second as JSON into
 *                    <pre id="report"> (read it with --dump-dom)
 */

const STAGE_WIDTH = 960;
const STAGE_HEIGHT = 360;
/** Diameter of the native hit window around the orb's centre, CSS px. */
const HIT_DIAMETER = 72;

// The page's own timers go through these, so that the counters below see only the renderer's.
const pageTimeout = window.setTimeout.bind(window);
const pageInterval = window.setInterval.bind(window);

interface Pending {
  frames: Set<number>;
  timers: Set<number>;
}

/**
 * Counts animation frames and timeouts that are requested and not yet run or cancelled. The
 * lab itself uses neither (it keeps the originals above), so what is counted is the renderer:
 * this is how "paused holds nothing pending" is checked from outside the renderer.
 */
function countPending(): Pending {
  const pending: Pending = { frames: new Set(), timers: new Set() };

  const request = window.requestAnimationFrame.bind(window);
  const cancel = window.cancelAnimationFrame.bind(window);
  window.requestAnimationFrame = (callback) => {
    const id = request((time) => {
      pending.frames.delete(id);
      callback(time);
    });
    pending.frames.add(id);
    return id;
  };
  window.cancelAnimationFrame = (id) => {
    pending.frames.delete(id);
    cancel(id);
  };

  const clear = window.clearTimeout.bind(window);
  const timeout = (handler: TimerHandler, delay?: number, ...rest: unknown[]): number => {
    const id = pageTimeout(() => {
      pending.timers.delete(id);
      if (typeof handler === 'function') (handler as (...args: unknown[]) => void)(...rest);
    }, delay);
    pending.timers.add(id);
    return id;
  };
  window.setTimeout = timeout as typeof window.setTimeout;
  window.clearTimeout = ((id?: number) => {
    if (id !== undefined) pending.timers.delete(id);
    clear(id);
  }) as typeof window.clearTimeout;

  return pending;
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  style: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.style.cssText = style;
  if (text !== undefined) node.textContent = text;
  return node;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => pageTimeout(resolve, ms));
}

export function mountBench(root: HTMLElement, query: URLSearchParams): void {
  const pending = countPending();

  document.documentElement.style.background = '#000';
  root.style.cssText = 'position:fixed;inset:0;font:12px/1.4 ui-monospace,Consolas,monospace';

  // The desktop.
  const desktop = element('canvas', 'position:absolute;inset:0;width:100%;height:100%');
  let backdrop: Backdrop = 'busy';
  const asked = query.get('bg');
  if (asked && isBackdrop(asked)) backdrop = asked;
  const paintDesktop = () => {
    desktop.width = window.innerWidth;
    desktop.height = window.innerHeight;
    const ctx = desktop.getContext('2d');
    if (ctx) paintBackdrop(ctx, backdrop, desktop.width, desktop.height);
  };
  paintDesktop();
  window.addEventListener('resize', paintDesktop);

  // The stage window: a transparent band at the top centre, as wide as the real one.
  const stage = element(
    'div',
    `position:absolute;top:0;left:50%;width:${STAGE_WIDTH}px;height:${STAGE_HEIGHT}px;margin-left:${-STAGE_WIDTH / 2}px`,
  );
  const canvas = element('canvas', 'position:absolute;inset:0;width:100%;height:100%;display:block');
  const guides = element('canvas', 'position:absolute;inset:0;width:100%;height:100%;display:none');
  guides.width = STAGE_WIDTH;
  guides.height = STAGE_HEIGHT;
  stage.append(canvas, guides);
  root.append(desktop, stage);

  const drawGuides = () => {
    const ctx = guides.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, STAGE_WIDTH, STAGE_HEIGHT);
    ctx.lineWidth = 1;
    ctx.setLineDash([4, 4]);
    ctx.strokeStyle = '#ff00aa';
    ctx.strokeRect(0.5, 0.5, STAGE_WIDTH - 1, STAGE_HEIGHT - 1);
    ctx.strokeRect(STAGE_WIDTH / 2 - ORB_REACH_X + 0.5, 0.5, ORB_REACH_X * 2 - 1, ORB_FLOOR_Y - 1);
    ctx.beginPath();
    ctx.arc(STAGE_WIDTH / 2, ORB_CENTER_Y, HIT_DIAMETER / 2, 0, Math.PI * 2);
    ctx.stroke();
  };
  drawGuides();

  // Readouts.
  let frames: number[] = [];
  let frameCount = 0;
  let lastReport: OrbFrameReport | null = null;
  let pace: Pace = 'off';
  let colours = '';

  let failure = '';
  let renderer: ReturnType<typeof createOrbRenderer> | null = null;
  try {
    renderer = createOrbRenderer(canvas, {
      reducedMotion: query.get('reduced') === '1',
      probe: {
        onFrame(report) {
          frames.push(report.time);
          frameCount += 1;
          lastReport = report;
        },
        onPace(next) {
          pace = next;
        },
        onPalette(palette) {
          colours =
            palette.fallbacks.length === 0
              ? 'all from the tokens'
              : `built-in fallback for: ${palette.fallbacks.join(' ')}`;
        },
      },
    });
  } catch (error) {
    failure = String(error);
  }

  // Controls.
  const panel = element(
    'div',
    'position:absolute;left:0;right:0;bottom:0;padding:10px 14px;display:flex;flex-wrap:wrap;gap:8px 18px;align-items:center;background:rgb(11 13 20 / 0.92);color:#e9edf6;border-top:1px solid rgb(255 255 255 / 0.16)',
  );
  root.append(panel);

  let state: OrbState = ORB_STATES.find((name) => name === query.get('state')) ?? 'idle';
  const stateButtons = new Map<OrbState, HTMLButtonElement>();
  const showState = () => {
    for (const [name, button] of stateButtons) {
      button.style.background = name === state ? '#4fd8ff' : '#1d2231';
      button.style.color = name === state ? '#07080d' : '#e9edf6';
    }
  };
  const setState = (next: OrbState) => {
    state = next;
    renderer?.setState(next);
    showState();
  };
  const states = element('div', 'display:flex;gap:4px');
  for (const name of ORB_STATES) {
    const button = element(
      'button',
      'font:inherit;padding:4px 8px;border:1px solid rgb(255 255 255 / 0.16);border-radius:4px;cursor:pointer',
      name,
    );
    button.addEventListener('click', () => setState(name));
    stateButtons.set(name, button);
    states.append(button);
  }
  panel.append(states);

  const sliders = new Map<string, HTMLInputElement>();
  for (const name of ['mic', 'voice', 'low', 'middle', 'high']) {
    const label = element('label', 'display:flex;gap:6px;align-items:center', name);
    const input = element('input', 'width:90px');
    input.type = 'range';
    input.min = '0';
    input.max = '1';
    input.step = '0.01';
    input.value = query.get(name) ?? '0';
    label.append(input);
    sliders.set(name, input);
    panel.append(label);
  }
  const slider = (name: string) => Number(sliders.get(name)?.value ?? 0);

  const toggles = new Map<string, HTMLInputElement>();
  const toggle = (name: string, change: (on: boolean) => void) => {
    const label = element('label', 'display:flex;gap:5px;align-items:center;cursor:pointer');
    const input = element('input', '');
    input.type = 'checkbox';
    input.checked = query.get(name) === '1';
    input.addEventListener('change', () => change(input.checked));
    label.append(input, name);
    toggles.set(name, input);
    panel.append(label);
    if (input.checked) change(true);
  };
  toggle('speech', () => {});
  toggle('hover', (on) => renderer?.setHover(on));
  toggle('reduced', (on) => renderer?.setReducedMotion(on));
  toggle('paused', (on) => renderer?.setPaused(on));
  toggle('guides', (on) => {
    guides.style.display = on ? 'block' : 'none';
  });

  const backdrops = element(
    'select',
    'font:inherit;background:#1d2231;color:#e9edf6;border:1px solid rgb(255 255 255 / 0.16)',
  );
  for (const name of BACKDROPS) {
    const option = element('option', '', name);
    option.value = name;
    option.selected = name === backdrop;
    backdrops.append(option);
  }
  backdrops.addEventListener('change', () => {
    if (isBackdrop(backdrops.value)) backdrop = backdrops.value;
    paintDesktop();
  });
  panel.append(backdrops);

  const readout = element('pre', 'margin:0;flex-basis:100%;white-space:pre-wrap;color:#a3abc0');
  readout.id = 'readout';
  panel.append(readout);
  const report = element('pre', 'margin:0;flex-basis:100%;white-space:pre-wrap;color:#3df0b0');
  report.id = 'report';
  panel.append(report);

  // The mouse over the hit circle is the hover the native hit window would report.
  stage.addEventListener('mousemove', (event) => {
    if (toggles.get('hover')?.checked) return;
    const bounds = stage.getBoundingClientRect();
    const dx = event.clientX - bounds.left - STAGE_WIDTH / 2;
    const dy = event.clientY - bounds.top - ORB_CENTER_Y;
    renderer?.setHover(Math.hypot(dx, dy) <= HIT_DIAMETER / 2);
  });
  stage.addEventListener('mouseleave', () => {
    if (!toggles.get('hover')?.checked) renderer?.setHover(false);
  });

  // Sound, sent the way the app sends it: about 30 times a second while there is any.
  const levels = (): OrbLevels | null => {
    if (toggles.get('speech')?.checked) return fakeSpeech(performance.now() / 1000);
    const manual: OrbLevels = {
      mic: slider('mic'),
      voice: slider('voice'),
      bands: [slider('low'), slider('middle'), slider('high')],
    };
    const any = manual.mic + manual.voice + manual.bands[0] + manual.bands[1] + manual.bands[2] > 0;
    return any ? manual : null;
  };
  pageInterval(() => {
    const now = levels();
    if (now) renderer?.setLevels(now);
  }, 33);

  const showReadout = () => {
    const now = performance.now();
    frames = frames.filter((time) => now - time <= 1000);
    const seen = lastReport as OrbFrameReport | null;
    const quality = seen ? QUALITY_LEVELS[seen.qualityLevel] : undefined;
    readout.textContent = failure
      ? `NO ORB: ${failure}`
      : [
          `frames in the last second: ${frames.length}   pace: ${pace}   pending: ${pending.frames.size} animation frame(s), ${pending.timers.size} timer(s)`,
          seen
            ? `shaded: ${seen.shadedPixels} device px a frame (canvas ${seen.bufferWidth}x${seen.bufferHeight} = ${seen.bufferWidth * seen.bufferHeight})   ${seen.pixelRatio.toFixed(2)} device px per CSS px   quality level ${seen.qualityLevel}${quality ? ` (cap ${quality.pixelRatioCap}x, detail ${quality.detail})` : ''}`
            : 'no frame drawn yet',
          `colours: ${colours}`,
        ].join('\n');
  };
  pageInterval(showReadout, 250);
  showReadout();
  setState(state);

  if (query.get('auto') === 'cost' && renderer) {
    const orb = renderer;
    void (async () => {
      const rows: Array<Record<string, unknown>> = [];
      const measure = async (label: string, setup: () => void) => {
        setup();
        await sleep(1500);
        const before = frameCount;
        const started = performance.now();
        await sleep(2000);
        const seconds = (performance.now() - started) / 1000;
        rows.push({
          case: label,
          framesPerSecond: Math.round(((frameCount - before) / seconds) * 10) / 10,
          pace,
          pendingFrames: pending.frames.size,
          pendingTimers: pending.timers.size,
          shadedPixels: lastReport?.shadedPixels ?? 0,
        });
      };
      const speech = toggles.get('speech');
      for (const name of ORB_STATES) await measure(name, () => setState(name));
      await measure('speaking with sound', () => {
        setState('speaking');
        if (speech) speech.checked = true;
      });
      await measure('idle, sound still arriving', () => setState('idle'));
      await measure('idle after the sound stopped', () => {
        if (speech) speech.checked = false;
      });
      await measure('idle with reduced motion', () => orb.setReducedMotion(true));
      await measure('thinking with reduced motion', () => setState('thinking'));
      await measure('idle, hovering', () => {
        orb.setReducedMotion(false);
        setState('idle');
        orb.setHover(true);
      });
      await measure('idle, paused', () => {
        orb.setHover(false);
        orb.setPaused(true);
      });
      await measure('thinking, paused', () => setState('thinking'));
      await measure('thinking, resumed', () => orb.setPaused(false));
      await measure('disposed', () => orb.dispose());
      report.textContent = JSON.stringify(rows, null, 1);
      document.title = 'cost ready';
    })();
  }
}
