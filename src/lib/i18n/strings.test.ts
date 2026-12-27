import { beforeEach, describe, expect, it } from 'vitest';
import { ORB_STATES } from '../ipc/orb';
import { common, orbStateName } from './common';
import { language, setLanguage } from './language.svelte';
import { defineStrings, placeholderMismatches } from './strings';

const t = defineStrings({
  tr: {
    title: 'Ayarlar',
    hello: 'Merhaba {name}',
    screens: '{count} ekran, {current}. ekran seçili',
  },
  en: {
    title: 'Settings',
    hello: 'Hello {name}',
    screens: '{count} screens, screen {current} selected',
  },
});

beforeEach(() => setLanguage('tr'));

describe('defineStrings', () => {
  it('starts in Turkish, the source language', () => {
    expect(language()).toBe('tr');
    expect(t('title')).toBe('Ayarlar');
  });

  it('follows the language without being defined again', () => {
    setLanguage('en');
    expect(t('title')).toBe('Settings');
    setLanguage('tr');
    expect(t('title')).toBe('Ayarlar');
  });

  it('fills placeholders in the language in use', () => {
    expect(t('hello', { name: 'Ada' })).toBe('Merhaba Ada');
    expect(t('screens', { count: 2, current: 1 })).toBe('2 ekran, 1. ekran seçili');
    setLanguage('en');
    expect(t('screens', { count: 2, current: 1 })).toBe('2 screens, screen 1 selected');
  });

  it('falls back to Turkish, then to the key, when the types were bypassed', () => {
    const loose = defineStrings({
      tr: { only: 'Yalnızca Türkçe' },
      en: {} as { only: string },
    });
    setLanguage('en');
    expect(loose('only')).toBe('Yalnızca Türkçe');
    expect((loose as (key: string) => string)('missing')).toBe('missing');
  });

  it('checks keys and parameters at compile time', () => {
    // These lines are the test: `npm run check` fails if any of them stops being an error.
    // @ts-expect-error unknown key
    t('nope');
    // @ts-expect-error the placeholder needs a value
    t('hello');
    // @ts-expect-error wrong parameter name
    t('hello', { nmae: 'Ada' });
    // @ts-expect-error a plain string takes no parameters
    t('title', { name: 'Ada' });
    // @ts-expect-error one of two parameters is missing
    t('screens', { count: 2 });

    defineStrings({
      tr: { a: 'A', b: 'B' },
      // @ts-expect-error a key missing from English
      en: { a: 'A' },
    });
    defineStrings({
      tr: { a: 'A' },
      // @ts-expect-error a key that Turkish does not have
      en: { a: 'A', extra: 'X' },
    });
    expect(true).toBe(true);
  });

  it('accepts a key computed from a union', () => {
    const states = defineStrings({
      tr: { state_on: 'Açık', state_off: 'Kapalı' },
      en: { state_on: 'On', state_off: 'Off' },
    });
    const which = (on: boolean): 'on' | 'off' => (on ? 'on' : 'off');
    expect(states(`state_${which(true)}`)).toBe('Açık');
    expect(states(`state_${which(false)}`)).toBe('Kapalı');
  });
});

describe('placeholderMismatches', () => {
  it('finds a translation that lost or renamed a placeholder', () => {
    expect(
      placeholderMismatches({
        tr: { a: 'Merhaba {name}', b: '{x} ve {y}', c: 'düz' },
        en: { a: 'Hello', b: '{y} and {x}', c: 'plain' },
      }),
    ).toEqual(['a']);
  });
});

describe('shared strings', () => {
  it('has the common words in both languages', () => {
    expect(common('cancel')).toBe('İptal');
    expect(common('default')).toBe('Varsayılan');
    setLanguage('en');
    expect(common('cancel')).toBe('Cancel');
    expect(common('default')).toBe('Default');
  });

  it('names every orb state in both languages', () => {
    for (const lang of ['tr', 'en'] as const) {
      setLanguage(lang);
      const names = ORB_STATES.map((state) => orbStateName(state));
      expect(names.every((name) => name.length > 0)).toBe(true);
      expect(new Set(names).size).toBe(ORB_STATES.length);
      // A state's name is a translation, never the raw identifier.
      expect(names.some((name) => (ORB_STATES as readonly string[]).includes(name))).toBe(false);
    }
  });
});
