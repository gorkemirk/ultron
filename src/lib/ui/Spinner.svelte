<script lang="ts">
  import type { ClassValue } from 'svelte/elements';

  interface Props {
    /** Diameter in CSS pixels. */
    size?: number;
    /**
     * What is being waited for, for assistive technology. Leave it out when something next to
     * the spinner already says so (a button that is `aria-busy`, a visible "Yükleniyor…").
     */
    label?: string;
    class?: ClassValue;
  }

  let { size = 16, label, class: className }: Props = $props();
</script>

<span
  class={['spinner', className]}
  style:width="{size}px"
  style:height="{size}px"
  role={label ? 'status' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
>
  <svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
    <circle class="track" cx="8" cy="8" r="6.25" />
    <path class="arc" d="M8 1.75a6.25 6.25 0 0 1 6.25 6.25" />
  </svg>
</span>

<style>
  .spinner {
    display: inline-block;
    flex: none;
    vertical-align: middle;
  }

  svg {
    display: block;
    width: 100%;
    height: 100%;
    /*
     * A bounded number of turns (about half a minute), not `infinite`: a window that was hidden
     * with a spinner on screen must not keep the compositor awake for ever. With calm motion
     * on, the animation ends at once and a still arc remains, which reads as "busy" as well.
     */
    animation: spinner-turn 0.9s linear 36;
  }

  .track {
    opacity: 0.18;
  }

  @keyframes spinner-turn {
    to {
      transform: rotate(360deg);
    }
  }
</style>
