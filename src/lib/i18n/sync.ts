import type { UiLanguage } from '../ipc/app';
import type { Unlisten } from '../ipc/core';
import type { Settings } from '../ipc/settings';
import { isUiLanguage } from './language.svelte';

/** Where the language and the calm-motion preference come from: the main process, or a fake. */
export interface SyncSource {
  /** The interface language as the main process resolved it (`appInfo().language`). */
  resolvedLanguage(): Promise<UiLanguage>;
  settings(): Promise<Settings>;
  onSettings(handler: (settings: Settings) => void): Promise<Unlisten>;
}

/** What follows them: the reactive language, the attributes of the <html> element, the log. */
export interface SyncTarget {
  language(language: UiLanguage): void;
  reduceMotion(reduce: boolean): void;
  /** Something could not be read. English, for the log; the window keeps what it had. */
  problem(message: string): void;
}

function describe(reason: unknown): string {
  if (reason instanceof Error) return reason.message;
  if (typeof reason === 'object' && reason !== null && 'message' in reason) {
    return String(reason.message);
  }
  return String(reason);
}

/**
 * Applies the current language and motion preference to `target`, then keeps them current.
 * Resolves once the first values are applied or have failed; never rejects.
 *
 * The rule for the language: `settings.general.language` is `tr` or `en`, or it is `system`, and
 * then only the main process knows the answer (it asks Windows), so we ask it again.
 */
export async function startSync(source: SyncSource, target: SyncTarget): Promise<Unlisten> {
  // Counts every settings event. An answer that took a while (asking for the system language)
  // is dropped when a newer event has arrived in the meantime, so the last change always wins.
  let events = 0;
  let stopped = false;

  const askLanguage = async (asked: number): Promise<void> => {
    try {
      const resolved = await source.resolvedLanguage();
      if (stopped || asked !== events) return;
      if (isUiLanguage(resolved)) target.language(resolved);
      else target.problem(`unknown interface language: ${JSON.stringify(resolved)}`);
    } catch (reason) {
      if (!stopped) target.problem(`could not read the interface language: ${describe(reason)}`);
    }
  };

  const apply = (settings: Settings): void => {
    if (stopped) return;
    events += 1;
    target.reduceMotion(settings.overlay?.reduce_motion === true);
    const wanted: unknown = settings.general?.language;
    if (isUiLanguage(wanted)) target.language(wanted);
    else void askLanguage(events);
  };

  let unlisten: Unlisten = () => {};
  try {
    // Listen before asking, so a change in between cannot be missed.
    unlisten = await source.onSettings(apply);
  } catch (reason) {
    target.problem(`could not listen for settings changes: ${describe(reason)}`);
  }

  const before = events;
  const readMotion = async (): Promise<void> => {
    try {
      const settings = await source.settings();
      // An event that arrived while we were asking is newer than this answer.
      if (!stopped && before === events) {
        target.reduceMotion(settings.overlay?.reduce_motion === true);
      }
    } catch (reason) {
      if (!stopped) target.problem(`could not read the settings: ${describe(reason)}`);
    }
  };
  await Promise.all([askLanguage(before), readMotion()]);

  return () => {
    stopped = true;
    unlisten();
  };
}
