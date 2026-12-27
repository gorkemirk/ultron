<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes, MouseEventHandler } from 'svelte/elements';
  import Icon from './Icon.svelte';
  import type { IconName } from './icons';
  import Spinner from './Spinner.svelte';

  interface Props extends HTMLButtonAttributes {
    /** `primary` is the one glowing thing in a view: at most one per screen. */
    variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
    size?: 'sm' | 'md';
    /**
     * Shows a spinner in place of the label and ignores clicks. The button keeps its width and
     * its keyboard focus (it is `aria-disabled`, not `disabled`).
     */
    loading?: boolean;
    /** An icon before the label. */
    icon?: IconName;
    /** An icon after the label. */
    iconEnd?: IconName;
    /** As wide as it is high, for a lone icon. IconButton sets this; prefer IconButton. */
    square?: boolean;
    /** The <button> element, for `bind:element`. */
    element?: HTMLButtonElement;
    children?: Snippet;
  }

  let {
    variant = 'secondary',
    size = 'md',
    loading = false,
    disabled = false,
    icon,
    iconEnd,
    square = false,
    type = 'button',
    class: className,
    element = $bindable(),
    onclick,
    children,
    ...rest
  }: Props = $props();

  const iconSize = $derived(size === 'sm' ? 14 : 16);

  const click: MouseEventHandler<HTMLButtonElement> = (event) => {
    if (loading) {
      // Also stops the implicit submit of a form this button belongs to.
      event.preventDefault();
      event.stopPropagation();
      return;
    }
    onclick?.(event);
  };
</script>

<button
  {...rest}
  bind:this={element}
  {type}
  class={['btn', variant, size, { square, loading }, className]}
  disabled={disabled || undefined}
  aria-disabled={loading ? 'true' : undefined}
  aria-busy={loading ? 'true' : undefined}
  onclick={click}
>
  <span class="content">
    {#if icon}<Icon name={icon} size={iconSize} />{/if}
    {#if children}<span class="label">{@render children()}</span>{/if}
    {#if iconEnd}<Icon name={iconEnd} size={iconSize} />{/if}
  </span>
  {#if loading}
    <span class="busy"><Spinner size={iconSize} /></span>
  {/if}
</button>

<style>
  .btn {
    --btn-h: 32px;
    position: relative;
    display: inline-flex;
    flex: none;
    align-items: center;
    justify-content: center;
    min-width: 0;
    height: var(--btn-h);
    padding: 0 14px;
    border: 1px solid transparent;
    border-radius: var(--radius-control);
    font-family: inherit;
    font-size: var(--text-control);
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
    cursor: default;
    transition-property: background-color, border-color, color, box-shadow, filter, opacity;
    transition-duration: var(--duration-base);
    transition-timing-function: var(--ease-out-soft);
  }

  .btn.sm {
    --btn-h: 26px;
    padding: 0 10px;
    border-radius: 7px;
    font-size: var(--text-help);
  }

  .btn.square {
    width: var(--btn-h);
    padding: 0;
  }

  .content {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    min-width: 0;
  }

  .sm .content {
    gap: 5px;
  }

  .label {
    overflow: hidden;
    /* Room for the dot of an İ and the tail of a ğ inside the clipped box. */
    padding: 3px 0;
    text-overflow: ellipsis;
  }

  .btn:focus-visible {
    outline: 2px solid var(--color-focus);
    outline-offset: 2px;
  }

  .btn:disabled {
    opacity: 0.4;
  }

  /* Loading: the label keeps its space, so the button does not change width. */
  .loading .content {
    visibility: hidden;
  }

  .busy {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
  }

  .secondary {
    border-color: var(--color-line-strong);
    background-color: rgb(255 255 255 / 0.05);
    color: var(--color-text);
  }

  .secondary:hover:not(:disabled, .loading) {
    border-color: rgb(255 255 255 / 0.26);
    background-color: rgb(255 255 255 / 0.09);
  }

  .secondary:active:not(:disabled, .loading) {
    background-color: rgb(255 255 255 / 0.03);
  }

  .ghost {
    background-color: transparent;
    color: var(--color-dim);
  }

  .ghost:hover:not(:disabled, .loading) {
    background-color: rgb(255 255 255 / 0.07);
    color: var(--color-text);
  }

  .ghost:active:not(:disabled, .loading) {
    background-color: rgb(255 255 255 / 0.04);
  }

  /*
   * A switch-like button that is on (`aria-pressed`): lit in the accent. These come after the
   * hover rules and weigh the same, so a lit button stays lit under the mouse.
   */
  .btn.ghost[aria-pressed='true'],
  .btn.secondary[aria-pressed='true'] {
    border-color: rgb(79 216 255 / 0.4);
    background-color: rgb(79 216 255 / 0.12);
    color: var(--color-accent);
  }

  .btn.ghost[aria-pressed='true']:hover:not(:disabled, .loading),
  .btn.secondary[aria-pressed='true']:hover:not(:disabled, .loading) {
    border-color: rgb(79 216 255 / 0.6);
    background-color: rgb(79 216 255 / 0.18);
  }

  .primary {
    background-image: var(--gradient-accent);
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.35);
    color: var(--color-ink-950);
  }

  .primary:hover:not(:disabled, .loading) {
    box-shadow:
      inset 0 1px 0 rgb(255 255 255 / 0.45),
      0 0 18px rgb(99 190 255 / 0.4);
    filter: brightness(1.07);
  }

  .primary:active:not(:disabled, .loading) {
    box-shadow: inset 0 1px 2px rgb(0 0 0 / 0.25);
    filter: brightness(0.93);
  }

  .danger {
    border-color: rgb(255 90 106 / 0.38);
    background-color: rgb(255 90 106 / 0.1);
    color: #ff8792;
  }

  .danger:hover:not(:disabled, .loading) {
    border-color: rgb(255 90 106 / 0.6);
    background-color: rgb(255 90 106 / 0.18);
    color: #ffa3ab;
  }

  .danger:active:not(:disabled, .loading) {
    background-color: rgb(255 90 106 / 0.08);
  }
</style>
