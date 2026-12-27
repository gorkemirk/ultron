import { appInfo, type UiLanguage } from '../ipc/app';
import { log } from '../ipc/log';
import { getSettings, onSettings } from '../ipc/settings';
import { language, setLanguage } from './language.svelte';
import { startSync } from './sync';

/** The class on <html> while `overlay.reduce_motion` is on; src/app.css stops motion under it. */
export const REDUCE_MOTION_CLASS = 'reduce-motion';

function applyLanguage(next: UiLanguage): void {
  setLanguage(next);
  // `lang` is not decoration: with it the WebView upper-cases i to İ in Turkish and to I in
  // English (CSS `text-transform`), and screen readers pick the right voice.
  if (typeof document !== 'undefined') document.documentElement.lang = next;
}

function applyReduceMotion(reduce: boolean): void {
  if (typeof document !== 'undefined') {
    document.documentElement.classList.toggle(REDUCE_MOTION_CLASS, reduce);
  }
}

let started: Promise<void> | undefined;

/**
 * Every window awaits this once, before it mounts its root component:
 *
 * ```ts
 * await initI18n();
 * mount(Panel, { target });
 * ```
 *
 * It reads the interface language and the calm-motion setting from the main process, puts them
 * on the <html> element (`lang`, and the `reduce-motion` class) and keeps following
 * `settings:changed`, so a change in the settings window reaches every open window without a
 * reload. It never rejects: if the main process cannot be asked, the window starts in Turkish
 * and the reason goes to the log.
 */
export function initI18n(): Promise<void> {
  started ??= (async () => {
    applyLanguage(language());
    await startSync(
      {
        resolvedLanguage: async () => (await appInfo()).language,
        settings: getSettings,
        onSettings,
      },
      {
        language: applyLanguage,
        reduceMotion: applyReduceMotion,
        problem: (message) => log('warn', `i18n: ${message}`),
      },
    );
  })();
  return started;
}
