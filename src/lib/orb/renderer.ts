import type { OrbState } from '../ipc/orb';
import { bufferSize, orbBox, shadedPixels, type Size } from './box';
import {
  createOrbFrame,
  createOrbModel,
  orbActivity,
  setOrbLevels,
  setOrbState,
  silenceOrb,
  stepOrbModel,
  writeOrbFrame,
} from './model';
import { createOrbPainter } from './painter';
import { decidePace, SLOW_FRAME_MS, stepSeconds, type Pace } from './pacing';
import { buildPalette, orbColorToken, type OrbPalette, type Rgb } from './palette';
import { createQuality, observeFrame, qualityLevel, resetQuality } from './quality';
import type { OrbRenderer, OrbRendererOptions } from './types';

export type { OrbRenderer, OrbRendererOptions } from './types';

/*
 * The orb's renderer: the part that lives in a page. It owns the WebGL context of the canvas
 * it is given, listens to the page (size, visibility, motion preference, context loss) and
 * decides when a frame is due. Everything it decides with is in the pure modules next to this
 * file: model.ts (what the orb looks like now), pacing.ts (how often to draw), quality.ts (how
 * much detail), box.ts (which pixels). painter.ts does the drawing.
 */

/** What one drawn frame reports to a probe. */
export interface OrbFrameReport {
  /** Time of the frame, on the clock of `performance.now()`. */
  time: number;
  /** Device pixels the shader ran on. */
  shadedPixels: number;
  bufferWidth: number;
  bufferHeight: number;
  /** Device pixels per CSS pixel in use, after the cap. */
  pixelRatio: number;
  /** Index into `QUALITY_LEVELS`; 0 is the best. */
  qualityLevel: number;
}

/** For lab pages and diagnostics. The app passes none of this. */
export interface OrbRendererProbe {
  /** Called after every frame that was drawn. */
  onFrame?(report: OrbFrameReport): void;
  /** Called when the renderer changes how often it draws. */
  onPace?(pace: Pace): void;
  /** Called once with the colours in use: which states fell back to the built-in ones. */
  onPalette?(palette: OrbPalette): void;
}

export interface OrbRendererSetup extends OrbRendererOptions {
  probe?: OrbRendererProbe;
}

/** Asks the browser about a colour notation `parseCssColor` does not read. */
function askBrowser(text: string): Rgb | null {
  // Without this check an unknown notation would be painted as the canvas's default black.
  if (!CSS.supports('color', text)) return null;
  const scratch = document.createElement('canvas');
  scratch.width = 1;
  scratch.height = 1;
  const context = scratch.getContext('2d');
  if (!context) return null;
  context.fillStyle = text;
  context.fillRect(0, 0, 1, 1);
  const pixel = context.getImageData(0, 0, 1, 1).data;
  return [(pixel[0] ?? 0) / 255, (pixel[1] ?? 0) / 255, (pixel[2] ?? 0) / 255];
}

/** The `--color-orb-*` tokens of this document, read once. */
function readPalette(): OrbPalette {
  const style = getComputedStyle(document.documentElement);
  return buildPalette((state) => style.getPropertyValue(orbColorToken(state)), askBrowser);
}

/**
 * Draws the orb on `canvas`. The orb's centre is at half the canvas's width and `ORB_CENTER_Y`
 * CSS pixels from its top; the canvas may be any size and may change size.
 *
 * Throws if WebGL2 is not available or the shader does not compile: the caller shows something
 * simpler instead.
 */
