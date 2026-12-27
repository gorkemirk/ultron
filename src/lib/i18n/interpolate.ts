/** Values that can fill a `{name}` placeholder. */
export type Params = Readonly<Record<string, string | number>>;

const PLACEHOLDER = /\{([A-Za-z_][A-Za-z0-9_]*)\}/g;

/**
 * Fills the `{name}` placeholders of a string.
 *
 * A placeholder without a value stays as it is written, braces included: a visible `{name}` gets
 * noticed and fixed, an empty gap does not. Values are inserted as they are, so a value that
 * itself contains `{x}` is not expanded again.
 */
export function interpolate(template: string, params: Params): string {
  return template.replace(PLACEHOLDER, (placeholder, name: string) => {
    // Own properties only: `{constructor}` must not find something on Object.prototype.
    if (!Object.hasOwn(params, name)) return placeholder;
    return String(params[name]);
  });
}

/** The placeholder names of a string, in order of first appearance. */
export function placeholders(template: string): string[] {
  const names = new Set<string>();
  for (const match of template.matchAll(PLACEHOLDER)) {
    const name = match[1];
    if (name !== undefined) names.add(name);
  }
  return [...names];
}
