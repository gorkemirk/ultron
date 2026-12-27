import { describe, expect, it } from 'vitest';
import type { UiLanguage } from '../ipc/app';
import type { Language, Settings } from '../ipc/settings';
import { startSync, type SyncSource, type SyncTarget } from './sync';

function settings(language: Language, reduceMotion = false): Settings {
  return {
    version: 1,
    general: { language },
    overlay: { monitor: null, fullscreen: 'hide', reduce_motion: reduceMotion },
    hotkeys: { talk: 'Ctrl+Alt+Space', panel: 'Ctrl+Alt+Shift+Space' },
  };
}

/** A promise that the test settles by hand, to put answers in a chosen order. */
function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** Lets every already-settled promise run its continuations. */
const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

function harness(options: { system?: UiLanguage; initial?: Settings } = {}) {
  const state = {
    system: options.system ?? ('tr' as UiLanguage),
    saved: options.initial ?? settings('system'),
    languageCalls: 0,
    listening: true,
  };
  const seen = {
    languages: [] as UiLanguage[],
    motion: [] as boolean[],
    problems: [] as string[],
  };
  let handler: ((settings: Settings) => void) | undefined;

  const source: SyncSource = {
    resolvedLanguage: async () => {
      state.languageCalls += 1;
      return state.system;
    },
    settings: async () => state.saved,
    onSettings: async (next) => {
      handler = next;
      return () => {
        state.listening = false;
        handler = undefined;
      };
    },
  };
  const target: SyncTarget = {
    language: (language) => seen.languages.push(language),
    reduceMotion: (reduce) => seen.motion.push(reduce),
    problem: (message) => seen.problems.push(message),
  };
  const emit = (next: Settings) => handler?.(next);
  return { state, seen, source, target, emit };
}

