import type { UiLanguage } from '../ipc/app';
import { interpolate, placeholders, type Params } from './interpolate';
import { DEFAULT_LANGUAGE, language } from './language.svelte';

/** One language's strings: key to text. */
export type Dictionary = Readonly<Record<string, string>>;

/** The names of the `{placeholders}` in the type of a string. */
type PlaceholderOf<S extends string> = string extends S
  ? string
  : S extends `${string}{${infer Name}}${infer Rest}`
    ? Name | PlaceholderOf<Rest>
    : never;

/** What `t` takes after the key: nothing for a plain string, every placeholder's value otherwise. */
type ArgsOf<S extends string> = [PlaceholderOf<S>] extends [never]
  ? [params?: undefined]
  : string extends PlaceholderOf<S>
    ? [params?: Params]
    : [params: Readonly<Record<PlaceholderOf<S>, string | number>>];

/**
 * Looks a string up in the language the interface is in right now. Reactive in the same way as
 * `language()`: called in a template or a `$derived`, the result follows the language.
 */
export interface Translate<T extends Dictionary> {
  <K extends keyof T & string>(key: K, ...args: ArgsOf<T[K]>): string;
}

/** Keys whose Turkish and English texts do not use the same placeholders. */
export function placeholderMismatches(strings: { tr: Dictionary; en: Dictionary }): string[] {
  return Object.keys(strings.tr).filter((key) => {
    const tr = placeholders(strings.tr[key] ?? '').sort();
    const en = placeholders(strings.en[key] ?? '').sort();
    return tr.join('\n') !== en.join('\n');
  });
}

/**
 * Declares the strings of one window or component and returns the function that reads them.
 * Each window keeps its own strings in its own folder; nobody edits a shared dictionary.
 *
 * Turkish is the source: its keys are the keys `t` accepts, and its `{placeholders}` are the
 * parameters `t` asks for. English must have exactly the same keys; a missing or an extra one
 * is a type error.
 *
 * ```ts
 * export const t = defineStrings({
 *   tr: { title: 'Ayarlar', hello: 'Merhaba {name}' },
 *   en: { title: 'Settings', hello: 'Hello {name}' },
 * });
 * t('title');                  // 'Ayarlar' or 'Settings'
 * t('hello', { name: 'Ada' }); // the parameter is required, and checked
 * ```
 */
export function defineStrings<const T extends Dictionary>(strings: {
  tr: T;
  en: { readonly [K in keyof NoInfer<T>]: string };
}): Translate<T> {
  const tables: Record<UiLanguage, Dictionary> = strings;

  if (import.meta.env.DEV) {
    const broken = placeholderMismatches(tables);
    if (broken.length > 0) {
      console.warn(`i18n: Turkish and English use different placeholders in: ${broken.join(', ')}`);
    }
  }

  const translate = (key: string, params?: Params): string => {
    // The types rule a missing key out; if one gets through anyway, show something readable.
    const template = tables[language()][key] ?? tables[DEFAULT_LANGUAGE][key] ?? key;
    return params === undefined ? template : interpolate(template, params);
  };
  return translate as Translate<T>;
}
