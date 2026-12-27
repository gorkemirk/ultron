/**
 * The icon set: our own drawings, one style. Each icon is a list of SVG path data on a 24 by 24
 * grid, drawn as strokes with round caps and joins and no fill (see Icon.svelte). A dot is a
 * zero-length line (`h.01`), which the round cap turns into a circle of the stroke's width.
 *
 * To add an icon: draw inside the 3..21 box, strokes only, and add it to `ICONS`. Nothing else
 * changes; `IconName` follows the table.
 */

const circle = (cx: number, cy: number, r: number): string =>
  `M${cx - r} ${cy}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0z`;

/** A cog wheel around (12, 12): `teeth` blunt teeth between the radii `root` and `tip`. */
function cog(teeth: number, root: number, tip: number): string {
  const point = (radius: number, degrees: number): string => {
    const angle = (degrees * Math.PI) / 180;
    const x = 12 + radius * Math.sin(angle);
    const y = 12 - radius * Math.cos(angle);
    return `${x.toFixed(2)} ${y.toFixed(2)}`;
  };
  const step = 360 / teeth;
  const valley = `A${root} ${root} 0 0 1 `;
  let path = '';
  for (let tooth = 0; tooth < teeth; tooth += 1) {
    const middle = tooth * step;
    path += `${tooth === 0 ? 'M' : valley}${point(root, middle - step / 3)}`;
    path += `L${point(tip, middle - step / 5.3)}L${point(tip, middle + step / 5.3)}`;
    path += `L${point(root, middle + step / 3)}`;
  }
  return `${path}${valley}${point(root, -step / 3)}z`;
}

const MIC = [
  'M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3z',
  'M6 11a6 6 0 0 0 12 0',
  'M12 17v4',
  'M9 21h6',
];

const EYE = [
  'M2.5 12c2.2-4.3 5.4-6.5 9.5-6.5s7.3 2.2 9.5 6.5c-2.2 4.3-5.4 6.5-9.5 6.5S4.7 16.3 2.5 12z',
  circle(12, 12, 3),
];

export const ICONS = {
  mic: MIC,
  'mic-off': MIC,
  settings: [cog(8, 6.6, 9), circle(12, 12, 2.6)],
  close: ['M6 6l12 12', 'M18 6L6 18'],
  send: ['M21 3L3 10l7 4 4 7z', 'M21 3L10 14'],
  check: ['M5 12.5l4.5 4.5L19 7.5'],
  alert: ['M12 3.5L21.5 20h-19z', 'M12 9.5v5', 'M12 17.25h.01'],
  info: [circle(12, 12, 9), 'M12 11v5.5', 'M12 7.75h.01'],
  monitor: [
    'M5 4h14a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2z',
    'M12 16v4',
    'M8 20h8',
  ],
  keyboard: [
    'M4.5 6h15a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-15a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z',
    'M6.5 10h.01',
    'M10.2 10h.01',
    'M13.8 10h.01',
    'M17.5 10h.01',
    'M6.5 14h.01',
    'M10 14h4',
    'M17.5 14h.01',
  ],
  globe: [
    circle(12, 12, 9),
    'M3 12h18',
    'M12 3c2.5 2.6 3.75 5.6 3.75 9s-1.25 6.4-3.75 9c-2.5-2.6-3.75-5.6-3.75-9S9.5 5.6 12 3z',
  ],
  sparkles: [
    'M10 4.5c.6 3.9 2.6 5.9 6.5 6.5-3.9.6-5.9 2.6-6.5 6.5-.6-3.9-2.6-5.9-6.5-6.5 3.9-.6 5.9-2.6 6.5-6.5z',
    'M18.5 3c.25 1.5 1 2.25 2.5 2.5-1.5.25-2.25 1-2.5 2.5-.25-1.5-1-2.25-2.5-2.5 1.5-.25 2.25-1 2.5-2.5z',
    'M18 16.5c.2 1.2.8 1.8 2 2-1.2.2-1.8.8-2 2-.2-1.2-.8-1.8-2-2 1.2-.2 1.8-.8 2-2z',
  ],
  power: ['M12 3v8', 'M6.86 6.87a8 8 0 1 0 10.28 0'],
  'chevron-right': ['M9.5 6l6 6-6 6'],
  'chevron-left': ['M14.5 6l-6 6 6 6'],
  'chevron-down': ['M6 9.5l6 6 6-6'],
  'chevron-up': ['M6 14.5l6-6 6 6'],
  'arrow-down': ['M12 4.5v15', 'M6 13.5l6 6 6-6'],
  'arrow-up': ['M12 19.5v-15', 'M6 10.5l6-6 6 6'],
  external: [
    'M13.5 4.5h6v6',
    'M19.5 4.5L11 13',
    'M10 6H6.5a2 2 0 0 0-2 2v9.5a2 2 0 0 0 2 2H16a2 2 0 0 0 2-2V14',
  ],
  refresh: ['M16.59 18.55A8 8 0 1 1 19 8.13', 'M19 3.5v4.63h-4.63'],
  eye: EYE,
  'eye-off': EYE,
  palette: [
    'M12 3.5a8.5 8.5 0 0 0 0 17c1.2 0 2-.9 2-1.9 0-.5-.2-1-.5-1.3-.3-.4-.5-.8-.5-1.3 0-1 .9-1.9 2-1.9h1.7c2.1 0 3.8-1.7 3.8-3.8 0-3.8-3.8-6.8-8.5-6.8z',
    'M7.75 12.5h.01',
    'M9.5 8.5h.01',
    'M13.5 7.25h.01',
    'M17 10h.01',
  ],
  plus: ['M12 5v14', 'M5 12h14'],
  minus: ['M5 12h14'],
  stop: ['M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z'],
  play: ['M8 5.5v13l10.5-6.5z'],
  copy: [
    'M10.5 8.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-8A1.5 1.5 0 0 1 9 18v-8a1.5 1.5 0 0 1 1.5-1.5z',
    'M5.5 15.5A1.5 1.5 0 0 1 4 14V5.5A1.5 1.5 0 0 1 5.5 4H14a1.5 1.5 0 0 1 1.5 1.5',
  ],
  trash: [
    'M4.5 7h15',
    'M9.5 7V5a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1v2',
    'M6.5 7l.8 11.2a2 2 0 0 0 2 1.8h5.4a2 2 0 0 0 2-1.8L17.5 7',
    'M10.5 11v5',
    'M13.5 11v5',
  ],
  more: [circle(6, 12, 0.6), circle(12, 12, 0.6), circle(18, 12, 0.6)],
  volume: [
    'M4 9.5v5h3.5L12 18.5v-13L7.5 9.5z',
    'M15.5 9a4.2 4.2 0 0 1 0 6',
    'M18 6.5a7.8 7.8 0 0 1 0 11',
  ],
  search: [circle(10.5, 10.5, 6.5), 'M15.5 15.5L20 20'],
} as const satisfies Record<string, readonly string[]>;

export type IconName = keyof typeof ICONS;

export const ICON_NAMES = Object.keys(ICONS) as IconName[];

/** Icons drawn with a diagonal line through them: the same drawing as their plain twin. */
export const SLASHED: ReadonlySet<IconName> = new Set<IconName>(['mic-off', 'eye-off']);
