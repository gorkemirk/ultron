<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { common, defineStrings } from '../../lib/i18n';
  import { isMuted, onMuted, setMuted } from '../../lib/ipc/app';
  import {
    getConversationHistory,
    listAccounts,
    onConfirmationClear,
    onConfirmationRequest,
    onStreamCitations,
    onStreamDelta,
    onStreamDone,
    onStreamError,
    onStreamStart,
    onStreamTool,
    openConversation,
    respondConfirmation,
    searchConversations,
    startNewConversation,
    stopConversation,
    triggerEmergencyStop,
    type ChatMessage,
    type Citation,
    type ConfirmationRequest,
    type Conversation,
    type ConversationSummary,
    type SearchHit,
    type ToolTrace,
  } from '../../lib/ipc/brain';
  import { isIpcError } from '../../lib/ipc/core';
  import { log } from '../../lib/ipc/log';
  import { currentOrbState, onOrbState, type OrbState } from '../../lib/ipc/orb';
  import { hidePanel, isPanelVisible, onPanelVisible, sendMessage } from '../../lib/ipc/panel';
  import {
    DEFAULT_PANEL_HOTKEY,
    DEFAULT_TALK_HOTKEY,
    getSettings,
    onSettings,
    openSettings,
  } from '../../lib/ipc/settings';
  import { startVoiceSession, stopVoiceSession } from '../../lib/ipc/voice';
  import { renderMarkdown } from '../../lib/markdown/render';
  import { Button, Icon, IconButton, Kbd, Notice, StateBadge, TextArea } from '../../lib/ui';

  const t = defineStrings({
    tr: {
      welcomeTitle: 'Sana nasıl yardımcı olabilirim?',
      welcomeBody: 'Konuşmak için kısayola bas ya da aşağıya yaz.',
      welcomeDisconnected: 'Başlamak için ayarlardan bir Gemini, ChatGPT veya Claude hesabı bağla.',
      connectCta: 'Hesap bağla',
      notConnectedTitle: 'Henüz bağlı bir hesap yok',
      notConnectedBody: 'Yanıt alabilmek için ayarlardan bir Gemini, ChatGPT veya Claude hesabı bağla.',
      placeholder: 'Bir şey yaz… (Enter gönderir, Shift+Enter yeni satır)',
      talkHint: 'Konuş',
      panelHint: 'Panel',
      startVoice: 'Sesli sohbeti başlat',
      stopVoice: 'Sesli sohbeti durdur',
      newChat: 'Yeni sohbet',
      sources: 'Kaynaklar',
      sendError: 'Mesaj gönderilemedi.',
      streaming: 'Yanıt hazırlanıyor…',
      confirmTitle: 'Onay gerekli',
      confirmTainted: 'Dış içerik okunduğu için ek onay isteniyor.',
      approve: 'Onayla',
      deny: 'Reddet',
      emergencyStop: 'Durdur (Esc×2)',
      searchPlaceholder: 'Sohbet geçmişinde ara…',
      searchEmpty: 'Eşleşen sonuç bulunamadı.',
      searchToggle: 'Geçmişte ara',
      recent: 'Son sohbetler',
    },
    en: {
      welcomeTitle: 'How can I help?',
      welcomeBody: 'Press the talk shortcut or type below.',
      welcomeDisconnected: 'Connect a Gemini, ChatGPT or Claude account in Settings to start.',
      connectCta: 'Connect an account',
      notConnectedTitle: 'No account connected yet',
      notConnectedBody: 'Connect a Gemini, ChatGPT or Claude account in Settings to get answers.',
      placeholder: 'Type a message… (Enter to send, Shift+Enter for newline)',
      talkHint: 'Talk',
      panelHint: 'Panel',
      startVoice: 'Start voice chat',
      stopVoice: 'Stop voice chat',
      newChat: 'New chat',
      sources: 'Sources',
      sendError: 'Could not send the message.',
      streaming: 'Working on reply…',
      confirmTitle: 'Confirmation required',
      confirmTainted: 'Extra confirmation requested after reading external content.',
      approve: 'Approve',
      deny: 'Deny',
      emergencyStop: 'Emergency Stop (Esc×2)',
      searchPlaceholder: 'Search conversation history…',
      searchEmpty: 'No matching results.',
      searchToggle: 'Search history',
      recent: 'Recent chats',
    },
  });

  let orbState = $state<OrbState>('idle');
  let muted = $state(false);
  let talkChord = $state(DEFAULT_TALK_HOTKEY);
  let panelChord = $state(DEFAULT_PANEL_HOTKEY);
  let hasAccount = $state(true);
  let messages: ChatMessage[] = $state([]);
  let streamingId: string | null = $state(null);
  let streamingText = $state('');
  let streamingCitations: Citation[] = $state([]);
  let streamingTools: ToolTrace[] = $state([]);
  let pendingConfirmation: ConfirmationRequest | null = $state(null);
  let draft = $state('');
  let sending = $state(false);
  let notConnected = $state(false);
  let errorText = $state<string | null>(null);
  let showSearch = $state(false);
  let searchQuery = $state('');
  let searchHits: SearchHit[] = $state([]);
  let recent: ConversationSummary[] = $state([]);
  let composer: TextArea | undefined = $state();
  let scroller: HTMLElement | undefined = $state();
  let lastEscMs = 0;

  async function focusComposer(): Promise<void> {
    await tick();
    composer?.focus();
  }

  async function scrollToBottom(): Promise<void> {
    await tick();
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  async function refreshAccounts(): Promise<void> {
    try {
      const list = await listAccounts();
      hasAccount = list.some((a) => a.connected);
      if (hasAccount) notConnected = false;
    } catch {
      // Ignore in labs without brain handler.
    }
  }

  async function refreshHistory(): Promise<void> {
    try {
      const hist = await getConversationHistory();
      messages = hist.current.messages;
      recent = hist.recent;
    } catch {
      // Optional in labs.
    }
  }

  function upsertTool(list: ToolTrace[], trace: ToolTrace): ToolTrace[] {
    const idx = list.findIndex((item) => item.id === trace.id);
    if (idx === -1) return [...list, trace];
    const next = [...list];
    next[idx] = trace;
    return next;
  }

  onMount(() => {
    let disposed = false;
    const stops: Array<() => void> = [];
    const keep = (stop: () => void) => {
      if (disposed) stop();
      else stops.push(stop);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        const now = Date.now();
        if (now - lastEscMs < 450 && (orbState === 'acting' || orbState === 'confirm' || streamingId)) {
          lastEscMs = 0;
          void triggerEmergencyStop();
          return;
        }
        lastEscMs = now;
        if (showSearch) {
          showSearch = false;
          return;
        }
        if (!pendingConfirmation) {
          void hidePanel();
        }
      }
    };
    window.addEventListener('keydown', onKeyDown);

    void (async () => {
      keep(await onOrbState((next) => (orbState = next)));
      keep(await onMuted((next) => (muted = next)));
      keep(
        await onSettings((s) => {
          talkChord = s.hotkeys.talk;
          panelChord = s.hotkeys.panel;
        }),
      );
      keep(
        await onPanelVisible((visible) => {
          if (visible) {
            void refreshAccounts();
            void refreshHistory().then(() => scrollToBottom());
            void focusComposer();
          }
        }),
      );
      keep(
        await onStreamStart((payload) => {
          streamingId = payload.message_id;
          streamingText = '';
          streamingCitations = [];
          streamingTools = [];
          errorText = null;
          void scrollToBottom();
        }),
      );
      keep(
        await onStreamDelta((payload) => {
          if (streamingId === payload.message_id) {
            streamingText += payload.delta;
            void scrollToBottom();
          }
        }),
      );
      keep(
        await onStreamCitations((payload) => {
          if (streamingId === payload.message_id) {
            streamingCitations = payload.citations;
          }
        }),
      );
      keep(
        await onStreamTool((payload) => {
          if (streamingId === payload.message_id || !streamingId) {
            streamingTools = upsertTool(streamingTools, payload.trace);
            void scrollToBottom();
          }
        }),
      );
      keep(
        await onStreamDone((payload) => {
          if (payload.message.text.trim().length > 0 || payload.message.tools.length > 0) {
            const exists = messages.some((m) => m.id === payload.message.id);
            messages = exists
              ? messages.map((m) => (m.id === payload.message.id ? payload.message : m))
              : [...messages, payload.message];
          }
          if (streamingId === payload.message_id) {
            streamingId = null;
            streamingText = '';
            streamingCitations = [];
            streamingTools = [];
          }
          void scrollToBottom();
        }),
      );
      keep(
        await onStreamError((payload) => {
          streamingId = null;
          streamingText = '';
          streamingCitations = [];
          streamingTools = [];
          errorText = payload.message || t('sendError');
        }),
      );
      keep(
        await onConfirmationRequest((req) => {
          pendingConfirmation = req;
          void scrollToBottom();
        }),
      );
      keep(
        await onConfirmationClear((id) => {
          if (pendingConfirmation?.id === id) {
            pendingConfirmation = null;
          }
        }),
      );

      const [state, isMicMuted, settings, visible] = await Promise.all([
        currentOrbState(),
        isMuted(),
        getSettings(),
        isPanelVisible(),
      ]);
      if (disposed) return;
      orbState = state;
      muted = isMicMuted;
      talkChord = settings.hotkeys.talk;
      panelChord = settings.hotkeys.panel;

      await refreshAccounts();
      await refreshHistory();
      if (visible) {
        void focusComposer();
        void scrollToBottom();
      }
    })().catch((error: unknown) => log('error', `panel start-up: ${String(error)}`));

    return () => {
      disposed = true;
      window.removeEventListener('keydown', onKeyDown);
      for (const stop of stops) stop();
    };
  });

  async function toggleMute(): Promise<void> {
    try {
      muted = await setMuted(!muted);
    } catch (error) {
      log('error', `panel mute: ${String(error)}`);
    }
  }

  const voiceActive = $derived(orbState === 'listening' || orbState === 'speaking');
  const isActing = $derived(orbState === 'acting' || orbState === 'confirm');

  async function toggleVoice(): Promise<void> {
    errorText = null;
    try {
      if (voiceActive) {
        await stopVoiceSession();
      } else {
        await startVoiceSession();
      }
    } catch (error) {
      if (isIpcError(error) && error.code === 'not_connected') {
        notConnected = true;
        hasAccount = false;
      } else if (isIpcError(error) && error.message) {
        errorText = error.message;
      } else {
        errorText = String(error);
      }
    }
  }

  function show(conversation: Conversation): void {
    messages = conversation.messages;
    streamingId = null;
    streamingText = '';
    streamingCitations = [];
    streamingTools = [];
    errorText = null;
    showSearch = false;
    searchQuery = '';
    searchHits = [];
    void focusComposer();
    void scrollToBottom();
  }

  async function newChat(): Promise<void> {
    try {
      show(await startNewConversation());
    } catch (error) {
      log('error', `panel new chat: ${String(error)}`);
    }
  }

  async function openChat(id: string): Promise<void> {
    try {
      show(await openConversation(id));
    } catch (error) {
      errorText = isIpcError(error) ? error.message : t('sendError');
    }
  }

  async function handleConfirm(approved: boolean): Promise<void> {
    if (!pendingConfirmation) return;
    const req = pendingConfirmation;
    try {
      await respondConfirmation(req.id, approved);
      pendingConfirmation = null;
    } catch (error) {
      errorText = isIpcError(error) ? error.message : String(error);
    }
  }

  async function runSearch(): Promise<void> {
    const q = searchQuery.trim();
    if (!q) {
      searchHits = [];
      return;
    }
    try {
      searchHits = await searchConversations(q);
    } catch (error) {
      log('warn', `search: ${String(error)}`);
    }
  }

  async function submit(): Promise<void> {
    const text = draft.trim();
    if (!text || sending || streamingId) return;
    sending = true;
    errorText = null;
    try {
      const userMsg = await sendMessage(text);
      if (userMsg) {
        messages = [...messages, userMsg];
      }
      draft = '';
      notConnected = false;
      void scrollToBottom();
    } catch (error) {
      if (isIpcError(error) && error.code === 'not_connected') {
        notConnected = true;
        hasAccount = false;
      } else if (isIpcError(error) && error.message) {
        errorText = error.message;
      } else {
        errorText = t('sendError');
        log('error', `panel send: ${String(error)}`);
      }
    } finally {
      sending = false;
      void focusComposer();
    }
  }

  function onComposerKeydown(event: KeyboardEvent): void {
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      void submit();
    }
  }
