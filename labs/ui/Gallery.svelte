<script lang="ts">
  import { onMount } from 'svelte';
  import { common, language, orbStateName } from '../../src/lib/i18n';
  import { ORB_STATES } from '../../src/lib/ipc/orb';
  import { onSettings, type FullscreenBehavior, type Language } from '../../src/lib/ipc/settings';
  import {
    Button,
    ICON_NAMES,
    Icon,
    IconButton,
    Kbd,
    Notice,
    Row,
    Section,
    Segmented,
    Select,
    Spinner,
    StateBadge,
    TextArea,
    TextField,
    Toggle,
    type SegmentedOption,
    type SelectOption,
  } from '../../src/lib/ui';
  import type { FakeApp } from './fake-app';
  import { t } from './strings';

  interface Props {
    app: FakeApp;
    /** The parts to show; empty shows all of them. */
    only: string[];
  }

  let { app, only }: Props = $props();

  const shows = (part: string): boolean => only.length === 0 || only.includes(part);

  // The two settings that the foundation itself follows. Changing them here goes the whole way
  // round: fake main process, `settings:changed`, `initI18n`, and back into every string.
  // The starting values are read once on purpose; `onSettings` below keeps them current.
  // svelte-ignore state_referenced_locally
  const start = app.settings();
  let languageSetting = $state<Language>(start.general.language);
  let calm = $state(start.overlay.reduce_motion);

  onMount(() => {
    let stop: (() => void) | undefined;
    let gone = false;
    void onSettings((settings) => {
      languageSetting = settings.general.language;
      calm = settings.overlay.reduce_motion;
    }).then((unlisten) => {
      if (gone) unlisten();
      else stop = unlisten;
    });
    return () => {
      gone = true;
      stop?.();
    };
  });

  const VARIANTS = ['primary', 'secondary', 'ghost', 'danger'] as const;
  const SURFACES = ['ink-950', 'ink-900', 'ink-850', 'ink-800', 'ink-700', 'ink-600'] as const;
  const TEXTS = ['text', 'dim', 'faint'] as const;
  const ACCENTS = ['accent', 'accent-2', 'ok', 'warn', 'danger'] as const;
  const CHORDS = [
    'Ctrl+Alt+Space',
    'Ctrl+Alt+Shift+Space',
    'Win+Shift+F12',
    'Alt+Up',
    'Ctrl+PageDown',
    'Esc',
  ];

  const languageOptions = $derived<SegmentedOption<Language>[]>([
    { value: 'system', label: common('system') },
    { value: 'tr', label: common('turkish') },
    { value: 'en', label: common('english') },
  ]);
  const languageSelect = $derived<SelectOption<Language>[]>(languageOptions);
  const fullscreenOptions = $derived<SegmentedOption<FullscreenBehavior>[]>([
    { value: 'hide', label: t('hide'), icon: 'eye-off' },
    { value: 'show', label: t('show'), icon: 'eye' },
  ]);
  const viewOptions = $derived<SegmentedOption<'list' | 'grid' | 'off'>[]>([
    { value: 'list', label: t('listView') },
    { value: 'grid', label: t('gridView') },
    { value: 'off', label: common('off'), disabled: true },
  ]);
  const monitorOptions = $derived<SelectOption[]>([
    { value: 'primary', label: t('primaryScreen') },
    { value: '1', label: t('screenN', { number: 1, width: 2560, height: 1440 }) },
    { value: '2', label: t('screenN', { number: 2, width: 1080, height: 1920 }) },
    { value: 'long', label: t('longOption') },
  ]);

  let fullscreen = $state<FullscreenBehavior>('hide');
  let view = $state<'list' | 'grid' | 'off'>('list');
  let monitor = $state('primary');
  let wide = $state('long');
  let name = $state('');
  let message = $state('');
  let composer: ReturnType<typeof TextArea> | undefined = $state();

  function saveLanguage(next: Language): void {
    app.update((settings) => {
      settings.general.language = next;
    });
  }

  function saveCalm(next: boolean): void {
    app.update((settings) => {
      settings.overlay.reduce_motion = next;
    });
  }
