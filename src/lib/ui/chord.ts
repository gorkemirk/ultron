import type { UiLanguage } from '../ipc/app';

/**
 * Shortcuts as people read them. The grammar is the one of crates/ultron-core/src/hotkey.rs
 * (see src/lib/ipc/settings.ts): modifiers and one key joined by `+`, e.g. `Ctrl+Alt+Space`.
 */

/** Splits a chord into its keys. Tolerates spaces and a chord that is still being typed. */
export function chordKeys(chord: string): string[] {
  return chord
    .split('+')
    .map((key) => key.trim())
    .filter((key) => key.length > 0);
}

/** What is printed on the key cap, where that differs from the key's name in the grammar. */
const CAPS: Readonly<Record<string, Readonly<Record<UiLanguage, string>>>> = {
  Space: { tr: 'Boşluk', en: 'Space' },
  Up: { tr: '↑', en: '↑' },
  Down: { tr: '↓', en: '↓' },
  Left: { tr: '←', en: '←' },
  Right: { tr: '→', en: '→' },
  PageUp: { tr: 'PgUp', en: 'PgUp' },
  PageDown: { tr: 'PgDn', en: 'PgDn' },
};

/** How a screen reader should say the keys whose cap is a symbol or an abbreviation. */
const SPOKEN: Readonly<Record<string, Readonly<Record<UiLanguage, string>>>> = {
  Space: { tr: 'Boşluk', en: 'Space' },
  Up: { tr: 'Yukarı ok', en: 'Up arrow' },
  Down: { tr: 'Aşağı ok', en: 'Down arrow' },
  Left: { tr: 'Sol ok', en: 'Left arrow' },
  Right: { tr: 'Sağ ok', en: 'Right arrow' },
  PageUp: { tr: 'Page Up', en: 'Page Up' },
  PageDown: { tr: 'Page Down', en: 'Page Down' },
  Win: { tr: 'Windows', en: 'Windows' },
};

/** The text on one key cap: `Space` is `Boşluk` in Turkish, arrows are arrows. */
export function keyCap(key: string, language: UiLanguage): string {
  return (Object.hasOwn(CAPS, key) ? CAPS[key]?.[language] : undefined) ?? key;
}

/** A chord as one phrase for assistive technology: `Ctrl + Alt + Boşluk`. */
export function spokenChord(chord: string, language: UiLanguage): string {
  return chordKeys(chord)
    .map((key) => (Object.hasOwn(SPOKEN, key) ? SPOKEN[key]?.[language] : undefined) ?? key)
    .join(' + ');
}
