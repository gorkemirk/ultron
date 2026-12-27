/**
 * What the orb is looked at over. The stage is a transparent window, so the orb ends up on
 * whatever the desktop shows; these stand in for the cases that go wrong: a white page (glow
 * vanishes), black (the dark body vanishes), a saturated colour (tints fight) and a busy
 * window (edges get lost).
 */

export const BACKDROPS = [
  'white',
  'black',
  'blue',
  'orange',
  'grey',
  'busy',
  'code',
] as const;

export type Backdrop = (typeof BACKDROPS)[number];

export function isBackdrop(name: string): name is Backdrop {
  return (BACKDROPS as readonly string[]).includes(name);
}

const FLAT: Partial<Record<Backdrop, string>> = {
  white: '#ffffff',
  black: '#000000',
  blue: '#1f63ff',
  orange: '#ff5a1f',
  grey: '#808080',
};

type Ctx = CanvasRenderingContext2D;

function bar(ctx: Ctx, x: number, y: number, width: number, height: number, color: string): void {
  ctx.fillStyle = color;
  ctx.fillRect(Math.round(x), Math.round(y), Math.round(width), Math.round(height));
}

function pill(ctx: Ctx, x: number, y: number, width: number, height: number, color: string): void {
  ctx.fillStyle = color;
  ctx.beginPath();
  ctx.roundRect(x, y, width, height, Math.min(height / 2, 8));
  ctx.fill();
}

/** A light browser window: tabs under the top edge, a toolbar, a page with a picture and text. */
function busy(ctx: Ctx, width: number, height: number): void {
  bar(ctx, 0, 0, width, height, '#ffffff');

  // Tab strip: this is what sits under the orb's lit ceiling on a real desktop.
  bar(ctx, 0, 0, width, 36, '#dfe3ea');
  const tabColors = ['#e94235', '#1a73e8', '#34a853', '#fbbc05', '#9334e6', '#00acc1'];
  for (let tab = 0, x = 8; x < width; tab += 1, x += 148) {
    const active = tab === 2;
    pill(ctx, x, 6, 140, 30, active ? '#ffffff' : '#cfd5de');
    bar(ctx, x + 10, 14, 14, 14, tabColors[tab % tabColors.length] ?? '#888');
    bar(ctx, x + 32, 18, 60 + ((tab * 23) % 36), 6, active ? '#3c4043' : '#6b7280');
  }

  // Toolbar with the address field.
  bar(ctx, 0, 36, width, 40, '#ffffff');
  pill(ctx, 96, 43, Math.max(60, width - 190), 26, '#eef1f5');
  bar(ctx, 112, 53, 180, 6, '#5f6368');
  bar(ctx, 0, 76, width, 1, '#d5d9e0');

  // The page: a picture on the left, text on the right, a row of swatches.
  const picture = ctx.createLinearGradient(24, 96, 24 + width * 0.42, 260);
  picture.addColorStop(0, '#ff7a18');
  picture.addColorStop(0.5, '#e52e71');
  picture.addColorStop(1, '#5b2be0');
  ctx.fillStyle = picture;
  ctx.fillRect(24, 96, Math.round(width * 0.42), 150);

  const textX = 24 + Math.round(width * 0.42) + 24;
  bar(ctx, textX, 98, Math.min(260, width - textX - 24), 16, '#202124');
  for (let line = 0; line < 9; line += 1) {
    const length = (width - textX - 24) * (0.55 + 0.45 * Math.abs(Math.sin(line * 2.3 + 1)));
    bar(ctx, textX, 130 + line * 14, length, 6, line % 4 === 3 ? '#1a73e8' : '#5f6368');
  }

  for (let cell = 0; cell * 16 < width; cell += 1) {
    for (let row = 0; row < 3; row += 1) {
      const dark = (cell + row) % 2 === 0;
      bar(ctx, cell * 16, 270 + row * 16, 16, 16, dark ? '#202124' : '#f1f3f4');
    }
  }
}

/** A dark editor: a title bar, coloured lines of code, a bright sidebar accent. */
function code(ctx: Ctx, width: number, height: number): void {
  bar(ctx, 0, 0, width, height, '#1e1e1e');
  bar(ctx, 0, 0, width, 30, '#323233');
  for (let tab = 0, x = 60; x + 120 < width; tab += 1, x += 124) {
    bar(ctx, x, 0, 122, 30, tab === 1 ? '#1e1e1e' : '#2d2d2d');
    bar(ctx, x + 12, 12, 70, 6, tab === 1 ? '#ffffff' : '#9d9d9d');
  }
  bar(ctx, 0, 30, 48, height - 30, '#333333');
  bar(ctx, 0, 30, 2, 44, '#0a84ff');

  const ink = ['#569cd6', '#9cdcfe', '#ce9178', '#dcdcaa', '#c586c0', '#6a9955', '#d4d4d4'];
  for (let line = 0; 40 + line * 16 < height; line += 1) {
    let x = 64 + ((line * 7) % 4) * 16;
    for (let word = 0; word < 7 && x < width - 40; word += 1) {
      const length = 18 + ((line * 31 + word * 17) % 60);
      bar(ctx, x, 44 + line * 16, length, 7, ink[(line + word * 3) % ink.length] ?? '#ccc');
      x += length + 8;
    }
  }
}

/** Paints `name` over the whole of `ctx`'s canvas, as `width` x `height` CSS px of desktop. */
export function paintBackdrop(ctx: Ctx, name: Backdrop, width: number, height: number): void {
  const flat = FLAT[name];
  if (flat) {
    bar(ctx, 0, 0, width, height, flat);
  } else if (name === 'busy') {
    busy(ctx, width, height);
  } else {
    code(ctx, width, height);
  }
}
