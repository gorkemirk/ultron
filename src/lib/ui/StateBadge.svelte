<script lang="ts">
  import type { ClassValue } from 'svelte/elements';
  import { orbStateName } from '../i18n/common';
  import type { OrbState } from '../ipc/orb';

  interface Props {
    state: OrbState;
    /** `pill`: a tinted capsule. `dot`: only the coloured dot, with the name beside it if shown. */
    variant?: 'pill' | 'dot';
    /**
     * Whether the state's translated name is written out. Default: yes for a pill, no for a
     * dot. Without the text the name is still there for assistive technology and as a tooltip.
     */
    name?: boolean;
    class?: ClassValue;
  }

  // Not a local called `state`: next to the `$state` rune that only invites confusion.
  let { state: orbState, variant = 'pill', name, class: className }: Props = $props();

  const showName = $derived(name ?? variant === 'pill');
  const text = $derived(orbStateName(orbState));
</script>

<span
  class={['badge', variant, { named: showName }, className]}
  style:--badge-color="var(--color-orb-{orbState})"
  role={showName ? undefined : 'img'}
  aria-label={showName ? undefined : text}
  title={showName ? undefined : text}
>
  <span class="dot" aria-hidden="true"></span>
  {#if showName}<span class="name">{text}</span>{/if}
</span>

<style>
  .badge {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    color: var(--color-text);
    font-size: var(--text-help);
    font-weight: 500;
    line-height: 1;
    vertical-align: middle;
    white-space: nowrap;
  }

  .dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background-color: var(--badge-color);
    box-shadow: 0 0 8px color-mix(in srgb, var(--badge-color) 70%, transparent);
    transition-property: background-color, box-shadow;
    transition-duration: var(--duration-slow);
    transition-timing-function: var(--ease-out-soft);
  }

  .name {
    overflow: hidden;
    /* Room for the dot of an İ and the tail of a ş inside the clipped box. */
    padding: 3px 0;
    text-overflow: ellipsis;
  }

  .pill {
    height: 22px;
    padding: 0 9px 0 8px;
    border: 1px solid color-mix(in srgb, var(--badge-color) 32%, transparent);
    border-radius: 999px;
    background-color: color-mix(in srgb, var(--badge-color) 12%, transparent);
    /* The state's colour, lifted towards white so that it reads as text on the dark surface. */
    color: color-mix(in srgb, var(--badge-color) 72%, white);
    transition-property: background-color, border-color, color;
    transition-duration: var(--duration-slow);
    transition-timing-function: var(--ease-out-soft);
  }

  /* A pill without a name is a short capsule around the dot. */
  .pill:not(.named) {
    padding: 0 6px;
  }
</style>
