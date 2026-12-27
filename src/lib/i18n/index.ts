/**
 * Strings in two languages. Turkish is the source and the default, English is second.
 *
 * - `initI18n()`: every window awaits it once before mounting.
 * - `defineStrings({ tr, en })`: a window's own strings; returns its `t(key, params?)`.
 * - `common(key)` and `orbStateName(state)`: the strings every window shares.
 * - `language()`: the language in use, for the rare code that needs it (number and date
 *   formats: `new Intl.DateTimeFormat(language())`).
 */
export type { UiLanguage } from '../ipc/app';
export { common, orbStateName, type CommonKey } from './common';
export { initI18n, REDUCE_MOTION_CLASS } from './init';
export { interpolate, type Params } from './interpolate';
export { DEFAULT_LANGUAGE, isUiLanguage, language, setLanguage, UI_LANGUAGES } from './language.svelte';
export { defineStrings, type Dictionary, type Translate } from './strings';
