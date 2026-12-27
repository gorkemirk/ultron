<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';
  import { provideField } from './field';
  import Icon from './Icon.svelte';
  import type { IconName } from './icons';

  interface Props {
    /** What the setting is, in a few words. */
    label: string;
    /** What it does, in a sentence. A snippet when the text needs a link or a Kbd. */
    help?: string | Snippet;
    /** A small icon before the label. */
    icon?: IconName;
    /** The control, at the right end of the row. */
    children?: Snippet;
    /** Full-width content under the row's line: a Notice, a preview, a list. */
    below?: Snippet;
    /** Puts the control under the text instead of beside it, for a control that needs the width. */
    stacked?: boolean;
    /** Dims the text. The control inside still needs its own `disabled`. */
    disabled?: boolean;
    class?: ClassValue;
  }

  let {
    label,
    help,
    icon,
    children,
    below,
    stacked = false,
    disabled = false,
    class: className,
  }: Props = $props();

  const uid = $props.id();
  const labelId = `${uid}-label`;
  const helpId = `${uid}-help`;

  // The form control inside finds its name and description here (see field.ts).
  provideField({
    labelId,
    get helpId() {
      return help ? helpId : undefined;
    },
  });
</script>

<div class={['ui-row', { stacked, disabled }, className]}>
  <div class="line">
    {#if icon}<span class="icon"><Icon name={icon} size={18} /></span>{/if}
    <div class="text">
      <div class="label" id={labelId}>{label}</div>
      {#if help}
        <div class="help" id={helpId}>
          {#if typeof help === 'string'}{help}{:else}{@render help()}{/if}
        </div>
      {/if}
    </div>
    {#if children}<div class="control">{@render children()}</div>{/if}
  </div>
  {#if below}<div class="below">{@render below()}</div>{/if}
</div>

<style>
  .ui-row {
    padding: 12px 16px;
    border-top: 1px solid var(--color-line);
  }

  /* Hairlines only between rows, never above the first one. */
  .ui-row:first-child {
    border-top: 0;
  }

  .line {
    display: flex;
    align-items: center;
    gap: 16px;
    min-height: 32px;
  }

  .stacked .line {
    flex-direction: column;
    align-items: stretch;
    gap: 10px;
  }

  .icon {
    flex: none;
    color: var(--color-dim);
  }

  .stacked .icon {
    display: none;
  }

  .text {
    flex: 1 1 auto;
    min-width: 0;
  }

  .label {
    color: var(--color-text);
    font-size: var(--text-body);
    font-weight: 500;
    line-height: 1.4;
    overflow-wrap: anywhere;
  }

  .help {
    max-width: 58ch;
    margin-top: 1px;
    color: var(--color-dim);
    font-size: var(--text-help);
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .control {
    display: flex;
    flex: 0 1 auto;
    align-items: center;
    justify-content: flex-end;
    gap: 8px;
    min-width: 0;
    /* However wide the control, the label keeps enough room not to become a column of words. */
    max-width: 60%;
  }

  .stacked .control {
    justify-content: flex-start;
    max-width: none;
  }

  .below {
    margin-top: 10px;
  }

  .disabled .label,
  .disabled .help,
  .disabled .icon {
    opacity: 0.5;
  }
</style>
