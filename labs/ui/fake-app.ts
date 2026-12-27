import type { AppInfo, UiLanguage } from '../../src/lib/ipc/app';
import { labEmit, labHandle } from '../../src/lib/ipc/core';
import {
  DEFAULT_PANEL_HOTKEY,
  DEFAULT_TALK_HOTKEY,
  type Language,
  type Settings,
} from '../../src/lib/ipc/settings';

/**
 * A stand-in for the part of the main process that every window talks to: `app_info`,
 * `settings_get`, `settings_set` and the `settings:changed` event. Any lab can use it:
 *
 * ```ts
 * const app = fakeApp();          // before `await initI18n()`
 * app.update((s) => { s.general.language = 'en'; });   // what saving in the settings does
 * ```
 *
 * The page's query sets the starting point: `lang=tr|en|system` (the language setting),
 * `system=tr|en` (what Windows is in), `motion=reduce`. A lab that needs more registers its
 * own `labHandle` calls after this one; the later registration wins.
 */
export interface FakeApp {
  /** A copy of the settings as they are saved right now. */
  settings(): Settings;
  /** Changes the saved settings and tells every listener, like a save in the settings window. */
  update(change: (settings: Settings) => void): Settings;
}

const isUi = (value: unknown): value is UiLanguage => value === 'tr' || value === 'en';

export function fakeApp(query: URLSearchParams = new URLSearchParams(location.search)): FakeApp {
  const system: UiLanguage = isUi(query.get('system')) ? (query.get('system') as UiLanguage) : 'tr';
  const lang = query.get('lang');
  const language: Language = isUi(lang) ? lang : 'system';

  let saved: Settings = {
    version: 1,
    general: { language },
    overlay: { monitor: null, fullscreen: 'hide', reduce_motion: query.get('motion') === 'reduce' },
    hotkeys: { talk: DEFAULT_TALK_HOTKEY, panel: DEFAULT_PANEL_HOTKEY },
  };

  const copy = (): Settings => structuredClone(saved);
  const store = (next: Settings): Settings => {
    saved = structuredClone(next);
    labEmit('settings:changed', copy());
    return copy();
  };

  labHandle('app_info', (): AppInfo => {
    const wanted = saved.general.language;
    return { version: '0.1.0', debug: true, language: wanted === 'system' ? system : wanted };
  });
  labHandle('settings_get', copy);
  labHandle('settings_set', (args) => store(args.settings as Settings));
  labHandle('frontend_log', (args) => {
    console.log(`[frontend_log ${String(args.level)}] ${String(args.message)}`);
  });

  return {
    settings: copy,
    update(change) {
      const next = copy();
      change(next);
      return store(next);
    },
  };
}
