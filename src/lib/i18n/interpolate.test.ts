import { describe, expect, it } from 'vitest';
import { interpolate, placeholders } from './interpolate';

describe('interpolate', () => {
  it('fills a placeholder', () => {
    expect(interpolate('Merhaba {name}', { name: 'Ada' })).toBe('Merhaba Ada');
  });

  it('fills every occurrence and several names', () => {
    expect(interpolate('{a} + {b} = {b} + {a}', { a: 1, b: 2 })).toBe('1 + 2 = 2 + 1');
  });

  it('turns numbers into text, zero included', () => {
    expect(interpolate('{count} ekran', { count: 0 })).toBe('0 ekran');
  });

  it('keeps Turkish letters around and inside the values', () => {
    expect(interpolate('{who} için İYİ ışık, çöğüş', { who: 'Şükrü Öğün' })).toBe(
      'Şükrü Öğün için İYİ ışık, çöğüş',
    );
  });

  it('leaves a placeholder without a value as it is written', () => {
    expect(interpolate('Merhaba {name}', {})).toBe('Merhaba {name}');
    expect(interpolate('{a} {b}', { a: 'x' })).toBe('x {b}');
  });

  it('does not expand a value a second time', () => {
    expect(interpolate('{a}', { a: '{b}', b: 'no' })).toBe('{b}');
  });

  it('ignores names that only exist on Object.prototype', () => {
    expect(interpolate('{constructor} {toString}', {})).toBe('{constructor} {toString}');
  });

  it('treats braces that are not a name as plain text', () => {
    expect(interpolate('{} { name } {1x} {a-b}', { name: 'x', a: 'y' })).toBe(
      '{} { name } {1x} {a-b}',
    );
  });

  it('accepts an empty value', () => {
    expect(interpolate('[{x}]', { x: '' })).toBe('[]');
  });
});

describe('placeholders', () => {
  it('lists each name once, in order of first appearance', () => {
    expect(placeholders('{b} {a} {b}')).toEqual(['b', 'a']);
  });

  it('finds nothing in a plain string', () => {
    expect(placeholders('Ayarları aç')).toEqual([]);
  });
});
