/**
 * Turns a browser KeyboardEvent into Ultron's canonical shortcut grammar
 * (`crates/ultron-core/src/hotkey.rs`), or returns `null` when the press is not a complete
 * valid shortcut (for example a lone modifier key, Escape, or a plain letter without Ctrl/Alt/Win).
 */
export function chordFromEvent(event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>): string | null {
  const key = normalizeKey(event.code, event.key);
  if (!key) return null;

  const isFunction = /^F([1-9]|1[0-9]|2[0-4])$/.test(key);
  const hasRequiredModifier = event.ctrlKey || event.altKey || event.metaKey;
  if (!isFunction && !hasRequiredModifier) {
    return null;
  }

  const parts: string[] = [];
  if (event.ctrlKey) parts.push('Ctrl');
  if (event.altKey) parts.push('Alt');
  if (event.shiftKey) parts.push('Shift');
  if (event.metaKey) parts.push('Win');
  parts.push(key);
  return parts.join('+');
}

function normalizeKey(code: string, key: string): string | null {
  if (/^Key([A-Z])$/.test(code)) return code.slice(3);
  if (/^Digit([0-9])$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;

  switch (code) {
    case 'Space':
      return 'Space';
    case 'Enter':
      return 'Enter';
    case 'Tab':
      return 'Tab';
    case 'Backspace':
      return 'Backspace';
    case 'Insert':
      return 'Insert';
    case 'Delete':
      return 'Delete';
    case 'Home':
      return 'Home';
    case 'End':
      return 'End';
    case 'PageUp':
      return 'PageUp';
    case 'PageDown':
      return 'PageDown';
    case 'ArrowUp':
      return 'Up';
    case 'ArrowDown':
      return 'Down';
    case 'ArrowLeft':
      return 'Left';
    case 'ArrowRight':
      return 'Right';
  }

  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(key)) return key;
  return null;
}
