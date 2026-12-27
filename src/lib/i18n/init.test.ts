import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AppInfo, UiLanguage } from '../ipc/app';
import type { Language, Settings } from '../ipc/settings';

/**
 * `initI18n` end to end, with the lab doors of src/lib/ipc/core.ts standing in for the main
 * process and a two-property stand-in for the <html> element (the test runner has no DOM).
 */

function settings(language: Language, reduceMotion = false): Settings {
  return {
    version: 1,
    general: { language },
    overlay: { monitor: null, fullscreen: 'hide', reduce_motion: reduceMotion },
    hotkeys: { talk: 'Ctrl+Alt+Space', panel: 'Ctrl+Alt+Shift+Space' },
  };
}

function fakeDocument() {
  const classes = new Set<string>();
  return {
    documentElement: {
      lang: '',
      classList: {
        toggle(name: string, on: boolean) {
          if (on) classes.add(name);
          else classes.delete(name);
        },
      },
    },
    classes,
  };
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/** Fresh copies of the modules, because each keeps state: one window per test. */
async function freshWindow(system: UiLanguage, saved: Settings) {
  vi.resetModules();
  const core = await import('../ipc/core');
  const i18n = await import('./index');
  const world = { system, saved };
  const resolve = (): UiLanguage =>
    world.saved.general.language === 'system' ? world.system : world.saved.general.language;
  core.labHandle('app_info', (): AppInfo => ({ version: '0.1.0', debug: true, language: resolve() }));
  core.labHandle('settings_get', () => world.saved);
  const save = (next: Settings) => {
    world.saved = next;
    core.labEmit('settings:changed', next);
  };
  return { core, i18n, world, save };
}

let page: ReturnType<typeof fakeDocument>;

beforeEach(() => {
  page = fakeDocument();
  vi.stubGlobal('document', page);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('initI18n', () => {
  it('starts in the language the main process resolved', async () => {
    const { i18n } = await freshWindow('en', settings('system'));
    await i18n.initI18n();
    expect(i18n.language()).toBe('en');
    expect(i18n.common('close')).toBe('Close');
    expect(page.documentElement.lang).toBe('en');
  });

  it('switches every string when the settings change, without a reload', async () => {
    const { i18n, save } = await freshWindow('tr', settings('system'));
    const t = i18n.defineStrings({ tr: { write: "Ultron'a yaz" }, en: { write: 'Write to Ultron' } });
    await i18n.initI18n();
    expect(t('write')).toBe("Ultron'a yaz");
    expect(page.documentElement.lang).toBe('tr');

    save(settings('en'));
    expect(t('write')).toBe('Write to Ultron');
    expect(i18n.orbStateName('listening')).toBe('Listening');
    expect(page.documentElement.lang).toBe('en');

    // Back to "system": the answer comes from the main process, a moment later.
    save(settings('system'));
    await settle();
    expect(t('write')).toBe("Ultron'a yaz");
    expect(page.documentElement.lang).toBe('tr');
  });

  it('sets and clears the reduce-motion class', async () => {
    const { i18n, save } = await freshWindow('tr', settings('system', true));
    await i18n.initI18n();
    expect(page.classes.has(i18n.REDUCE_MOTION_CLASS)).toBe(true);
    save(settings('system', false));
    expect(page.classes.has(i18n.REDUCE_MOTION_CLASS)).toBe(false);
    save(settings('system', true));
    expect(page.classes.has(i18n.REDUCE_MOTION_CLASS)).toBe(true);
  });

  it('listens only once however often it is called', async () => {
    const { i18n, save } = await freshWindow('tr', settings('system'));
    const first = i18n.initI18n();
    expect(i18n.initI18n()).toBe(first);
    await first;

    let toggles = 0;
    const original = page.documentElement.classList.toggle;
    page.documentElement.classList.toggle = (name, on) => {
      toggles += 1;
      original(name, on);
    };
    save(settings('en'));
    expect(toggles).toBe(1);
  });

  it('starts in Turkish when the main process cannot be asked', async () => {
    vi.resetModules();
    const i18n = await import('./index');
    // No lab handlers at all: every call fails, as in a window whose commands are missing.
    await expect(i18n.initI18n()).resolves.toBeUndefined();
    expect(i18n.language()).toBe('tr');
    expect(page.documentElement.lang).toBe('tr');
  });
});
