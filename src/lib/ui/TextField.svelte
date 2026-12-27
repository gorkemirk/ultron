<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { fieldNaming, useField } from './field';
  import Icon from './Icon.svelte';
  import type { IconName } from './icons';

  interface Props extends Omit<HTMLInputAttributes, 'value' | 'size' | 'children'> {
    /** Bindable. */
    value?: string;
    size?: 'sm' | 'md';
    /** Marks the content as wrong: a red border and `aria-invalid`. Say why in a Notice. */
    invalid?: boolean;
    /** The field's name when it is not inside a Row (a Row names it by itself). */
    label?: string;
    /** An icon inside the field, before the text. */
    icon?: IconName;
    /** Monospace text, for shortcuts, paths and keys. */
    mono?: boolean;
    /** Something inside the field after the text: a unit, a small button. */
    trailing?: Snippet;
    /** The <input> element, for `bind:element`. */
    element?: HTMLInputElement;
  }

  let {
    value = $bindable(''),
    size = 'md',
    invalid = false,
    label,
    icon,
    mono = false,
    trailing,
    disabled = false,
    type = 'text',
    // Off unless asked for: red squiggles under names, shortcuts and paths are noise.
    spellcheck = false,
    autocomplete = 'off',
    class: className,
    element = $bindable(),
    'aria-labelledby': labelledby,
    'aria-describedby': describedby,
    ...rest
  }: Props = $props();

  const field = useField();
  const naming = $derived(
    fieldNaming(field, {
      label,
      labelledby: labelledby ?? undefined,
      describedby: describedby ?? undefined,
    }),
  );

  /** Puts the keyboard focus in the field. */
  export function focus(options?: FocusOptions): void {
    element?.focus(options);
  }

  /** Selects everything in the field. */
  export function select(): void {
    element?.select();
  }
</script>

<!--
  The box carries the border, so an icon and a trailing control sit inside the same frame. It is
  a <label> so that a click anywhere in the box lands in the input.
-->
<label class={['field', size, { invalid, disabled: disabled === true, mono }, className]}>
  {#if icon}<span class="lead"><Icon name={icon} size={15} /></span>{/if}
  <input
    {...rest}
    bind:this={element}
    bind:value
    {type}
    {disabled}
    {spellcheck}
    {autocomplete}
    aria-invalid={invalid ? 'true' : undefined}
    aria-label={naming.label}
    aria-labelledby={naming.labelledby}
    aria-describedby={naming.describedby}
  />
  {#if trailing}<span class="trail">{@render trailing()}</span>{/if}
</label>

<style>
  .field {
    --field-h: 32px;
    display: inline-flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
    max-width: 100%;
    height: var(--field-h);
    padding: 0 10px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    background-color: rgb(0 0 0 / 0.28);
    color: var(--color-text);
    cursor: text;
    transition-property: background-color, border-color, box-shadow;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .field.sm {
    --field-h: 26px;
    gap: 6px;
    padding: 0 8px;
    border-radius: 7px;
  }

  input {
    flex: 1 1 auto;
    width: 100%;
    min-width: 0;
    height: 100%;
    padding: 0;
    border: 0;
    outline: none;
    background: transparent;
    color: inherit;
    font-family: inherit;
    font-size: var(--text-control);
    line-height: 1.45;
  }

  .sm input {
    font-size: var(--text-help);
  }

  .mono input {
    font-family: var(--font-mono);
    font-size: var(--text-help);
  }

  input::placeholder {
    color: var(--color-faint);
    opacity: 1;
  }

  .lead {
    flex: none;
    color: var(--color-faint);
    transition: color var(--duration-base) var(--ease-out-soft);
  }

  .trail {
    display: inline-flex;
    flex: none;
    align-items: center;
    /* A small button reaches the field's edge instead of floating in the padding. */
    margin-right: -6px;
    color: var(--color-dim);
    font-size: var(--text-help);
    cursor: default;
  }

  /*
   * From here on every rule has the same weight, so the order is the priority:
   * hover, then invalid, then focus, then disabled.
   */
  .field:hover {
    border-color: rgb(255 255 255 / 0.28);
  }

  .field.invalid {
    border-color: rgb(255 90 106 / 0.7);
  }

  /* The input has no outline of its own: the whole box lights up instead. */
  .field:focus-within {
    border-color: var(--color-focus);
    box-shadow: 0 0 0 3px rgb(79 216 255 / 0.2);
  }

  .field:focus-within .lead {
    color: var(--color-accent);
  }

  .field.invalid:focus-within {
    border-color: var(--color-danger);
    box-shadow: 0 0 0 3px rgb(255 90 106 / 0.22);
  }

  .field.disabled {
    border-color: var(--color-line-strong);
    opacity: 0.4;
    cursor: default;
  }
</style>
