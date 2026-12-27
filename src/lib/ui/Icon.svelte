<script lang="ts">
  import type { ClassValue } from 'svelte/elements';
  import { ICONS, SLASHED, type IconName } from './icons';

  interface Props {
    name: IconName;
    /** Width and height in CSS pixels. */
    size?: number;
    /** A name for assistive technology. Without one the icon is decoration and hidden from it. */
    label?: string;
    class?: ClassValue;
  }

  let { name, size = 16, label, class: className }: Props = $props();

  // Unique per instance: the cut-out of a slashed icon is an SVG mask, found by id.
  const maskId = $props.id();

  /** The stroke stays about this many CSS pixels thick at every size: one weight everywhere. */
  const STROKE_PX = 1.4;
  const SLASH = 'M4 4l16 16';

  const paths = $derived(ICONS[name]);
  const stroke = $derived((STROKE_PX * 24) / size);
</script>

<svg
  class={['icon', className]}
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width={stroke}
  stroke-linecap="round"
  stroke-linejoin="round"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
  focusable="false"
>
  {#if SLASHED.has(name)}
    <!-- The slash cuts a gap into the drawing, so the two never blur into each other. -->
    <mask id={maskId} maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
      <rect width="24" height="24" fill="white" stroke="none" />
      <path d={SLASH} stroke="black" stroke-width={stroke * 2.6} />
    </mask>
    <g mask="url(#{maskId})">
      {#each paths as d}
        <path {d} />
      {/each}
    </g>
    <path d={SLASH} />
  {:else}
    {#each paths as d}
      <path {d} />
    {/each}
  {/if}
</svg>

<style>
  .icon {
    display: block;
    flex: none;
  }
</style>
