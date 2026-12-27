<script lang="ts" generics="T extends string">
  import type { ClassValue } from 'svelte/elements';
  import { fieldNaming, useField } from './field';
  import Icon from './Icon.svelte';
  import type { SegmentedOption } from './types';

  interface Props {
    /** Bindable: the `value` of the chosen option. */
    value: T;
    /** Two to four short choices; for more, or for long labels, use Select. */
    options: readonly SegmentedOption<T>[];
    disabled?: boolean;
    size?: 'sm' | 'md';
    /** The group's name when it is not inside a Row (a Row names it by itself). */
    label?: string;
    id?: string;
    'aria-labelledby'?: string;
    'aria-describedby'?: string;
    /** Called after the user chose another option, with its value. */
    onchange?: (value: T) => void;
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
    class: className,
  }: Props = $props();

  const field = useField();
  const naming = $derived(fieldNaming(field, { label, labelledby, describedby }));

  let group: HTMLDivElement | undefined = $state();

  const usable = (option: SegmentedOption<T>): boolean => !disabled && !option.disabled;

  /** The one option Tab stops at: the chosen one, or the first usable one when none is chosen. */
  const tabStop = $derived(
    options.find((option) => option.value === value && usable(option)) ?? options.find(usable),
  );

  function choose(option: SegmentedOption<T>): void {
    if (!usable(option) || option.value === value) return;
    value = option.value;
    onchange?.(option.value);
  }

  /** The usable option `step` places from `from`, wrapping around; `undefined` if there is none. */
  function neighbour(from: number, step: 1 | -1): number | undefined {
    for (let moved = 1; moved <= options.length; moved += 1) {
      const index = (from + step * moved + options.length * moved) % options.length;
      const option = options[index];
      if (option && usable(option)) return index;
    }
    return undefined;
  }

  // The keyboard model of a radio group: arrows move and choose, Home and End jump.
  function keydown(event: KeyboardEvent, index: number): void {
    let target: number | undefined;
    switch (event.key) {
      case 'ArrowRight':
      case 'ArrowDown':
        target = neighbour(index, 1);
        break;
      case 'ArrowLeft':
      case 'ArrowUp':
        target = neighbour(index, -1);
        break;
      case 'Home':
        target = neighbour(-1, 1);
        break;
      case 'End':
        target = neighbour(options.length, -1);
        break;
      default:
        return;
    }
    event.preventDefault();
    const option = target === undefined ? undefined : options[target];
    if (target === undefined || !option) return;
    choose(option);
    group?.querySelectorAll<HTMLButtonElement>('[role="radio"]')[target]?.focus();
  }
</script>

<div
  bind:this={group}
  {id}
  class={['segmented', size, className]}
  role="radiogroup"
  aria-label={naming.label}
  aria-labelledby={naming.labelledby}
  aria-describedby={naming.describedby}
  aria-disabled={disabled ? 'true' : undefined}
>
  {#each options as option, index (option.value)}
    <button
      type="button"
      role="radio"
      class="option"
      aria-checked={option.value === value}
      tabindex={option === tabStop ? 0 : -1}
      disabled={!usable(option)}
      onclick={() => choose(option)}
      onkeydown={(event) => keydown(event, index)}
    >
      {#if option.icon}<Icon name={option.icon} size={size === 'sm' ? 13 : 15} />{/if}
      <span>{option.label}</span>
    </button>
  {/each}
</div>

<style>
  .segmented {
    --seg-h: 32px;
    display: inline-flex;
    flex: none;
    gap: 2px;
    height: var(--seg-h);
    padding: 2px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background-color: rgb(0 0 0 / 0.28);
  }

  .segmented.sm {
    --seg-h: 26px;
    border-radius: 7px;
  }

  .option {
    display: inline-flex;
    flex: 1 1 auto;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 0;
    padding: 0 12px;
    border: 0;
    border-radius: 5px;
    background-color: transparent;
    color: var(--color-dim);
    font-family: inherit;
    font-size: var(--text-control);
    font-weight: 500;
    line-height: 1;
    white-space: nowrap;
    cursor: default;
    transition-property: background-color, color, box-shadow;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .sm .option {
    gap: 5px;
    padding: 0 9px;
    border-radius: 4px;
    font-size: var(--text-help);
  }

  .option:hover:not(:disabled, [aria-checked='true']) {
    background-color: rgb(255 255 255 / 0.05);
    color: var(--color-text);
  }

  .option[aria-checked='true'] {
    background-color: var(--color-ink-600);
    box-shadow:
      inset 0 0 0 1px rgb(255 255 255 / 0.1),
      inset 0 1px 0 rgb(255 255 255 / 0.08);
    color: var(--color-text);
  }

  .option:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 1px;
  }

  .option:disabled {
    opacity: 0.4;
  }
</style>
