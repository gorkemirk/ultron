import { describe, expect, it } from 'vitest';
import { chordFromEvent } from './record';

const ev = (
  code: string,
  mods: { ctrl?: boolean; alt?: boolean; shift?: boolean; meta?: boolean; key?: string } = {},
) => ({
  code,
  key: mods.key ?? code,
  ctrlKey: mods.ctrl ?? false,
  altKey: mods.alt ?? false,
  shiftKey: mods.shift ?? false,
  metaKey: mods.meta ?? false,
});

describe('chordFromEvent', () => {
  it('builds canonical order Ctrl+Alt+Shift+Win+Key', () => {
    expect(chordFromEvent(ev('Space', { alt: true, ctrl: true }))).toBe('Ctrl+Alt+Space');
    expect(chordFromEvent(ev('KeyK', { shift: true, meta: true, ctrl: true }))).toBe(
      'Ctrl+Shift+Win+K',
    );
  });

  it('allows bare function keys without modifiers', () => {
    expect(chordFromEvent(ev('F9'))).toBe('F9');
    expect(chordFromEvent(ev('F13'))).toBe('F13');
  });

  it('rejects lone modifiers and plain letters without Ctrl/Alt/Win', () => {
    expect(chordFromEvent(ev('ControlLeft', { ctrl: true }))).toBeNull();
    expect(chordFromEvent(ev('KeyA'))).toBeNull();
    expect(chordFromEvent(ev('KeyA', { shift: true }))).toBeNull();
    expect(chordFromEvent(ev('Escape', { ctrl: true }))).toBeNull();
  });

  it('maps navigation and digit keys', () => {
    expect(chordFromEvent(ev('Digit5', { alt: true }))).toBe('Alt+5');
    expect(chordFromEvent(ev('ArrowUp', { ctrl: true }))).toBe('Ctrl+Up');
  });
});
