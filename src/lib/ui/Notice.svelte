<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { ClassValue } from 'svelte/elements';
  import Icon from './Icon.svelte';
  import type { IconName } from './icons';

  type Kind = 'info' | 'warning' | 'error' | 'success';

  interface Props {
    kind?: Kind;
    /** A short heading in bold; the message follows under it. */
    title?: string;
    /** The message. Its text can be selected and copied. */
    children?: Snippet;
    /** Buttons that answer the message ("Yeniden dene", "Ayarları aç"). */
    actions?: Snippet;
    /**
     * How assistive technology treats it. Default: `alert` for an error (read out at once when
     * it appears), `status` for a warning (read out when the user pauses), `note` otherwise.
     */
    role?: 'alert' | 'status' | 'note';
    class?: ClassValue;
  }

  let { kind = 'info', title, children, actions, role, class: className }: Props = $props();

  const ICON: Record<Kind, IconName> = {
    info: 'info',
    warning: 'alert',
    error: 'alert',
    success: 'check',
  };
  const ROLE: Record<Kind, 'alert' | 'status' | 'note'> = {
    info: 'note',
    warning: 'status',
    error: 'alert',
    success: 'note',
  };
</script>

<div class={['notice', kind, className]} role={role ?? ROLE[kind]}>
  <span class="icon"><Icon name={ICON[kind]} size={16} /></span>
  <div class="content">
    {#if title}<div class="title">{title}</div>{/if}
    {#if children}<div class="message">{@render children()}</div>{/if}
  </div>
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</div>

<style>
  .notice {
    --tone: var(--color-accent);
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: 8px 10px;
    padding: 9px 12px;
    border: 1px solid color-mix(in srgb, var(--tone) 28%, transparent);
    border-radius: var(--radius-control);
    background-color: color-mix(in srgb, var(--tone) 8%, transparent);
    color: var(--color-text);
    font-size: var(--text-control);
    line-height: 1.45;
  }

  .warning {
    --tone: var(--color-warn);
  }

  .error {
    --tone: var(--color-danger);
  }

  .success {
    --tone: var(--color-ok);
  }

  .icon {
    flex: none;
    /* Centres the 16 px icon on the first line of text. */
    margin-top: 1.5px;
    color: var(--tone);
  }

  .content {
    /* Wide enough to stay beside the icon; the actions drop below when the room runs out. */
    flex: 1 1 180px;
    min-width: 0;
    cursor: auto;
    overflow-wrap: anywhere;
    user-select: text;
    -webkit-user-select: text;
  }

  .title {
    font-weight: 600;
  }

  .title + .message {
    color: var(--color-dim);
  }

  .actions {
    display: flex;
    flex: none;
    align-items: center;
    align-self: center;
    gap: 8px;
    margin-left: auto;
  }
</style>
