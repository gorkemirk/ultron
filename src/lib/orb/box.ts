import { ORB_CENTER_Y } from './layout';

/**
 * Where the orb is on the canvas. The canvas covers a whole transparent window (960 x 360 CSS
 * pixels on the stage), the orb only a small box at its top centre, and only that box is
 * shaded: this is the largest saving the renderer has.
 */

/** Nothing is drawn further than this to the left or right of the orb's centre, CSS px. */
export const ORB_REACH_X = 150;
/** Nothing is drawn below this line, CSS px from the top: the captions start here. */
export const ORB_FLOOR_Y = 130;

export interface Size {
  width: number;
  height: number;
}

export interface OrbBox {
  /** The rectangle to shade, in device pixels as `gl.scissor` wants it: origin at the bottom left. */
  x: number;
  y: number;
  width: number;
  height: number;
  /** The orb's centre in device pixels from the top-left corner of the drawing buffer. */
  centerX: number;
  centerY: number;
  /** Device pixels per CSS pixel. */
  scale: number;
  /** Height of the drawing buffer; the shader needs it to count rows from the top. */
  bufferHeight: number;
}

function wholePixels(value: number): number {
  return Math.max(1, Math.round(value));
}

/**
 * The size of the drawing buffer for a canvas of `css` CSS pixels.
 *
 * `exact` is the canvas in device pixels as the browser reports it (it knows how the layout was
 * snapped; `css * pixelRatio` only guesses). It is used as long as the display's pixel ratio is
 * within `cap`; a denser display gets `cap` device pixels per CSS pixel and the browser scales
 * the picture up, because the cost grows with the square of the ratio.
 */
export function bufferSize(css: Size, pixelRatio: number, cap: number, exact?: Size | null): Size {
  const ratio = Number.isFinite(pixelRatio) && pixelRatio > 0 ? pixelRatio : 1;
  if (exact && ratio <= cap) {
    return { width: wholePixels(exact.width), height: wholePixels(exact.height) };
  }
  const used = Math.min(ratio, cap);
  return { width: wholePixels(css.width * used), height: wholePixels(css.height * used) };
}

/** The box to shade and the orb's centre, for a canvas of `css` CSS pixels drawn on `buffer` device pixels. */
export function orbBox(css: Size, buffer: Size): OrbBox {
  if (!(css.width > 0) || !(css.height > 0) || !(buffer.width > 0) || !(buffer.height > 0)) {
    return { x: 0, y: 0, width: 0, height: 0, centerX: 0, centerY: 0, scale: 1, bufferHeight: 0 };
  }
  const scaleX = buffer.width / css.width;
  const scaleY = buffer.height / css.height;
  const centerX = buffer.width / 2;
  const centerY = ORB_CENTER_Y * scaleY;

  const left = Math.max(0, Math.floor(centerX - ORB_REACH_X * scaleX));
  const right = Math.min(buffer.width, Math.ceil(centerX + ORB_REACH_X * scaleX));
  const floor = Math.min(buffer.height, Math.ceil(ORB_FLOOR_Y * scaleY));

  return {
    x: left,
    y: buffer.height - floor,
    width: Math.max(0, right - left),
    height: floor,
    centerX,
    centerY,
    scale: scaleY,
    bufferHeight: buffer.height,
  };
}

/** Device pixels the shader runs on for one frame. */
export function shadedPixels(box: OrbBox): number {
  return box.width * box.height;
}
