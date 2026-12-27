<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';

  interface Props {
    title: string;
    /** One or two sentences under the title. */
    description?: string;
    /** Something at the right end of the title line: a small button, a StateBadge. */
    actions?: Snippet;
    /**
     * `card` (the default) frames the content and draws a hairline between Rows.
     * `plain` adds nothing, for content that brings its own shape.
     */
    variant?: 'card' | 'plain';
    /** The content: usually Rows. */
    children: Snippet;
    class?: ClassValue;
  }

  let { title, description, actions, variant = 'card', children, class: className }: Props = $props();

  const headingId = $props.id();
</script>

<section class={['section', className]} aria-labelledby={headingId}>
  <header>
    <div class="titles">
      <h2 id={headingId}>{title}</h2>
      {#if description}<p>{description}</p>{/if}
    </div>
    {#if actions}<div class="actions">{@render actions()}</div>{/if}
  </header>
  <div class={['body', variant]}>
    {@render children()}
  </div>
</section>

<style>
  .section {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }

  header {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    gap: 16px;
    padding: 0 2px;
  }

  .titles {
    min-width: 0;
  }

  h2 {
    margin: 0;
    color: var(--color-text);
    font-family: var(--font-display);
    font-size: var(--text-title);
    font-weight: 600;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  p {
    max-width: 62ch;
    margin: 2px 0 0;
    color: var(--color-dim);
    font-size: var(--text-control);
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .actions {
    display: flex;
    flex: none;
    align-items: center;
    gap: 8px;
  }

  .card {
    border: 1px solid var(--color-line);
    border-radius: var(--radius-card);
    background-color: var(--color-ink-850);
    /* A trace of light along the top edge: the card sits a little above the window. */
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.03);
  }
</style>
