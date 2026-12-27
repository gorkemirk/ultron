import { call, on, type Unlisten } from './core';

/** A language the interface exists in. Mirrors `UiLanguage` in crates/ultron-core. */
export type UiLanguage = 'tr' | 'en';

export interface AppInfo {
  /** For example `0.1.0`. */
  version: string;
  /** True in a development build. */
  debug: boolean;
  /** The interface language in use: the language setting, resolved against Windows. */
  language: UiLanguage;
}

/** Command `app_info`. Any window. */
export function appInfo(): Promise<AppInfo> {
  return call<AppInfo>('app_info');
}

/** Command `app_quit`: closes Ultron. Panel and settings windows. */
export function quitApp(): Promise<void> {
  return call<void>('app_quit');
}

/** Command `mute_get`: whether the microphone is switched off on purpose. Any window. */
export function isMuted(): Promise<boolean> {
  return call<boolean>('mute_get');
}

/** Command `mute_set`: returns the new value. Panel and settings windows. */
export function setMuted(muted: boolean): Promise<boolean> {
  return call<boolean>('mute_set', { muted });
}

/** Event `mute:changed`, sent to every window. */
export function onMuted(handler: (muted: boolean) => void): Promise<Unlisten> {
  return on<boolean>('mute:changed', handler);
}