</script>

<div class="scroll-area h-full">
  <main class="mx-auto flex w-full max-w-[900px] flex-col gap-10 px-8 pt-8 pb-12">
    <header class="flex flex-wrap items-end justify-between gap-x-6 gap-y-4">
      <div class="min-w-0">
        <p class="text-caption font-semibold tracking-[0.16em] text-accent uppercase">Ultron</p>
        <h1 class="font-display text-heading font-semibold">{t('title')}</h1>
        <p class="text-control text-dim">{t('subtitle')}</p>
      </div>
      <div class="flex items-center gap-5">
        <Segmented
          bind:value={languageSetting}
          options={languageOptions}
          size="sm"
          label={t('languageLabel')}
          onchange={saveLanguage}
        />
        <div class="flex items-center gap-2 text-help text-dim">
          <span id="lab-calm">{t('motionLabel')}</span>
          <Toggle bind:checked={calm} aria-labelledby="lab-calm" onchange={saveCalm} />
        </div>
      </div>
    </header>

    {#if shows('tokens')}
      <section class="part" data-part="tokens">
        <h2 class="part-title">{t('partTokens')}</h2>

        <div class="spec">
          <span class="spec-label">{t('surfaces')}</span>
          <div class="spec-items">
            {#each SURFACES as surface (surface)}
              <div class="swatch">
                <div class="chip" style:background="var(--color-{surface})"></div>
                <code>{surface}</code>
              </div>
            {/each}
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('textColours')}</span>
          <div class="spec-items">
            {#each TEXTS as tone (tone)}
              <div class="swatch">
                <div class="chip type" style:color="var(--color-{tone})">Ağ</div>
                <code>{tone}</code>
              </div>
            {/each}
            <div class="swatch">
              <div class="chip lines">
                <span style:border-color="var(--color-line)"></span>
                <span style:border-color="var(--color-line-strong)"></span>
              </div>
              <code>line · line-strong</code>
            </div>
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('accents')}</span>
          <div class="spec-items">
            {#each ACCENTS as accent (accent)}
              <div class="swatch">
                <div class="chip" style:background="var(--color-{accent})"></div>
                <code>{accent}</code>
              </div>
            {/each}
            <div class="swatch">
              <div class="chip" style:background="var(--gradient-accent)"></div>
              <code>--gradient-accent</code>
            </div>
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('orbColours')}</span>
          <div class="spec-items">
            {#each ORB_STATES as orbState (orbState)}
              <div class="swatch">
                <div class="chip" style:background="var(--color-orb-{orbState})"></div>
                <code>orb-{orbState}</code>
              </div>
            {/each}
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('typeScale')}</span>
          <div class="flex min-w-0 flex-col gap-2">
            <div class="type-row">
              <code>text-heading</code>
              <span class="font-display text-heading font-semibold">{t('sampleHeading')}</span>
            </div>
            <div class="type-row">
              <code>text-title</code>
              <span class="font-display text-title font-semibold">{t('sampleTitle')}</span>
            </div>
            <div class="type-row">
              <code>text-body</code>
              <span class="text-body">{t('sampleBody')}</span>
            </div>
            <div class="type-row">
              <code>text-control</code>
              <span class="text-control">{t('sampleControl')}</span>
            </div>
            <div class="type-row">
              <code>text-help</code>
              <span class="text-help text-dim">{t('sampleHelp')}</span>
            </div>
            <div class="type-row">
              <code>text-caption</code>
              <span class="text-caption font-semibold tracking-[0.08em] text-faint">
                {t('sampleCaption')}
              </span>
            </div>
            <div class="type-row">
              <code>uppercase</code>
              <span class="text-control">
                <span class="text-dim">{t('upperNote', { lang: language() })}</span>
                <span class="uppercase">{t('sampleUpper')}</span>
              </span>
            </div>
            <div class="type-row">
              <code>font-mono</code>
              <span class="font-mono text-help text-dim">%LOCALAPPDATA%\Ultron\logs\ultron.log</span>
            </div>
            <div class="type-row">
              <code>260 px</code>
              <span class="w-[260px] rounded-control border border-line p-2 text-control [overflow-wrap:anywhere]">
                {t('longWord')}
              </span>
            </div>
          </div>
        </div>
      </section>
    {/if}

    {#if shows('buttons')}
      <section class="part" data-part="buttons">
        <h2 class="part-title">{t('partButtons')}</h2>

        {#each VARIANTS as variant (variant)}
          <div class="spec">
            <span class="spec-label"><code>{variant}</code></span>
            <div class="spec-items">
              <Button {variant}>{common('save')}</Button>
              <Button {variant} icon="sparkles">{t('connect')}</Button>
              <Button {variant} iconEnd="external">{t('openLink')}</Button>
              <Button {variant} loading>{common('save')}</Button>
              <Button {variant} disabled>{common('cancel')}</Button>
              <Button {variant} size="sm">{common('reset')}</Button>
              <Button {variant} size="sm" icon="refresh">{common('retry')}</Button>
            </div>
          </div>
        {/each}

        {#each VARIANTS as variant (variant)}
          <div class="spec">
            <span class="spec-label"><code>IconButton {variant}</code></span>
            <div class="spec-items">
              <IconButton {variant} icon="settings" label={common('settings')} />
              <IconButton {variant} icon="mic" label={common('muteMic')} />
              <IconButton {variant} icon="send" label={common('send')} />
              <IconButton {variant} icon="close" label={common('close')} />
              <IconButton {variant} icon="refresh" label={common('retry')} loading />
              <IconButton {variant} icon="copy" label={common('copy')} disabled />
              <IconButton {variant} size="sm" icon="settings" label={common('settings')} />
              <IconButton {variant} size="sm" icon="close" label={common('close')} />
              {#if variant === 'ghost' || variant === 'secondary'}
                <span class="text-help text-faint">{t('pressed')}:</span>
                <IconButton {variant} icon="mic-off" label={common('unmuteMic')} pressed={true} />
                <IconButton {variant} icon="mic" label={common('muteMic')} pressed={false} />
              {/if}
            </div>
          </div>
        {/each}
      </section>
    {/if}

    {#if shows('icons')}
      <section class="part" data-part="icons">
        <h2 class="part-title">{t('partIcons')}</h2>
        <div class="icons">
          {#each ICON_NAMES as icon (icon)}
            <div class="icon-cell">
              <Icon name={icon} size={20} />
              <code>{icon}</code>
            </div>
          {/each}
        </div>
        <div class="spec">
          <span class="spec-label"><code>12 · 14 · 16 · 20 · 24</code></span>
          <div class="spec-items text-dim">
            {#each [12, 14, 16, 20, 24] as size (size)}
              <Icon name="settings" {size} />
              <Icon name="mic-off" {size} />
              <Icon name="sparkles" {size} />
              <Icon name="keyboard" {size} />
              <Icon name="palette" {size} />
              <span class="w-3"></span>
            {/each}
          </div>
        </div>
      </section>
    {/if}

    {#if shows('controls')}
      <section class="part" data-part="controls">
        <h2 class="part-title">{t('partControls')}</h2>

        <div class="spec">
          <span class="spec-label">{t('toggles')}</span>
          <div class="spec-items">
            <Toggle checked={false} label={t('wakeWord')} />
            <Toggle checked={true} label={t('wakeWord')} />
            <Toggle checked={false} disabled label={t('wakeWord')} />
            <Toggle checked={true} disabled label={t('wakeWord')} />
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('segmented')}</span>
          <div class="spec-items">
            <Segmented value="tr" options={languageOptions} label={t('languageLabel')} />
            <Segmented bind:value={fullscreen} options={fullscreenOptions} label={t('fullscreen')} />
            <Segmented bind:value={view} options={viewOptions} label={t('variant')} />
            <Segmented value="tr" options={languageOptions} size="sm" label={t('languageLabel')} />
            <Segmented value="hide" options={fullscreenOptions} disabled label={t('fullscreen')} />
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('selects')}</span>
          <div class="spec-items">
            <Select bind:value={monitor} options={monitorOptions} label={t('screen')} />
            <Select bind:value={wide} options={monitorOptions} class="w-52" label={t('screen')} />
            <Select value="primary" options={monitorOptions} size="sm" label={t('screen')} />
            <Select value="primary" options={monitorOptions} disabled label={t('screen')} />
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('textFields')}</span>
          <div class="spec-items">
            <TextField bind:value={name} placeholder={t('namePlaceholder')} label={t('namePlaceholder')} />
            <TextField value={t('nameValue')} label={t('namePlaceholder')} />
            <TextField
              value=""
              icon="search"
              placeholder={t('searchPlaceholder')}
              label={t('searchPlaceholder')}
              class="w-56"
            />
            <TextField value="12" class="w-24" label={t('seconds')} inputmode="numeric">
              {#snippet trailing()}<span class="pr-2">{t('seconds')}</span>{/snippet}
            </TextField>
            <TextField value={t('invalidValue')} invalid mono label={t('shortcuts')} />
            <TextField value={t('nameValue')} disabled label={t('namePlaceholder')} />
            <TextField value="Ctrl+Alt+Space" mono class="w-40" label={t('shortcuts')} />
            <TextField value={t('nameValue')} size="sm" class="w-36" label={t('namePlaceholder')} />
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('textAreas')}</span>
          <div class="grid min-w-0 grid-cols-2 gap-3">
            <TextArea bind:value={message} placeholder={t('composerPlaceholder')} label={t('composerPlaceholder')} />
            <TextArea value={t('oneLine')} label={t('composerPlaceholder')} />
            <TextArea value={t('threeLines')} label={t('composerPlaceholder')} />
            <TextArea value={t('manyLines')} maxRows={4} label={t('composerPlaceholder')} />
            <TextArea value={t('oneLine')} minRows={3} invalid label={t('composerPlaceholder')} />
            <TextArea value={t('oneLine')} disabled label={t('composerPlaceholder')} />
            <div class="col-span-2 flex flex-col gap-2">
              <span class="text-help text-dim">{t('bareNote')}</span>
              <div class="composer">
                <TextArea
                  bind:this={composer}
                  value={t('threeLines')}
                  variant="bare"
                  maxRows={5}
                  placeholder={t('composerPlaceholder')}
                  label={t('composerPlaceholder')}
                  class="flex-1"
                />
                <IconButton icon="mic" label={common('muteMic')} onclick={() => composer?.focus()} />
                <IconButton variant="primary" icon="send" label={common('send')} />
              </div>
            </div>
          </div>
        </div>
      </section>
    {/if}

    {#if shows('settings')}
      <section class="part" data-part="settings">
        <h2 class="part-title">{t('partSettings')}</h2>
        <div class="flex flex-col gap-7">
          <Section title={t('general')} description={t('generalHelp')}>
            <Row label={t('language')} help={t('languageHelp')} icon="globe">
              <Select
                bind:value={languageSetting}
                options={languageSelect}
                class="w-40"
                onchange={saveLanguage}
              />
            </Row>
          </Section>

          <Section title={t('appearance')} description={t('appearanceHelp')}>
            <Row label={t('screen')} help={t('screenHelp')} icon="monitor">
              <Select bind:value={monitor} options={monitorOptions} class="w-56" />
            </Row>
            <Row label={t('fullscreen')} help={t('fullscreenHelp')} icon="eye">
              <Segmented bind:value={fullscreen} options={fullscreenOptions} />
            </Row>
            <Row label={t('calm')} help={t('calmHelp')} icon="sparkles">
              <Toggle bind:checked={calm} onchange={saveCalm} />
            </Row>
          </Section>

          <Section title={t('shortcuts')} description={t('shortcutsHelp')}>
            {#snippet actions()}
              <Button variant="ghost" size="sm" icon="refresh">{t('resetAll')}</Button>
            {/snippet}
            <Row label={t('talk')} help={t('talkHelp')} icon="mic">
              <Kbd chord="Ctrl+Alt+Space" />
              <Button size="sm">{common('change')}</Button>
            </Row>
            <Row label={t('openPanel')} help={t('openPanelHelp')} icon="keyboard">
              <Kbd chord="Ctrl+Alt+Shift+Space" />
              <Button size="sm">{common('change')}</Button>
              {#snippet below()}
                <Notice kind="warning">{t('inUse')}</Notice>
              {/snippet}
            </Row>
            <Row label={t('emergencyStop')} icon="stop">
              {#snippet help()}
                {t('emergencyStopHelp')}
              {/snippet}
              <Kbd chord="Esc" size="sm" />
              <span class="text-help text-faint">× 2</span>
            </Row>
            <Row label={common('quit')} help={t('quitHelp')} icon="power">
              <Button variant="danger">{common('quit')}</Button>
            </Row>
          </Section>
        </div>
      </section>
    {/if}

    {#if shows('status')}
      <section class="part" data-part="status">
        <h2 class="part-title">{t('partStatus')}</h2>

        <div class="spec">
          <span class="spec-label">{t('pill')}</span>
          <div class="spec-items">
            {#each ORB_STATES as orbState (orbState)}
              <StateBadge state={orbState} />
            {/each}
          </div>
        </div>
        <div class="spec">
          <span class="spec-label">{t('dotAndName')}</span>
          <div class="spec-items gap-x-5">
            {#each ORB_STATES as orbState (orbState)}
              <StateBadge state={orbState} variant="dot" name />
            {/each}
          </div>
        </div>
        <div class="spec">
          <span class="spec-label">{t('dotOnly')}</span>
          <div class="spec-items">
            {#each ORB_STATES as orbState (orbState)}
              <StateBadge state={orbState} variant="dot" />
            {/each}
            <span class="w-4"></span>
            {#each ORB_STATES as orbState (orbState)}
              <StateBadge state={orbState} name={false} />
            {/each}
          </div>
        </div>
        <div class="spec">
          <span class="spec-label">{t('keys')}</span>
          <div class="spec-items gap-x-5">
            {#each CHORDS as chord (chord)}
              <Kbd {chord} />
            {/each}
          </div>
        </div>
        <div class="spec">
          <span class="spec-label">{t('keys')} · sm</span>
          <div class="spec-items gap-x-5">
            {#each CHORDS as chord (chord)}
              <Kbd {chord} size="sm" />
            {/each}
          </div>
        </div>
      </section>
    {/if}

    {#if shows('notices')}
      <section class="part" data-part="notices">
        <h2 class="part-title">{t('partNotices')}</h2>
        <div class="flex flex-col gap-3">
          <Notice kind="info" title={t('noAccountTitle')}>
            {t('noAccount')}
            {#snippet actions()}
              <Button variant="primary" size="sm" icon="sparkles">{common('openSettings')}</Button>
            {/snippet}
          </Notice>
          <Notice kind="warning">{t('noMic')}</Notice>
          <Notice kind="error" title={t('saveFailedTitle')}>
            {t('saveFailed')}
            {#snippet actions()}
              <Button size="sm" icon="refresh">{common('retry')}</Button>
            {/snippet}
          </Notice>
          <Notice kind="success">{t('shortcutSaved')}</Notice>
          <div class="w-[300px]">
            <Notice kind="error" title={t('saveFailedTitle')}>
              {t('saveFailed')}
              {#snippet actions()}
                <Button size="sm">{common('retry')}</Button>
              {/snippet}
            </Notice>
          </div>
        </div>
      </section>
    {/if}

    {#if shows('misc')}
      <section class="part" data-part="misc">
        <h2 class="part-title">{t('partMisc')}</h2>

        <div class="spec">
          <span class="spec-label">{t('spinners')}</span>
          <div class="spec-items text-dim">
            <Spinner size={12} />
            <Spinner />
            <Spinner size={24} />
            <span class="flex items-center gap-2 text-control">
              <Spinner label={common('loading')} />
              {common('loading')}
            </span>
            <span class="flex items-center gap-2 text-control text-accent">
              <Spinner />
              {common('saving')}
            </span>
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('scrollArea')}</span>
          <div class="scroll-area h-32 w-[360px] rounded-card border border-line bg-ink-850 py-2 pl-3">
            {#each Array.from({ length: 24 }, (_, index) => index + 1) as n (n)}
              <p class="text-control text-dim">{t('line', { n })}</p>
            {/each}
          </div>
        </div>

        <div class="spec">
          <span class="spec-label">{t('selectable')}</span>
          <div class="flex min-w-0 flex-col gap-2">
            <p class="selectable max-w-[60ch] text-body">{t('selectableText')}</p>
            <p class="text-control"><a href="#top">{t('link')}</a></p>
          </div>
        </div>
      </section>
    {/if}
  </main>
</div>

<style>
  .part {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-width: 0;
  }

  .part-title {
    display: flex;
    align-items: center;
    gap: 12px;
    margin: 0;
    color: var(--color-dim);
    font-size: var(--text-caption);
    font-weight: 600;
    letter-spacing: 0.14em;
    text-transform: uppercase;
  }

  .part-title::after {
    flex: 1;
    height: 1px;
    background: var(--color-line);
    content: '';
  }

  .spec {
    display: grid;
    grid-template-columns: 128px minmax(0, 1fr);
    align-items: start;
    gap: 16px;
  }

  .spec-label {
    padding-top: 7px;
    color: var(--color-faint);
    font-size: var(--text-help);
  }

  .spec-items {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 12px;
    min-width: 0;
  }

  code {
    color: var(--color-faint);
    font-family: var(--font-mono);
    font-size: var(--text-caption);
  }

  .swatch {
    display: flex;
    flex-direction: column;
    gap: 5px;
  }

  .chip {
    width: 78px;
    height: 44px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
  }

  .chip.type {
    display: grid;
    place-items: center;
    background: var(--color-ink-850);
    font-family: var(--font-display);
    font-size: var(--text-heading);
    font-weight: 600;
  }

  .chip.lines {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 12px;
    padding: 0 10px;
    background: var(--color-ink-850);
  }

  .chip.lines span {
    border-top: 1px solid;
  }

  .type-row {
    display: grid;
    grid-template-columns: 96px minmax(0, 1fr);
    align-items: baseline;
    gap: 12px;
  }

  .icons {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(96px, 1fr));
    gap: 6px;
  }

  .icon-cell {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 12px 4px 8px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: var(--color-ink-850);
  }

  /* What a window draws around a bare TextArea: the frame, and the focus state on the frame. */
  .composer {
    display: flex;
    align-items: flex-end;
    gap: 6px;
    padding: 8px 8px 8px 14px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-card);
    background: var(--color-ink-850);
    transition:
      border-color var(--duration-base) var(--ease-out-soft),
      box-shadow var(--duration-base) var(--ease-out-soft);
  }

  .composer:focus-within {
    border-color: var(--color-focus);
    box-shadow: var(--shadow-glow);
  }
</style>