export function createOrbRenderer(
  canvas: HTMLCanvasElement,
  options: OrbRendererSetup = {},
): OrbRenderer {
  const gl = canvas.getContext('webgl2', {
    alpha: true,
    premultipliedAlpha: true,
    antialias: false,
    depth: false,
    stencil: false,
    preserveDrawingBuffer: false,
    powerPreference: 'low-power',
  });
  if (!gl) throw new Error('WebGL2 is not available');
  const painter = createOrbPainter(gl);

  const probe = options.probe;
  const palette = readPalette();
  probe?.onPalette?.(palette);

  const motionPreference = window.matchMedia('(prefers-reduced-motion: reduce)');
  let reducedMotionAsked = options.reducedMotion ?? false;

  const model = createOrbModel('idle', reducedMotionAsked || motionPreference.matches);
  const frame = createOrbFrame();
  const quality = createQuality();

  let css: Size = { width: canvas.clientWidth, height: canvas.clientHeight };
  let exact: Size | null = null;
  let box = orbBox(css, { width: 0, height: 0 });

  let paused = false;
  let onScreen = true;
  let contextLost = false;
  let disposed = false;
  /** The canvas does not show the model: nothing was drawn yet, or the buffer was resized. */
  let dirty = true;
  /** False until the first frame: until then nobody has seen the orb. */
  let drawn = false;

  let frameRequest = 0;
  let slowTimer = 0;
  /** Time of the last frame on the animation clock, or `null` while that clock stands still. */
  let lastFrameMs: number | null = null;
  let pace: Pace = 'off';

  const hidden = () => document.hidden || !onScreen;
  const visible = () => drawn && !paused && !hidden() && !contextLost;

  const paint = () => {
    writeOrbFrame(model, palette, frame);
    painter.draw(frame, box, qualityLevel(quality).detail);
    dirty = false;
    drawn = true;
    if (probe?.onFrame) {
      probe.onFrame({
        time: performance.now(),
        shadedPixels: shadedPixels(box),
        bufferWidth: gl.drawingBufferWidth,
        bufferHeight: gl.drawingBufferHeight,
        pixelRatio: box.scale,
        qualityLevel: quality.level,
      });
    }
  };

  const cancelFrame = () => {
    if (frameRequest) cancelAnimationFrame(frameRequest);
    frameRequest = 0;
  };
  const cancelTimer = () => {
    if (slowTimer) clearTimeout(slowTimer);
    slowTimer = 0;
  };

  const onFrame = (now: number) => {
    frameRequest = 0;
    if (disposed) return;
    if (pace === 'display' && lastFrameMs !== null && observeFrame(quality, now - lastFrameMs)) {
      fit();
    }
    stepOrbModel(model, stepSeconds(lastFrameMs, now));
    // `catchUp` may have moved the clock past the start of this frame; never move it back.
    lastFrameMs = Math.max(lastFrameMs ?? now, now);
    paint();
    plan();
  };

  const onSlowTimer = () => {
    slowTimer = 0;
    // Through an animation frame, not straight from the timer: the browser grants no frame to
    // a window it does not show, which stops the breathing where nobody sees it.
    frameRequest = requestAnimationFrame(onFrame);
  };

  /** Decides what has to be pending now, and makes it so. Call after anything changed. */
  function plan(): void {
    if (disposed) return;
    const next = decidePace({
      paused,
      hidden: hidden(),
      contextLost,
      empty: box.width <= 0 || box.height <= 0,
      dirty,
      activity: orbActivity(model),
    });
    if (next !== pace) {
      pace = next;
      probe?.onPace?.(pace);
    }
    switch (pace) {
      case 'off':
      case 'rest':
        cancelFrame();
        cancelTimer();
        lastFrameMs = null;
        break;
      case 'display':
      case 'once':
        cancelTimer();
        // Waking from rest: the animation clock starts now, not at the first frame.
        if (pace === 'display' && lastFrameMs === null) lastFrameMs = performance.now();
        if (!frameRequest) frameRequest = requestAnimationFrame(onFrame);
        break;
      case 'slow':
        if (!frameRequest && !slowTimer) slowTimer = window.setTimeout(onSlowTimer, SLOW_FRAME_MS);
        break;
    }
  }

  /**
   * Brings the model up to the present before an input changes. At the slow pace the last
   * frame can be 80 ms old; without this a new state would start with that much of its blend
   * already behind it, which shows as a jump.
   */
  const catchUp = () => {
    if (pace !== 'slow' || lastFrameMs === null) return;
    const now = performance.now();
    stepOrbModel(model, stepSeconds(lastFrameMs, now));
    lastFrameMs = Math.max(lastFrameMs, now);
  };

  /** Matches the drawing buffer to the canvas's size on screen and to the quality level. */
  function fit(): boolean {
    const wanted = bufferSize(
      css,
      window.devicePixelRatio,
      qualityLevel(quality).pixelRatioCap,
      exact,
    );
    const resized = canvas.width !== wanted.width || canvas.height !== wanted.height;
    if (resized) {
      // This empties the canvas.
      canvas.width = wanted.width;
      canvas.height = wanted.height;
      dirty = true;
    }
    // The browser may give a smaller buffer than was asked for; believe the buffer.
    box = orbBox(css, { width: gl?.drawingBufferWidth ?? canvas.width, height: gl?.drawingBufferHeight ?? canvas.height });
    return resized;
  }

  const resizeObserver = new ResizeObserver((entries) => {
    const entry = entries[entries.length - 1];
    if (!entry || disposed) return;
    const content = entry.contentBoxSize[0];
    css = content
      ? { width: content.inlineSize, height: content.blockSize }
      : { width: canvas.clientWidth, height: canvas.clientHeight };
    const device = entry.devicePixelContentBoxSize?.[0];
    exact = device ? { width: device.inlineSize, height: device.blockSize } : null;
    // Draw in this same turn if the buffer was emptied: the browser paints right after resize
    // observers, and an empty canvas would show for a frame.
    if (fit() && !paused && !contextLost && box.width > 0 && box.height > 0) paint();
    plan();
  });
  try {
    // Reports the canvas in whole device pixels, also when only the display's scale changes.
    resizeObserver.observe(canvas, { box: 'device-pixel-content-box' });
  } catch {
    resizeObserver.observe(canvas);
  }

  const intersectionObserver = new IntersectionObserver((entries) => {
    const entry = entries[entries.length - 1];
    if (!entry || disposed) return;
    onScreen = entry.isIntersecting;
    plan();
  });
  intersectionObserver.observe(canvas);

  const onVisibility = () => {
    // What the canvas shows after a long time out of sight is the browser's business.
    if (!document.hidden) dirty = true;
    plan();
  };
  document.addEventListener('visibilitychange', onVisibility);

  const applyMotion = () => {
    catchUp();
    model.reducedMotion = reducedMotionAsked || motionPreference.matches;
    plan();
  };
  motionPreference.addEventListener('change', applyMotion);

  const onContextLost = (event: Event) => {
    // Without preventDefault the browser never restores the context.
    event.preventDefault();
    contextLost = true;
    plan();
  };
  const onContextRestored = () => {
    // If this throws the orb stays blank and the page's error handler hears about it.
    painter.rebuild();
    contextLost = false;
    dirty = true;
    resetQuality(quality);
    fit();
    plan();
  };
  canvas.addEventListener('webglcontextlost', onContextLost);
  canvas.addEventListener('webglcontextrestored', onContextRestored);

  fit();
  plan();

  return {
    setState(state: OrbState) {
      if (disposed) return;
      catchUp();
      // A change nobody can watch is not blended; the next frame anyone sees shows it done.
      const seen = visible();
      setOrbState(model, state, seen);
      if (!seen) dirty = true;
      plan();
    },
    setHover(hovering) {
      if (disposed) return;
      catchUp();
      model.hovering = hovering;
      plan();
    },
    setLevels(levels) {
      if (disposed) return;
      catchUp();
      setOrbLevels(model, levels);
      plan();
    },
    setReducedMotion(reduced) {
      if (disposed) return;
      reducedMotionAsked = reduced;
      applyMotion();
    },
    setPaused(next) {
      if (disposed || next === paused) return;
      paused = next;
      if (paused) {
        // Whatever was sounding is over by the time the orb is back.
        silenceOrb(model);
      } else {
        dirty = true;
        // What slowed the frames down before the pause may be gone.
        if (quality.level !== 0 || quality.decided) {
          resetQuality(quality);
          fit();
        }
      }
      plan();
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      cancelFrame();
      cancelTimer();
      resizeObserver.disconnect();
      intersectionObserver.disconnect();
      document.removeEventListener('visibilitychange', onVisibility);
      motionPreference.removeEventListener('change', applyMotion);
      canvas.removeEventListener('webglcontextlost', onContextLost);
      canvas.removeEventListener('webglcontextrestored', onContextRestored);
      painter.dispose();
      // Browsers allow a page only a handful of WebGL contexts and free them late; hand this
      // one back now.
      gl.getExtension('WEBGL_lose_context')?.loseContext();
    },
  };
}