</script>

<div class="panel">
  <header class="topbar" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <span class="title">{common('appName')}</span>
      <StateBadge state={orbState} />
    </div>
    <div class="actions">
      {#if isActing}
        <Button variant="danger" size="sm" onclick={() => void triggerEmergencyStop()}>
          {t('emergencyStop')}
        </Button>
      {/if}
      <IconButton
        icon="search"
        label={t('searchToggle')}
        pressed={showSearch}
        size="sm"
        onclick={() => {
          showSearch = !showSearch;
          if (!showSearch) {
            searchQuery = '';
            searchHits = [];
          }
        }}
      />
      {#if messages.length > 0}
        <IconButton icon="plus" label={t('newChat')} size="sm" onclick={() => void newChat()} />
      {/if}
      <IconButton
        icon={muted ? 'mic-off' : 'mic'}
        label={muted ? common('unmuteMic') : common('muteMic')}
        pressed={muted}
        size="sm"
        onclick={toggleMute}
      />
      <IconButton
        icon="settings"
        label={common('openSettings')}
        size="sm"
        onclick={() => void openSettings(hasAccount ? undefined : 'accounts')}
      />
      <IconButton
        icon="close"
        label={common('close')}
        size="sm"
        onclick={() => void hidePanel()}
      />
    </div>
  </header>

  {#if showSearch}
    <div class="search-bar">
      <input
        class="search-input"
        type="search"
        bind:value={searchQuery}
        placeholder={t('searchPlaceholder')}
        oninput={() => void runSearch()}
      />
      {#if searchQuery.trim().length > 0}
        <div class="search-results scroll-area">
          {#if searchHits.length === 0}
            <p class="search-empty">{t('searchEmpty')}</p>
          {:else}
            {#each searchHits as hit (hit.message_id)}
              <button type="button" class="search-hit" onclick={() => void openChat(hit.conversation_id)}>
                <div class="search-hit-title">{hit.conversation_title}</div>
                <div class="search-hit-snippet">{hit.snippet}</div>
              </button>
            {/each}
          {/if}
        </div>
      {:else if recent.length > 0}
        <div class="search-results scroll-area" aria-label={t('recent')}>
          {#each recent as chat (chat.id)}
            <button type="button" class="search-hit" onclick={() => void openChat(chat.id)}>
              <div class="search-hit-title">{chat.title}</div>
            </button>
          {/each}
        </div>
      {/if}
    </div>
  {/if}

  <main class="body scroll-area" bind:this={scroller}>
    {#if messages.length === 0 && !streamingId}
      <div class="empty">
        <div class="emblem" aria-hidden="true">
          <Icon name="sparkles" size={24} />
        </div>
        <h1>{t('welcomeTitle')}</h1>
        <p class="subtitle">{hasAccount ? t('welcomeBody') : t('welcomeDisconnected')}</p>

        {#if notConnected || !hasAccount}
          <Notice kind="info" title={t('notConnectedTitle')} class="w-full">
            {t('notConnectedBody')}
            {#snippet actions()}
              <Button variant="primary" size="sm" onclick={() => void openSettings('accounts')}>
                {t('connectCta')}
              </Button>
            {/snippet}
          </Notice>
        {/if}

        <div class="hints">
          {#if talkChord}
            <span class="hint">
              <span class="hint-label">{t('talkHint')}</span>
              <Kbd chord={talkChord} size="sm" />
            </span>
          {/if}
          {#if panelChord}
            <span class="hint">
              <span class="hint-label">{t('panelHint')}</span>
              <Kbd chord={panelChord} size="sm" />
            </span>
          {/if}
        </div>
      </div>
    {:else}
      <div class="messages">
        {#each messages as msg (msg.id)}
          <article class={['msg', msg.role]}>
            {#if msg.role === 'user'}
              <div class="bubble user-bubble selectable">{msg.text}</div>
            {:else}
              <div class="bubble assistant-bubble selectable">
                {#if msg.tools.length > 0}
                  <div class="tool-list">
                    {#each msg.tools as tool (tool.id)}
                      <div class={['tool-pill', tool.status]}>
                        <span class="tool-dot"></span>
                        <span class="tool-summary">{tool.summary}</span>
                      </div>
                    {/each}
                  </div>
                {/if}
                {#if msg.cards && msg.cards.length > 0}
                  <div class="card-stack">
                    {#each msg.cards as card, ci (ci)}
                      {#if card.kind === 'metrics'}
                        <div class="metrics-card">
                          <div class="metrics-head">
                            <span class="metrics-title">{card.title}</span>
                            {#if card.subtitle}
                              <span class="metrics-sub">{card.subtitle}</span>
                            {/if}
                          </div>
                          <div class="metrics-grid">
                            {#each card.items as tile (tile.label)}
                              <div class="metric-tile">
                                <span class="metric-label">{tile.label}</span>
                                <span class="metric-val">
                                  {tile.value}{#if tile.unit}<span class="metric-unit">{tile.unit}</span>{/if}
                                </span>
                              </div>
                            {/each}
                          </div>
                        </div>
                      {:else if card.kind === 'article'}
                        <a
                          class="article-card"
                          href={card.url}
                          target="_blank"
                          rel="noopener noreferrer"
                        >
                          <div class="article-meta">
                            <span class="article-source">{card.source}</span>
                            {#if card.published}
                              <span class="article-time">{card.published}</span>
                            {/if}
                            <span class="article-ext"><Icon name="external" size={12} /></span>
                          </div>
                          <div class="article-title">{card.title}</div>
                          {#if card.snippet}
                            <div class="article-snippet">{card.snippet}</div>
                          {/if}
                        </a>
                      {/if}
                    {/each}
                  </div>
                {/if}
                {#if msg.text.trim().length > 0 && !(msg.cards && msg.cards.length > 0)}
                  <!-- eslint-disable-next-line svelte/no-at-html-tags -->
                  <div class="markdown">{@html renderMarkdown(msg.text)}</div>
                {/if}
                {#if msg.citations.length > 0 && !(msg.cards && msg.cards.length > 0)}
                  <div class="citations" aria-label={t('sources')}>
                    {#each msg.citations as cite (cite.url)}
                      <a
                        class="citation-chip"
                        href={cite.url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <Icon name="external" size={12} />
                        <span>{cite.title}</span>
                      </a>
                    {/each}
                  </div>
                {/if}
              </div>
            {/if}
          </article>
        {/each}

        {#if streamingId || streamingTools.length > 0}
          <article class="msg assistant">
            <div class="bubble assistant-bubble selectable">
              {#if streamingTools.length > 0}
                <div class="tool-list">
                  {#each streamingTools as tool (tool.id)}
                    <div class={['tool-pill', tool.status]}>
                      <span class="tool-dot"></span>
                      <span class="tool-summary">{tool.summary}</span>
                    </div>
                  {/each}
                </div>
              {/if}
              {#if streamingText}
                <!-- eslint-disable-next-line svelte/no-at-html-tags -->
                <div class="markdown">{@html renderMarkdown(streamingText)}</div>
              {:else if streamingId}
                <span class="thinking-hint">{t('streaming')}</span>
              {/if}
              {#if streamingCitations.length > 0}
                <div class="citations" aria-label={t('sources')}>
                  {#each streamingCitations as cite (cite.url)}
                    <a
                      class="citation-chip"
                      href={cite.url}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      <Icon name="external" size={12} />
                      <span>{cite.title}</span>
                    </a>
                  {/each}
                </div>
              {/if}
            </div>
          </article>
        {/if}
      </div>
    {/if}

    {#if errorText}
      <div class="mt-3">
        <Notice kind="error">{errorText}</Notice>
      </div>
    {/if}
  </main>

  {#if pendingConfirmation}
    <div class="confirm-dock">
      <div class="confirm-card" role="alertdialog" aria-label={t('confirmTitle')}>
        <div class="confirm-head">
          <span class="confirm-badge">{pendingConfirmation.tier.toUpperCase()}</span>
          <strong>{t('confirmTitle')}</strong>
        </div>
        <p class="confirm-summary">{pendingConfirmation.summary}</p>
        {#if pendingConfirmation.tainted}
          <p class="confirm-tainted">{t('confirmTainted')}</p>
        {/if}
        <pre class="confirm-details">{pendingConfirmation.details}</pre>
        <div class="confirm-actions">
          <Button variant="primary" size="sm" onclick={() => void handleConfirm(true)}>
            {t('approve')}
          </Button>
          <Button variant="danger" size="sm" onclick={() => void handleConfirm(false)}>
            {t('deny')}
          </Button>
        </div>
      </div>
    </div>
  {/if}

  <footer class="composer-wrap">
    <div class="composer">
      <TextArea
        bind:this={composer}
        bind:value={draft}
        variant="bare"
        minRows={1}
        maxRows={5}
        placeholder={t('placeholder')}
        label={t('placeholder')}
        disabled={sending}
        onkeydown={onComposerKeydown}
        class="flex-1"
      />
      <IconButton
        icon={voiceActive ? 'stop' : 'mic'}
        label={voiceActive ? t('stopVoice') : t('startVoice')}
        variant={voiceActive ? 'danger' : 'secondary'}
        size="sm"
        pressed={voiceActive}
        onclick={() => void toggleVoice()}
      />
      {#if streamingId}
        <IconButton
          icon="stop"
          label={common('stop')}
          variant="danger"
          size="sm"
          onclick={() => void stopConversation()}
        />
      {:else}
        <IconButton
          icon="send"
          label={common('send')}
          variant="primary"
          size="sm"
          loading={sending}
          disabled={draft.trim().length === 0}
          onclick={() => void submit()}
        />
      {/if}
    </div>
  </footer>
</div>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    height: 100%;
    border: 1px solid var(--color-line-strong);
    background: var(--color-ink-900);
  }

  .topbar {
    display: flex;
    flex: none;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px 10px 16px;
    border-bottom: 1px solid var(--color-line);
    background: var(--color-ink-850);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .title {
    font-family: var(--font-display);
    font-size: var(--text-title);
    font-weight: 600;
    letter-spacing: -0.01em;
  }

  .actions {
    display: flex;
    flex: none;
    align-items: center;
    gap: 4px;
  }

  .search-bar {
    padding: 8px 12px;
    border-bottom: 1px solid var(--color-line);
    background: var(--color-ink-950);
  }

  .search-input {
    width: 100%;
    padding: 6px 10px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    background: var(--color-ink-900);
    color: var(--color-text);
    font-size: var(--text-control);
  }

  .search-results {
    max-height: 180px;
    margin-top: 8px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .search-hit {
    display: block;
    width: 100%;
    text-align: left;
    cursor: pointer;
    padding: 6px 8px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: var(--color-ink-900);
  }

  .search-hit:hover,
  .search-hit:focus-visible {
    border-color: rgb(79 216 255 / 0.45);
  }

  .search-hit-title {
    font-size: var(--text-caption);
    font-weight: 600;
    color: var(--color-accent);
  }

  .search-hit-snippet {
    font-size: var(--text-caption);
    color: var(--color-dim);
  }

  .search-empty {
    margin: 4px 0;
    font-size: var(--text-caption);
    color: var(--color-dim);
  }

  .body {
    display: flex;
    flex: 1;
    flex-direction: column;
    padding: 16px;
    min-height: 0;
  }

  .confirm-dock {
    flex: none;
    padding: 10px 12px 0;
    border-top: 1px solid var(--color-warn);
    background: var(--color-ink-900);
  }

  .confirm-card {
    margin-bottom: 10px;
    padding: 12px 14px;
    border: 1px solid var(--color-warn);
    border-radius: var(--radius-card);
    background: rgb(255 190 64 / 0.12);
  }

  .confirm-head {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
    font-size: var(--text-control);
  }

  .confirm-badge {
    padding: 2px 6px;
    border-radius: 4px;
    background: var(--color-warn);
    color: var(--color-ink-950);
    font-size: 11px;
    font-weight: 700;
  }

  .confirm-summary {
    margin: 0 0 6px;
    font-size: var(--text-body);
    font-weight: 500;
  }

  .confirm-tainted {
    margin: 0 0 6px;
    color: var(--color-warn);
    font-size: var(--text-caption);
  }

  .confirm-details {
    max-height: 96px;
    overflow: auto;
    margin: 0 0 10px;
    padding: 6px 8px;
    border-radius: var(--radius-control);
    background: var(--color-ink-950);
    font-family: var(--font-mono);
    font-size: 11px;
    color: var(--color-dim);
    white-space: pre-wrap;
    word-break: break-all;
  }

  .confirm-actions {
    display: flex;
    gap: 8px;
  }

  .empty {
    display: flex;
    flex: 1;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    max-width: 400px;
    margin: 0 auto;
    text-align: center;
  }

  .emblem {
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    border: 1px solid rgb(79 216 255 / 0.25);
    border-radius: 50%;
    background: radial-gradient(circle, rgb(79 216 255 / 0.16), transparent 72%);
    color: var(--color-accent);
  }

  h1 {
    margin: 0;
    font-family: var(--font-display);
    font-size: var(--text-heading);
    font-weight: 600;
  }

  .subtitle {
    margin: 0;
    color: var(--color-dim);
    font-size: var(--text-control);
  }

  .hints {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 12px 18px;
    margin-top: 8px;
  }

  .hint {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--color-faint);
    font-size: var(--text-help);
  }

  .messages {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .msg {
    display: flex;
    flex-direction: column;
  }

  .msg.user {
    align-items: flex-end;
  }

  .msg.assistant {
    align-items: flex-start;
  }

  .bubble {
    max-width: 92%;
    padding: 10px 14px;
    border-radius: var(--radius-card);
    font-size: var(--text-body);
    line-height: 1.5;
    overflow-wrap: anywhere;
  }

  .user-bubble {
    border: 1px solid rgb(79 216 255 / 0.24);
    background: rgb(79 216 255 / 0.12);
    color: var(--color-text);
    white-space: pre-wrap;
  }

  .assistant-bubble {
    width: 100%;
    border: 1px solid var(--color-line);
    background: var(--color-ink-850);
    color: var(--color-text);
  }

  .tool-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-bottom: 8px;
  }

  .tool-pill {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 9px;
    border: 1px solid var(--color-line-strong);
    border-radius: 999px;
    background: var(--color-ink-900);
    color: var(--color-dim);
    font-size: var(--text-caption);
  }

  .tool-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--color-accent);
  }

  .tool-pill.done .tool-dot {
    background: var(--color-ok);
  }

  .tool-pill.waiting_confirm .tool-dot {
    background: var(--color-warn);
  }

  .tool-pill.denied .tool-dot,
  .tool-pill.failed .tool-dot {
    background: var(--color-danger);
  }

  .thinking-hint {
    color: var(--color-dim);
    font-size: var(--text-control);
  }

  .markdown :global(p) {
    margin: 0 0 8px;
  }
  .markdown :global(p:last-child) {
    margin-bottom: 0;
  }
  .markdown :global(h3),
  .markdown :global(h4),
  .markdown :global(h5) {
    margin: 10px 0 6px;
    font-family: var(--font-display);
    font-weight: 600;
  }
  .markdown :global(ul),
  .markdown :global(ol) {
    margin: 4px 0 8px;
    padding-left: 20px;
  }
  .markdown :global(code) {
    padding: 1px 5px;
    border-radius: 4px;
    background: var(--color-ink-950);
    font-family: var(--font-mono);
    font-size: 0.9em;
  }
  .markdown :global(pre) {
    overflow-x: auto;
    margin: 8px 0;
    padding: 10px 12px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: var(--color-ink-950);
  }
  .markdown :global(pre code) {
    padding: 0;
    background: transparent;
  }
  .markdown :global(blockquote) {
    margin: 6px 0;
    padding-left: 10px;
    border-left: 2px solid var(--color-accent);
    color: var(--color-dim);
  }

  .citations {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin-top: 10px;
    padding-top: 8px;
    border-top: 1px solid var(--color-line);
  }

  .citation-chip {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    max-width: 240px;
    padding: 3px 8px;
    border: 1px solid var(--color-line-strong);
    border-radius: 999px;
    background: var(--color-ink-900);
    color: var(--color-dim);
    font-size: var(--text-caption);
    text-decoration: none;
  }

  .citation-chip span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .citation-chip:hover {
    border-color: var(--color-accent);
    color: var(--color-text);
  }

  .card-stack {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .metrics-card {
    padding: 12px;
    border: 1px solid rgb(79 216 255 / 0.28);
    border-radius: var(--radius-card);
    background: linear-gradient(180deg, rgb(79 216 255 / 0.1), rgb(11 13 20 / 0.72));
    box-shadow: 0 4px 18px rgb(0 0 0 / 0.25);
  }

  .metrics-head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
    margin-bottom: 10px;
  }

  .metrics-title {
    font-family: var(--font-display);
    font-size: var(--text-control);
    font-weight: 600;
    color: var(--color-accent);
  }

  .metrics-sub {
    font-size: 11px;
    color: var(--color-faint);
  }

  .metrics-grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
  }

  .metric-tile {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8px 10px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: rgb(11 13 20 / 0.75);
  }

  .metric-label {
    font-size: 11px;
    color: var(--color-dim);
    letter-spacing: 0.03em;
  }

  .metric-val {
    font-family: var(--font-display);
    font-size: 18px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    color: var(--color-text);
  }

  .metric-unit {
    margin-left: 3px;
    font-size: 13px;
    color: var(--color-accent);
  }

  .article-card {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 10px 12px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: var(--color-ink-900);
    color: var(--color-text);
    text-decoration: none;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft),
      transform var(--duration-fast) var(--ease-out-soft);
  }

  .article-card:hover {
    border-color: rgb(79 216 255 / 0.55);
    background: var(--color-ink-800);
    transform: translateY(-1px);
  }

  .article-meta {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: 11px;
  }

  .article-source {
    padding: 1px 7px;
    border: 1px solid rgb(79 216 255 / 0.28);
    border-radius: 999px;
    background: rgb(79 216 255 / 0.1);
    color: var(--color-accent);
    font-weight: 500;
  }

  .article-time {
    color: var(--color-faint);
  }

  .article-ext {
    margin-left: auto;
    color: var(--color-dim);
  }

  .article-title {
    font-size: var(--text-control);
    font-weight: 500;
    line-height: 1.35;
    color: var(--color-text);
  }

  .article-snippet {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    font-size: var(--text-caption);
    line-height: 1.4;
    color: var(--color-dim);
  }

  .composer-wrap {
    flex: none;
    padding: 12px;
    border-top: 1px solid var(--color-line);
    background: var(--color-ink-850);
  }

  .composer {
    display: flex;
    align-items: flex-end;
    gap: 8px;
    padding: 8px 8px 8px 12px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-card);
    background: var(--color-ink-900);
    transition: border-color var(--duration-fast) var(--ease-out-soft);
  }

  .composer:focus-within {
    border-color: rgb(79 216 255 / 0.55);
  }
</style>
