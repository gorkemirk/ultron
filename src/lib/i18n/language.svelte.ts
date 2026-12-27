import type { UiLanguage } from '../ipc/app';

/** Turkish is the source language: every string exists in it, and it is what shows first. */
export const DEFAULT_LANGUAGE: UiLanguage = 'tr';

export const UI_LANGUAGES: readonly UiLanguage[] = ['tr', 'en'];

export function isUiLanguage(value: unknown): value is UiLanguage {
  return (UI_LANGUAGES as readonly unknown[]).includes(value);
}

let current = $state<UiLanguage>(DEFAULT_LANGUAGE);

/**
 * The language the interface is in. Reactive: read inside a template, a `$derived` or an
 * `$effect`, it makes that place run again when the language changes.
 */
export function language(): UiLanguage {
  return current;
}

/**
 * Switches every string on screen. Windows do not call this: `initI18n` follows the settings.
 * It is public for labs and tests.
 */
export function setLanguage(next: UiLanguage): void {
  current = next;
}