describe('startSync', () => {
  it('applies the resolved language and the motion setting before it resolves', async () => {
    const h = harness({ system: 'en', initial: settings('system', true) });
    await startSync(h.source, h.target);
    expect(h.seen.languages).toEqual(['en']);
    expect(h.seen.motion).toEqual([true]);
    expect(h.seen.problems).toEqual([]);
  });

  it('takes tr or en straight from a settings event', async () => {
    const h = harness({ system: 'tr' });
    await startSync(h.source, h.target);
    const asked = h.state.languageCalls;

    h.emit(settings('en'));
    expect(h.seen.languages).toEqual(['tr', 'en']);
    h.emit(settings('tr'));
    expect(h.seen.languages).toEqual(['tr', 'en', 'tr']);
    // No question to the main process was needed for either.
    expect(h.state.languageCalls).toBe(asked);
  });

  it('asks the main process again when the setting is system', async () => {
    const h = harness({ system: 'tr' });
    await startSync(h.source, h.target);
    h.emit(settings('en'));
    expect(h.seen.languages).toEqual(['tr', 'en']);
    const asked = h.state.languageCalls;

    // Back to "follow Windows": only the main process knows what that means.
    h.emit(settings('system'));
    await settle();
    expect(h.seen.languages).toEqual(['tr', 'en', 'tr']);
    expect(h.state.languageCalls).toBe(asked + 1);

    // The same setting again, on a Windows that is in English this time.
    h.state.system = 'en';
    h.emit(settings('system'));
    await settle();
    expect(h.seen.languages).toEqual(['tr', 'en', 'tr', 'en']);
    expect(h.state.languageCalls).toBe(asked + 2);
  });

  it('follows the motion setting on every event', async () => {
    const h = harness();
    await startSync(h.source, h.target);
    h.emit(settings('tr', true));
    h.emit(settings('tr', false));
    expect(h.seen.motion).toEqual([false, true, false]);
  });

  it('drops a slow answer when a newer event has arrived', async () => {
    const h = harness({ system: 'tr' });
    await startSync(h.source, h.target);

    const slow = deferred<UiLanguage>();
    h.source.resolvedLanguage = () => slow.promise;
    h.emit(settings('system'));
    // The user picks English before the answer for "system" comes back.
    h.emit(settings('en'));
    slow.resolve('tr');
    await settle();
    expect(h.seen.languages.at(-1)).toBe('en');
  });

  it('keeps only the last of two slow answers, whatever order they arrive in', async () => {
    const h = harness({ system: 'tr' });
    await startSync(h.source, h.target);
    const before = h.seen.languages.length;

    const first = deferred<UiLanguage>();
    const second = deferred<UiLanguage>();
    const answers = [first, second];
    h.source.resolvedLanguage = () => {
      const next = answers.shift();
      if (!next) throw new Error('asked more often than expected');
      return next.promise;
    };
    h.emit(settings('system'));
    h.emit(settings('system'));
    second.resolve('en');
    await settle();
    first.resolve('tr');
    await settle();
    expect(h.seen.languages.slice(before)).toEqual(['en']);
  });

  it('lets an event that arrives during start-up win over the first answers', async () => {
    const h = harness({ system: 'tr', initial: settings('system', false) });
    const info = deferred<UiLanguage>();
    const saved = deferred<Settings>();
    h.source.resolvedLanguage = () => info.promise;
    h.source.settings = () => saved.promise;

    const started = startSync(h.source, h.target);
    await settle();
    h.emit(settings('en', true));
    info.resolve('tr');
    saved.resolve(settings('system', false));
    await started;
    expect(h.seen.languages).toEqual(['en']);
    expect(h.seen.motion).toEqual([true]);
  });

  it('reports a failure and still resolves', async () => {
    const h = harness();
    h.source.resolvedLanguage = async () => {
      throw { code: 'internal', message: 'no lab handler for the command `app_info`' };
    };
    h.source.settings = async () => {
      throw new Error('settings file is locked');
    };
    await expect(startSync(h.source, h.target)).resolves.toBeTypeOf('function');
    expect(h.seen.languages).toEqual([]);
    expect(h.seen.motion).toEqual([]);
    expect(h.seen.problems).toHaveLength(2);
    expect(h.seen.problems.join('\n')).toContain('app_info');
    expect(h.seen.problems.join('\n')).toContain('settings file is locked');
  });

  it('still starts when it cannot listen for changes', async () => {
    const h = harness({ system: 'en' });
    h.source.onSettings = async () => {
      throw new Error('no event channel');
    };
    await startSync(h.source, h.target);
    expect(h.seen.languages).toEqual(['en']);
    expect(h.seen.problems).toHaveLength(1);
  });

  it('refuses a language it does not know', async () => {
    const h = harness();
    h.source.resolvedLanguage = async () => 'de' as UiLanguage;
    await startSync(h.source, h.target);
    expect(h.seen.languages).toEqual([]);
    expect(h.seen.problems).toHaveLength(1);
  });

  it('treats an unknown language setting as system', async () => {
    const h = harness({ system: 'en' });
    await startSync(h.source, h.target);
    h.state.system = 'tr';
    h.emit(settings('de' as Language));
    await settle();
    expect(h.seen.languages.at(-1)).toBe('tr');
  });

  it('survives a settings event that lacks the parts it reads', async () => {
    const h = harness({ system: 'tr' });
    await startSync(h.source, h.target);
    expect(() => h.emit({ version: 1 } as Settings)).not.toThrow();
    await settle();
    expect(h.seen.motion.at(-1)).toBe(false);
    expect(h.seen.languages.at(-1)).toBe('tr');
  });

  it('stops listening and applying after its stop function ran', async () => {
    const h = harness({ system: 'tr' });
    const stop = await startSync(h.source, h.target);
    const slow = deferred<UiLanguage>();
    h.source.resolvedLanguage = () => slow.promise;
    h.emit(settings('system'));

    stop();
    expect(h.state.listening).toBe(false);
    slow.resolve('en');
    await settle();
    expect(h.seen.languages).toEqual(['tr']);
  });
});
