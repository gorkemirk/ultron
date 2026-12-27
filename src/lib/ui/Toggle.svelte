<script lang="ts">
  import type { ClassValue } from 'svelte/elements';
  import { fieldNaming, useField } from './field';

  interface Props {
    /** Bindable. */
    checked?: boolean;
    disabled?: boolean;
    /** The switch's name when it is not inside a Row (a Row names it by itself). */
    label?: string;
    id?: string;
    'aria-labelledby'?: string;
    'aria-describedby'?: string;
    /** Called after the user switched it, with the new value. */
    onchange?: (checked: boolean) => void;
    /** The <button role="switch"> element, for `bind:element`. */
    element?: HTMLButtonElement;
    class?: ClassValue;
  }

  let {
    checked = $bindable(false),
    disabled = false,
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

  function toggle(): void {
    checked = !checked;
    onchange?.(checked);
  }
</script>

<!-- A button, so Space and Enter both switch it. -->
<button
  bind:this={element}
  {id}
  type="button"
  role="switch"
  class={['toggle', className]}
  aria-checked={checked}
  aria-label={naming.label}
  aria-labelledby={naming.labelledby}
  aria-describedby={naming.describedby}
  {disabled}
  onclick={toggle}
>
  <span class="thumb"></span>
</button>

<style>
  .toggle {
    position: relative;
    display: inline-block;
    flex: none;
    width: 38px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--color-line-strong);
    border-radius: 999px;
    background-color: rgb(255 255 255 / 0.04);
    vertical-align: middle;
    cursor: default;
    transition-property: background-color, border-color, opacity;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .thumb {
    position: absolute;
    top: 3px;
    left: 3px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background-color: var(--color-dim);
    transition-property: transform, background-color, box-shadow;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .toggle[aria-checked='false']:hover:not(:disabled) {
    border-color: rgb(255 255 255 / 0.3);
  }

  .toggle[aria-checked='false']:hover:not(:disabled) .thumb {
    background-color: var(--color-text);
  }

  /* On: the track takes a little of the accent and the thumb carries the light. */
  .toggle[aria-checked='true'] {
    border-color: rgb(79 216 255 / 0.55);
    background-color: rgb(79 216 255 / 0.16);
  }

  .toggle[aria-checked='true'] .thumb {
    background-color: var(--color-accent);
    box-shadow: 0 0 10px rgb(79 216 255 / 0.6);
    transform: translateX(16px);
  }

  .toggle[aria-checked='true']:hover:not(:disabled) {
    border-color: rgb(79 216 255 / 0.85);
  }

  .toggle:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  .toggle:disabled {
    opacity: 0.4;
  }
</style>
