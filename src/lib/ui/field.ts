import { getContext, setContext } from 'svelte';

/**
 * How a control finds its name without being told: a Row publishes the ids of its label and its
 * help text, and the form controls inside it (Toggle, Segmented, Select, TextField, TextArea)
 * point `aria-labelledby` and `aria-describedby` at them. A control that gets a `label` or an
 * `aria-labelledby` of its own keeps that instead.
 */
export interface FieldContext {
  readonly labelId: string;
  /** `undefined` while the row has no help text. Read it where it is used: it can change. */
  readonly helpId: string | undefined;
}

const KEY = Symbol('ultron.ui.field');

export function provideField(context: FieldContext): void {
  setContext(KEY, context);
}

export function useField(): FieldContext | undefined {
  return getContext<FieldContext | undefined>(KEY);
}

/** The two naming attributes of a control, from its own props first and its Row second. */
export function fieldNaming(
  field: FieldContext | undefined,
  own: { label?: string | undefined; labelledby?: string | undefined; describedby?: string | undefined },
): { label: string | undefined; labelledby: string | undefined; describedby: string | undefined } {
  const named = own.label !== undefined || own.labelledby !== undefined;
  return {
    label: own.label,
    labelledby: own.labelledby ?? (named ? undefined : field?.labelId),
    describedby: own.describedby ?? field?.helpId,
  };
}
