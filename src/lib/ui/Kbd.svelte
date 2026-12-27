<script lang="ts">
  import type { ClassValue } from 'svelte/elements';
  import { language } from '../i18n/language.svelte';
  import { chordKeys, keyCap, spokenChord } from './chord';

  interface Props {
    /**
     * A shortcut in the grammar of the settings (`Ctrl+Alt+Space`), or one key (`Esc`).
     * An empty string (a shortcut that is turned off) renders nothing.
     */
    chord: string;
    size?: 'sm' | 'md';
    class?: ClassValue;
  }

  let { chord, size = 'md', class: className }: Props = $props();

  const keys = $derived(chordKeys(chord));
</script>

{#if keys.length > 0}
  <kbd class={['chord', size, className]}>
    <!-- Read aloud as one phrase; the caps are for the eye (an arrow is "↑" there). -->
    <span class="spoken">{spokenChord(chord, language())}</span>
    <span class="caps" aria-hidden="true">
      {#each keys as key, index}
        {#if index > 0}<span class="plus">+</span>{/if}
        <kbd class="key">{keyCap(key, language())}</kbd>
      {/each}
    </span>
  </kbd>
{/if}

<style>
  .chord {
    position: relative;
    display: inline-flex;
    flex: none;
    font: inherit;
    vertical-align: middle;
    white-space: nowrap;
  }

  .spoken {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }

  .caps {
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }

  .key {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    min-width: 24px;
    height: 22px;
    padding: 0 6px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-key);
    background-image: linear-gradient(rgb(255 255 255 / 0.1), rgb(255 255 255 / 0.04));
    /* The dark edge under the cap is what makes it a key and not a tag. */
    box-shadow: 0 1.5px 0 rgb(0 0 0 / 0.6);
    color: var(--color-text);
    font-family: var(--font-sans);
    font-size: var(--text-caption);
    font-weight: 600;
    line-height: 1;
  }

  .plus {
    color: var(--color-faint);
    font-size: var(--text-caption);
    line-height: 1;
  }

  .sm .caps {
    gap: 3px;
  }

  .sm .key {
    min-width: 20px;
    height: 18px;
    padding: 0 4px;
    border-radius: 4px;
    font-size: 10px;
  }
</style>
