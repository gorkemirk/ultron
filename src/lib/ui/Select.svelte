<script lang="ts" generics="T extends string">
  import type { ClassValue } from 'svelte/elements';
  import { fieldNaming, useField } from './field';
  import Icon from './Icon.svelte';
  import type { SelectOption } from './types';

  interface Props {
    /** Bindable: the `value` of the chosen option. */
    value: T;
    options: readonly SelectOption<T>[];
    disabled?: boolean;
    size?: 'sm' | 'md';
    /** The select's name when it is not inside a Row (a Row names it by itself). */
    label?: string;
    id?: string;
    'aria-labelledby'?: string;
    'aria-describedby'?: string;
    /** Called after the user chose another option, with its value. */
    onchange?: (value: T) => void;
    /** The <select> element, for `bind:element`. */
    element?: HTMLSelectElement;
    /** Lands on the outer box: give the select a width here (`class="w-56"`). */
    class?: ClassValue;
  }

  let {
    value = $bindable(),
    options,
    disabled = false,
    size = 'md',
    label,
    id,
    'aria-labelledby': labelledby,
    'aria-describedby': describedby,
    onchange,
    element = $bindable(),
    class: className,
  }: Props = $props();

  const field = useField();
  const naming = $derived(fieldNaming(field, { label, labelledby, describedby }));
</script>

<!--
  A native <select>: the list it opens is drawn by the system, so it can leave the window,
  follows the keyboard the way people know, and needs no code of ours.
-->
<span class={['select', size, { disabled }, className]}>
  <select
    bind:this={element}
    bind:value
    {id}
    {disabled}
    aria-label={naming.label}
    aria-labelledby={naming.labelledby}
    aria-describedby={naming.describedby}
    onchange={(event) => onchange?.(event.currentTarget.value as T)}
  >
    {#each options as option (option.value)}
      <option value={option.value} disabled={option.disabled}>{option.label}</option>
    {/each}
  </select>
  <span class="chevron"><Icon name="chevron-down" size={14} /></span>
</span>

<style>
  .select {
    --field-h: 32px;
    position: relative;
    display: inline-flex;
    flex: none;
    min-width: 0;
    max-width: 100%;
    height: var(--field-h);
  }

  .select.sm {
    --field-h: 26px;
  }

  select {
    width: 100%;
    min-width: 0;
    height: 100%;
    padding: 0 30px 0 10px;
    overflow: hidden;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    appearance: none;
    background-color: rgb(0 0 0 / 0.28);
    color: var(--color-text);
    font-family: inherit;
    font-size: var(--text-control);
    line-height: 1.45;
    text-overflow: ellipsis;
    white-space: nowrap;
    cursor: default;
    transition-property: background-color, border-color, box-shadow;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .sm select {
    padding: 0 26px 0 8px;
    border-radius: 7px;
    font-size: var(--text-help);
  }

  /* The list itself belongs to the system; these two colours are what it lets us choose. */
  option {
    background-color: var(--color-ink-800);
    color: var(--color-text);
  }

  /* Same weight, so the order is the priority: hover, then focus, then disabled. */
  select:hover {
    border-color: rgb(255 255 255 / 0.28);
  }

  select:focus-visible {
    border-color: var(--color-focus);
    outline: none;
    box-shadow: 0 0 0 3px rgb(79 216 255 / 0.2);
  }

  select:disabled {
    border-color: var(--color-line-strong);
  }

  .chevron {
    position: absolute;
    top: 50%;
    right: 9px;
    color: var(--color-dim);
    transform: translateY(-50%);
    pointer-events: none;
  }

  .sm .chevron {
    right: 7px;
  }

  .disabled {
    opacity: 0.4;
  }
</style>
