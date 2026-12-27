<script lang="ts">
  import { onMount } from 'svelte';
  import { common, defineStrings } from '../../lib/i18n';
  import { appInfo, quitApp, type AppInfo } from '../../lib/ipc/app';
  import {
    getSpeechStatus,
    getUsageSummary,
    listAccounts,
    loginAntigravity,
    loginChatGptPlan,
    readMemory,
    removeAccount,
    setApiKey,
    writeMemory,
    type AccountStatus,
    type ProviderId,
    type SpeechWorkerStatus,
    type UsageSummary,
    type VoiceBackendId,
  } from '../../lib/ipc/brain';
  import { isIpcError, on } from '../../lib/ipc/core';
  import { log } from '../../lib/ipc/log';
  import { ORB_STATES, previewOrb, type OrbState } from '../../lib/ipc/orb';
  import {
    captureHotkeys,
    DEFAULT_PANEL_HOTKEY,
    DEFAULT_TALK_HOTKEY,
    getSettings,
    hotkeyStatus,
    initialSettingsSection,
    listMonitors,
    onHotkeyStatus,
    onSettings,
    onSettingsNavigate,
    saveSettings,
    SETTINGS_SECTIONS,
    type FullscreenBehavior,
    type HotkeyAction,
    type HotkeyStatus,
    type Language,
    type MonitorInfo,
    type Settings,
    type SettingsSection,
  } from '../../lib/ipc/settings';
  import {
    Button,
    Icon,
    Kbd,
    Notice,
    Row,
    Section,
    Segmented,
    Select,
    StateBadge,
    TextField,
    Toggle,
    type IconName,
    type SegmentedOption,
    type SelectOption,
  } from '../../lib/ui';
  import { chordFromEvent } from './record';

  const t = defineStrings({
    tr: {
      navGeneral: 'Genel',
      navAccounts: 'Bağlantılar',
      navVoice: 'Ses & Uyandırma',
      navAppearance: 'Görünüm',
      navShortcuts: 'Kısayollar',
      navUsage: 'Kullanım',
      navAbout: 'Hakkında',
      generalTitle: 'Genel',
      generalDesc: 'Arayüz dili ve temel davranış.',
      languageLabel: 'Dil',
      languageHelp: 'Sistem seçeneği Windows dilini izler (Türkçe veya İngilizce).',
      accountsTitle: 'Yapay Zeka Hesapları',
      accountsDesc: 'Anahtarlar Windows Kimlik Bilgileri Yöneticisi’nde saklanır ve hiçbir zaman arayüze dönmez.',
      activeBrainLabel: 'Etkin beyin',
      activeBrainHelp: 'Sohbet ve görevler için varsayılan sağlayıcı.',
      geminiKeyLabel: 'Gemini API Anahtarı',
      geminiKeyHelp: 'Google AI Pro/Ultra aboneliğindeki aylık API kredisi (10 $ / 40–100 $) AI Studio’dan alınan ücretli anahtarla çalışır.',
      openaiKeyLabel: 'OpenAI API Anahtarı',
      openaiKeyHelp: 'GPT-6.1 Terra, GPT-6.2 Sol ve GPT-Live sesi için.',
      anthropicKeyLabel: 'Claude API Anahtarı',
      anthropicKeyHelp: 'Claude Sonnet 5.6 / Opus 5.6 için (Max/Ultra/Team kredileri dahil).',
      keyPlaceholder: 'Anahtarı buraya yapıştır…',
      connectedTag: 'Bağlı ({label})',
      notConnectedTag: 'Bağlı değil',
      disconnect: 'Bağlantıyı kes',
      geminiModelLabel: 'Gemini modeli',
      voiceTitle: 'Ses ve Uyandırma Kelimesi',
      voiceDesc: 'Canlı ses motoru ve eller serbest uyandırma ifadeleri.',
      voiceBackendLabel: 'Ses motoru',
      voiceBackendHelp: 'API anahtarıyla canlı ses, abonelik yollarıyla yerel kademeli ses.',
      wakeEnabledLabel: 'Uyandırma kelimesini dinle',
      wakeEnabledHelp: 'Ses, uyandırma kelimesi yakalanana kadar bilgisayardan çıkmaz.',
      wakePhrasesLabel: 'Uyandırma ifadeleri',
      wakePhrasesHelp: 'Varsayılanlar: Ultron, Hey Ultron, Ultron uyan.',
      addPhrasePlaceholder: 'Yeni ifade ekle…',
      appearanceTitle: 'Overlay ve Orb',
      appearanceDesc: 'Orb ekranın üst-ortasında kalır ve alttaki pencerelere tıklamayı engellemez.',
      monitorLabel: 'Ekran',
      monitorHelp: 'Orb’un hangi ekranda görüneceğini seç.',
      primaryAuto: 'Birincil ekran (otomatik)',
      monitorItem: 'Ekran {number} ({width}×{height})',
      monitorPrimaryTag: 'birincil',
      fullscreenLabel: 'Tam ekran uygulamalarda',
      fullscreenHelp: 'Oyun veya tam ekran video açıkken orb’un davranışı.',
      fullscreenHide: 'Gizle',
      fullscreenShow: 'Göster',
      reduceMotionLabel: 'Hareketi azalt',
      reduceMotionHelp: 'Daha sakin orb animasyonları ve anında geçişler.',
      alwaysVisibleLabel: 'Orb her zaman ekranda kalsın',
      alwaysVisibleHelp: 'Kapalıyken Ultron arka planda çalışır; yalnızca uyandırma kelimesiyle veya kısayolla görünür.',
      previewTitle: 'Orb önizleme',
      previewDesc: 'Bir duruma tıkla, gerçek orb üzerinde birkaç saniye gör.',
      previewStop: 'Önizlemeyi durdur',
      shortcutsTitle: 'Kısayollar',
      shortcutsDesc: 'Herhangi bir uygulamadan Ultron’u çağır.',
      talkLabel: 'Konuş',
      talkHelp: 'Dokun: başlat/bitir · Basılı tut: bas-konuş.',
      panelLabel: 'Paneli aç / kapat',
      panelHelp: 'Sohbet penceresini gösterir veya gizler.',
      recordingPrompt: 'Yeni kısayola bas… (Esc iptal)',
      record: 'Kaydet',
      clear: 'Kaldır',
      hotkeyOff: 'Kapalı',
      hotkeyInUse: 'Başka bir uygulama bu kısayolu kullanıyor.',
      hotkeyFailed: 'Windows bu kısayolu kabul etmedi.',
      usageTitle: 'Kullanım ve Bütçe',
      usageDesc: 'Tahmini API maliyeti yalnızca bu bilgisayarda hesaplanır.',
      todaySpendLabel: 'Bugünkü harcama',
      monthSpendLabel: 'Son 30 gün',
      todayRequestsLabel: 'Bugünkü istekler',
      dailyLimitLabel: 'Günlük harcama sınırı (USD)',
      dailyLimitHelp: '0 sınırsız demektir. Aşıldığında yeni istekler durdurulur.',
      aboutTitle: 'Hakkında',
      aboutDesc: 'Windows için yerel, gizlilik odaklı yapay zeka asistanı.',
      versionLabel: 'Sürüm',
      buildLabel: 'Derleme',
      buildDebug: 'Geliştirme',
      buildRelease: 'Sürüm',
      privacyNotice: 'Telemetri yok. Ayarlar, geçmiş ve anahtarlar yalnızca bu bilgisayarda saklanır.',
      licensesNotice:
        'Açık kaynak bileşenler: Tauri, Svelte, sherpa-onnx (Apache-2.0), Silero VAD (MIT, © Silero Team). Türkçe konuşma modeli: atasoglu/seda-v0.2-tiny, CC BY-SA 4.0, değiştirilmeden kullanılır (huggingface.co/atasoglu/seda-v0.2-tiny).',
      autostartLabel: 'Windows ile başlat',
      autostartHelp: 'Bilgisayar açıldığında Ultron sessizce tepside başlar.',
      memoryLabel: 'Ultron Belleği (memory.md)',
      memoryHelp: 'Ultron’un her sohbette hatırlamasını istediğin kişisel notlar ve tercihler.',
      memorySaved: 'Bellek kaydedildi.',
      chatgptPlanLabel: 'ChatGPT Planı ile Giriş Yap',
      chatgptPlanHelp: 'OpenAI Plus/Pro/Go planınla yerel PKCE OAuth girişi (metin ve araçlar).',
      chatgptPlanBtn: 'ChatGPT ile bağlan',
      agyLabel: 'Google ile Devam Et (Antigravity)',
      agyHelp: 'Bilgisayarında kurulu resmi Antigravity CLI (agy acp) köprüsü.',
      agyBtn: 'Antigravity ile giriş yap',
      wakeStatusListening: 'Uyandırma motoru aktif — mikrofon yerel olarak dinleniyor (seda-tiny + Silero VAD).',
      wakeStatusMissing: 'Yerel uyandırma modeli bulunamadı (%LOCALAPPDATA%\\Ultron\\models\\speech\\seda-tiny).',
      wakeStatusOff: 'Uyandırma kelimesi kapalı.',
      agyConnected: 'Google Antigravity bağlandı ve varsayılan beyin olarak seçildi.',
      agyMissing: 'Antigravity (agy.exe) bu bilgisayarda kurulu değil.',
      agyUnfinished: 'Giriş tamamlanmadı. Açılan pencerede Google hesabınla oturum açıp tekrar dene.',
      chatgptConnected: 'ChatGPT hesabın bağlandı.',
      modelBalanced: 'hızlı, önerilen',
      modelHard: 'zor işler',
      modelCheap: 'en ucuz',
      voiceLocal: 'Yerel ses (kotasız)',
      saveError: 'Ayarlar kaydedilemedi.',
      keySaved: 'Anahtar güvenle kaydedildi.',
      keyError: 'Anahtar kaydedilemedi.',
    },
    en: {
      navGeneral: 'General',
      navAccounts: 'Accounts',
      navVoice: 'Voice & Wake',
      navAppearance: 'Appearance',
      navShortcuts: 'Shortcuts',
      navUsage: 'Usage',
      navAbout: 'About',
      generalTitle: 'General',
      generalDesc: 'Interface language and basic behaviour.',
      languageLabel: 'Language',
      languageHelp: 'System follows Windows (Turkish on Turkish Windows, English elsewhere).',
      accountsTitle: 'AI Accounts',
      accountsDesc: 'Keys stay in Windows Credential Manager and never return to the UI.',
      activeBrainLabel: 'Active brain',
      activeBrainHelp: 'Default provider for chat and agent tasks.',
      geminiKeyLabel: 'Gemini API Key',
      geminiKeyHelp: 'Google AI Pro/Ultra monthly API credits ($10 / $40–$100) work via a paid AI Studio key.',
      openaiKeyLabel: 'OpenAI API Key',
      openaiKeyHelp: 'For GPT-6.1 Terra, GPT-6.2 Sol and GPT-Live voice.',
      anthropicKeyLabel: 'Claude API Key',
      anthropicKeyHelp: 'For Claude Sonnet 5.6 / Opus 5.6 (Max/Ultra/Team credits included).',
      keyPlaceholder: 'Paste API key…',
      connectedTag: 'Connected ({label})',
      notConnectedTag: 'Not connected',
      disconnect: 'Disconnect',
      geminiModelLabel: 'Gemini model',
      voiceTitle: 'Voice & Wake Word',
      voiceDesc: 'Live voice engine and hands-free wake phrases.',
      voiceBackendLabel: 'Voice engine',
      voiceBackendHelp: 'Live voice with API keys; local cascaded voice for subscription routes.',
      wakeEnabledLabel: 'Listen for wake word',
      wakeEnabledHelp: 'Audio never leaves your PC until a wake phrase is detected.',
      wakePhrasesLabel: 'Wake phrases',
      wakePhrasesHelp: 'Defaults: Ultron, Hey Ultron, Ultron uyan.',
      addPhrasePlaceholder: 'Add a wake phrase…',
      appearanceTitle: 'Overlay & Orb',
      appearanceDesc: 'The orb sits at the top centre without blocking clicks beneath it.',
      monitorLabel: 'Display',
      monitorHelp: 'Choose which monitor the orb lives on.',
      primaryAuto: 'Primary display (automatic)',
      monitorItem: 'Display {number} ({width}×{height})',
      monitorPrimaryTag: 'primary',
      fullscreenLabel: 'Over full-screen apps',
      fullscreenHelp: 'What the orb does while a game or full-screen video is in front.',
      fullscreenHide: 'Hide',
      fullscreenShow: 'Show',
      reduceMotionLabel: 'Reduce motion',
      reduceMotionHelp: 'Calmer orb animation and instant transitions.',
      alwaysVisibleLabel: 'Keep orb always visible',
      alwaysVisibleHelp: 'When off, Ultron stays hidden in the background and only appears when summoned by wake word or shortcut.',
      previewTitle: 'Orb preview',
      previewDesc: 'Click a state to see it live on the real orb for a few seconds.',
      previewStop: 'Stop preview',
      shortcutsTitle: 'Shortcuts',
      shortcutsDesc: 'Summon Ultron from any application.',
      talkLabel: 'Talk',
      talkHelp: 'Tap to toggle · Hold for push-to-talk.',
      panelLabel: 'Toggle panel',
      panelHelp: 'Shows or hides the conversation panel.',
      recordingPrompt: 'Press a shortcut… (Esc to cancel)',
      record: 'Record',
      clear: 'Clear',
      hotkeyOff: 'Off',
      hotkeyInUse: 'Another application is using this shortcut.',
      hotkeyFailed: 'Windows refused this shortcut.',
      usageTitle: 'Usage & Budget',
      usageDesc: 'Estimated API spend is tracked locally on this PC only.',
      todaySpendLabel: 'Today’s spend',
      monthSpendLabel: 'Last 30 days',
      todayRequestsLabel: 'Requests today',
      dailyLimitLabel: 'Daily spend limit (USD)',
      dailyLimitHelp: '0 means unlimited. New requests pause once reached.',
      aboutTitle: 'About',
      aboutDesc: 'A local, privacy-first AI desktop assistant for Windows.',
      versionLabel: 'Version',
      buildLabel: 'Build',
      buildDebug: 'Development',
      buildRelease: 'Release',
      privacyNotice: 'No telemetry. Settings, history and keys stay on this machine.',
      licensesNotice:
        'Open-source components: Tauri, Svelte, sherpa-onnx (Apache-2.0), Silero VAD (MIT, © Silero Team). Turkish speech model: atasoglu/seda-v0.2-tiny, CC BY-SA 4.0, used unchanged (huggingface.co/atasoglu/seda-v0.2-tiny).',
      autostartLabel: 'Start with Windows',
      autostartHelp: 'Launch Ultron silently in the system tray at sign-in.',
      memoryLabel: 'Ultron Memory (memory.md)',
      memoryHelp: 'Personal notes and preferences Ultron remembers across chats.',
      memorySaved: 'Memory saved.',
      chatgptPlanLabel: 'Sign in with ChatGPT Plan',
      chatgptPlanHelp: 'Local PKCE OAuth with your OpenAI Plus/Pro/Go plan (text & tools).',
      chatgptPlanBtn: 'Connect ChatGPT',
      agyLabel: 'Continue with Google (Antigravity)',
      agyHelp: 'Connects via official installed Antigravity CLI (agy acp).',
      agyBtn: 'Sign in with Antigravity',
      wakeStatusListening: 'Wake engine active — listening locally on microphone (seda-tiny + Silero VAD).',
      wakeStatusMissing: 'Local wake model not found (%LOCALAPPDATA%\\Ultron\\models\\speech\\seda-tiny).',
      wakeStatusOff: 'Wake word is disabled.',
      agyConnected: 'Google Antigravity is connected and set as the default brain.',
      agyMissing: 'Antigravity (agy.exe) is not installed on this PC.',
      agyUnfinished: 'Sign-in was not completed. Sign in with Google in the window that opened and try again.',
      chatgptConnected: 'Your ChatGPT account is connected.',
      modelBalanced: 'fast, recommended',
      modelHard: 'hard tasks',
      modelCheap: 'cheapest',
      voiceLocal: 'Local voice (no quota)',
      saveError: 'Could not save settings.',
      keySaved: 'API key saved securely.',
      keyError: 'Could not save API key.',
    },
  });

  const NAV_ICONS: Record<SettingsSection, IconName> = {
    general: 'globe',
    accounts: 'sparkles',
    voice: 'mic',
    appearance: 'palette',
    shortcuts: 'keyboard',
    usage: 'info',
    about: 'power',
  };

  let activeSection: SettingsSection = $state('general');
  let settings = $state<Settings | null>(null);
  let monitors: MonitorInfo[] = $state([]);
  let hotkeys: HotkeyStatus[] = $state([]);
  let accounts: AccountStatus[] = $state([]);
  let usage: UsageSummary | null = $state(null);
  let info: AppInfo | null = $state(null);
  let saveError: string | null = $state(null);
  let accountNotice: { kind: 'success' | 'error'; text: string } | null = $state(null);
  let previewing: OrbState | null = $state(null);
  let recording: HotkeyAction | null = $state(null);

  let geminiKeyInput = $state('');
  let openaiKeyInput = $state('');
  let anthropicKeyInput = $state('');
  let savingKey: ProviderId | null = $state(null);
  let newPhraseInput = $state('');
  let dailyLimitInput = $state('5');
  let memoryText = $state('');
  let memoryNotice = $state<string | null>(null);
  let speechStatus: SpeechWorkerStatus | null = $state(null);

  const AUTO_MONITOR = '__primary__';

  const languageOptions = $derived<SegmentedOption<Language>[]>([
    { value: 'system', label: common('system') },
    { value: 'tr', label: common('turkish') },
    { value: 'en', label: common('english') },
  ]);

  const fullscreenOptions = $derived<SegmentedOption<FullscreenBehavior>[]>([
    { value: 'hide', label: t('fullscreenHide') },
    { value: 'show', label: t('fullscreenShow') },
  ]);

  const brainOptions: SelectOption<ProviderId>[] = [
    { value: 'gemini', label: 'Gemini (API)' },
    { value: 'openai', label: 'OpenAI (API)' },
    { value: 'anthropic', label: 'Claude (API)' },
    { value: 'chatgpt_plan', label: 'ChatGPT Plan' },
    { value: 'antigravity', label: 'Google Antigravity' },
  ];

  const geminiModelOptions = $derived<SelectOption<string>[]>([
    { value: 'gemini-helium', label: `gemini-helium (${t('modelBalanced')})` },
    { value: 'gemini-4-neon', label: `gemini-4-neon (${t('modelHard')})` },
    { value: 'gemini-3.5-flash-lite', label: `gemini-3.5-flash-lite (${t('modelCheap')})` },
  ]);

  const voiceBackendOptions = $derived<SelectOption<VoiceBackendId>[]>([
    { value: 'gemini_live', label: 'Gemini Live (gemini-live-1)' },
    { value: 'openai_live', label: 'OpenAI Live (gpt-live-1.2)' },
    { value: 'cascaded', label: t('voiceLocal') },
  ]);

  const monitorOptions = $derived<SelectOption<string>[]>([
    { value: AUTO_MONITOR, label: t('primaryAuto') },
    ...monitors.map((m) => ({
      value: m.id,
      label:
        t('monitorItem', { number: m.number, width: m.width, height: m.height }) +
        (m.primary ? ` — ${t('monitorPrimaryTag')}` : ''),
    })),
  ]);

  const selectedMonitor = $derived(settings?.overlay.monitor ?? AUTO_MONITOR);

  function navLabel(section: SettingsSection): string {
    switch (section) {
      case 'general':
        return t('navGeneral');
      case 'accounts':
        return t('navAccounts');
      case 'voice':
        return t('navVoice');
      case 'appearance':
        return t('navAppearance');
      case 'shortcuts':
        return t('navShortcuts');
      case 'usage':
        return t('navUsage');
      case 'about':
        return t('navAbout');
    }
  }

  function accountFor(provider: ProviderId): AccountStatus | undefined {
    return accounts.find((a) => a.provider === provider);
  }

  function statusFor(action: HotkeyAction): HotkeyStatus | undefined {
    return hotkeys.find((item) => item.action === action);
  }

  const talkStatus = $derived(statusFor('talk'));
  const panelStatus = $derived(statusFor('panel'));
  const geminiAccount = $derived(accountFor('gemini'));
  const openaiAccount = $derived(accountFor('openai'));
  const anthropicAccount = $derived(accountFor('anthropic'));
  const chatgptAccount = $derived(accountFor('chatgpt_plan'));
  const agyAccount = $derived(accountFor('antigravity'));

  async function refreshAccountsAndUsage(): Promise<void> {
    try {
      const [acct, usg, sp] = await Promise.all([
        listAccounts(),
        getUsageSummary(),
        getSpeechStatus().catch(() => null),
      ]);
      accounts = acct;
      usage = usg;
      speechStatus = sp;
    } catch {
      // Optional in labs.
    }
  }

  onMount(() => {
    let disposed = false;
    const stops: Array<() => void> = [];
    const keep = (stop: () => void) => {
      if (disposed) stop();
      else stops.push(stop);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (!recording) return;
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') {
        void stopRecording();
        return;
      }
      const chord = chordFromEvent(event);
      if (chord) {
        const action = recording;
        void stopRecording().then(() => updateHotkey(action, chord));
      }
    };
    window.addEventListener('keydown', onKeyDown, true);

    void (async () => {
      keep(await onSettings((next) => (settings = next)));
      keep(await onHotkeyStatus((next) => (hotkeys = next)));
      keep(await on<SpeechWorkerStatus>('speech:status', (next) => (speechStatus = next)));
      keep(
        await onSettingsNavigate((section) => {
          activeSection = section;
          void refreshAccountsAndUsage();
          void listMonitors()
            .then((list) => (monitors = list))
            .catch(() => {});
        }),
      );

      const [initial, loaded, monitorList, statusList, appMeta] = await Promise.all([
        initialSettingsSection(),
        getSettings(),
        listMonitors(),
        hotkeyStatus(),
        appInfo(),
      ]);
      if (disposed) return;
      if (initial) activeSection = initial;
      settings = loaded;
      dailyLimitInput = String(loaded.providers?.daily_spend_limit_usd ?? 5);
      monitors = monitorList;
      hotkeys = statusList;
      info = appMeta;
      memoryText = await readMemory().catch(() => '');
      await refreshAccountsAndUsage();
    })().catch((error: unknown) => log('error', `settings start-up: ${String(error)}`));

    return () => {
      disposed = true;
      window.removeEventListener('keydown', onKeyDown, true);
      if (recording) void captureHotkeys(false);
      if (previewing) void previewOrb(null);
      for (const stop of stops) stop();
    };
  });

  async function commit(next: Settings): Promise<void> {
    saveError = null;
    try {
      settings = await saveSettings(next);
    } catch (error) {
      saveError = t('saveError');
      log('error', `settings save: ${String(error)}`);
    }
  }

  function updateLanguage(language: Language): void {
    if (!settings) return;
    void commit({ ...settings, general: { ...settings.general, language } });
  }

  function updateMonitor(value: string): void {
    if (!settings) return;
    const monitor = value === AUTO_MONITOR ? null : value;
    void commit({ ...settings, overlay: { ...settings.overlay, monitor } });
  }

  function updateFullscreen(fullscreen: FullscreenBehavior): void {
    if (!settings) return;
    void commit({ ...settings, overlay: { ...settings.overlay, fullscreen } });
  }

  function updateReduceMotion(reduce_motion: boolean): void {
    if (!settings) return;
    void commit({ ...settings, overlay: { ...settings.overlay, reduce_motion } });
  }

  function updateAlwaysVisible(always_visible: boolean): void {
    if (!settings) return;
    void commit({ ...settings, overlay: { ...settings.overlay, always_visible } });
  }

  function updateProviderPref(patch: Partial<NonNullable<Settings['providers']>>): void {
    if (!settings || !settings.providers) return;
    void commit({
      ...settings,
      providers: { ...settings.providers, ...patch },
    });
  }

  function updateWakePref(patch: Partial<NonNullable<Settings['wake']>>): void {
    if (!settings || !settings.wake) return;
    void commit({
      ...settings,
      wake: { ...settings.wake, ...patch },
    });
  }

  function addWakePhrase(): void {
    if (!settings?.wake) return;
    const text = newPhraseInput.trim();
    if (!text) return;
    const next = [...settings.wake.phrases, { text, enabled: true, sensitivity: 0.65 }];
    newPhraseInput = '';
    updateWakePref({ phrases: next });
  }

  function removeWakePhrase(index: number): void {
    if (!settings?.wake) return;
    const next = settings.wake.phrases.filter((_, i) => i !== index);
    updateWakePref({ phrases: next });
  }

  async function saveKey(provider: ProviderId, raw: string): Promise<void> {
    const key = raw.trim();
    if (!key) return;
    savingKey = provider;
    accountNotice = null;
    try {
      const account = await setApiKey(provider, key);
      if (provider === 'gemini') geminiKeyInput = '';
      if (provider === 'openai') openaiKeyInput = '';
      if (provider === 'anthropic') anthropicKeyInput = '';
      accountNotice = { kind: 'success', text: account.warning ?? t('keySaved') };
      await refreshAccountsAndUsage();
    } catch (error) {
      accountNotice = {
        kind: 'error',
        text: isIpcError(error) ? error.message : t('keyError'),
      };
    } finally {
      savingKey = null;
    }
  }

  async function disconnectProvider(provider: ProviderId): Promise<void> {
    try {
      await removeAccount(provider);
      await refreshAccountsAndUsage();
    } catch (error) {
      accountNotice = { kind: 'error', text: isIpcError(error) ? error.message : String(error) };
    }
  }

  async function connectChatGpt(): Promise<void> {
    savingKey = 'chatgpt_plan';
    accountNotice = null;
    try {
      await loginChatGptPlan();
      accountNotice = { kind: 'success', text: t('chatgptConnected') };
      await refreshAccountsAndUsage();
    } catch (error) {
      accountNotice = { kind: 'error', text: isIpcError(error) ? error.message : String(error) };
    } finally {
      savingKey = null;
    }
  }

  async function connectAntigravity(): Promise<void> {
    savingKey = 'antigravity';
    accountNotice = null;
    try {
      const res = await loginAntigravity();
      await refreshAccountsAndUsage();
      if (res.signed_in) {
        updateProviderPref({ active_brain: 'antigravity' });
        accountNotice = {
          kind: 'success',
          text:
            t('agyConnected'),
        };
      } else if (!res.installed) {
        accountNotice = {
          kind: 'error',
          text:
            t('agyMissing'),
        };
      } else {
        accountNotice = {
          kind: 'error',
          text:
            t('agyUnfinished'),
        };
      }
    } catch (error) {
      accountNotice = { kind: 'error', text: isIpcError(error) ? error.message : String(error) };
    } finally {
      savingKey = null;
    }
  }

  async function saveMemoryNotes(): Promise<void> {
    memoryNotice = null;
    try {
      await writeMemory(memoryText);
      memoryNotice = t('memorySaved');
    } catch (error) {
      saveError = String(error);
    }
  }

  function updateAutostart(autostart: boolean): void {
    if (!settings) return;
    void commit({
      ...settings,
      safety: {
        confirm_t2_when_tainted: settings.safety?.confirm_t2_when_tainted ?? true,
        external_mcp_servers: settings.safety?.external_mcp_servers ?? [],
        autostart,
      },
    });
  }

  function saveDailyLimit(): void {
    const num = Number(dailyLimitInput);
    if (!Number.isFinite(num) || num < 0) return;
    updateProviderPref({ daily_spend_limit_usd: num });
    void refreshAccountsAndUsage();
  }

  function updateHotkey(action: HotkeyAction, chord: string): void {
    if (!settings) return;
    void commit({
      ...settings,
      hotkeys: { ...settings.hotkeys, [action]: chord },
    });
  }

  async function startRecording(action: HotkeyAction): Promise<void> {
    recording = action;
    try {
      await captureHotkeys(true);
    } catch (error) {
      log('error', `hotkeys capture on: ${String(error)}`);
    }
  }

  async function stopRecording(): Promise<void> {
    if (!recording) return;
    recording = null;
    try {
      await captureHotkeys(false);
    } catch (error) {
      log('error', `hotkeys capture off: ${String(error)}`);
    }
  }

  async function triggerPreview(state: OrbState | null): Promise<void> {
    previewing = state;
    try {
      await previewOrb(state);
    } catch (error) {
      log('error', `orb preview: ${String(error)}`);
    }
  }
</script>

<div class="shell">
  <aside class="sidebar">
    <div class="sidebar-brand">
      <span class="sidebar-title">{common('appName')}</span>
      <span class="sidebar-sub">{common('settings')}</span>
    </div>
    <nav aria-label={common('settings')}>
      {#each SETTINGS_SECTIONS as section (section)}
        <button
          type="button"
          class={['nav-item', { active: activeSection === section }]}
          aria-current={activeSection === section ? 'page' : undefined}
          onclick={() => {
            if (recording) void stopRecording();
            activeSection = section;
            if (section === 'voice' || section === 'accounts' || section === 'usage') {
              void refreshAccountsAndUsage();
            }
          }}
        >
          <Icon name={NAV_ICONS[section]} size={16} />
          <span>{navLabel(section)}</span>
        </button>
      {/each}
    </nav>
  </aside>

  <main class="content scroll-area">
    {#if saveError}
      <Notice kind="error" class="mb-4">{saveError}</Notice>
    {/if}

    {#if !settings}
      <p class="loading">{common('loading')}</p>
    {:else if activeSection === 'general'}
      <div class="stack">
        <Section title={t('generalTitle')} description={t('generalDesc')}>
          <Row label={t('languageLabel')} help={t('languageHelp')} icon="globe">
            <Segmented
              value={settings.general.language}
              options={languageOptions}
              onchange={updateLanguage}
            />
          </Row>
          <Row label={t('autostartLabel')} help={t('autostartHelp')} icon="power">
            <Toggle
              checked={settings.safety?.autostart ?? false}
              onchange={updateAutostart}
            />
          </Row>
        </Section>
        <Section title={t('memoryLabel')} description={t('memoryHelp')}>
          <textarea class="memory-box" rows="6" bind:value={memoryText}></textarea>
          <div class="key-row mt-2">
            <Button variant="secondary" size="sm" onclick={() => void saveMemoryNotes()}>
              {common('save')}
            </Button>
            {#if memoryNotice}
              <span class="status-line">{memoryNotice}</span>
            {/if}
          </div>
        </Section>
      </div>
    {:else if activeSection === 'accounts'}
      <div class="stack">
        {#if accountNotice}
          <Notice kind={accountNotice.kind}>{accountNotice.text}</Notice>
        {/if}

        <Section title={t('accountsTitle')} description={t('accountsDesc')}>
          {#if settings.providers}
            <Row label={t('activeBrainLabel')} help={t('activeBrainHelp')} icon="sparkles">
              <Select
                value={settings.providers.active_brain}
                options={brainOptions}
                onchange={(v) => updateProviderPref({ active_brain: v })}
                class="w-56"
              />
            </Row>
            <Row label={t('geminiModelLabel')}>
              <Select
                value={settings.providers.gemini_model}
                options={geminiModelOptions}
                onchange={(v) => updateProviderPref({ gemini_model: v })}
                class="w-56"
              />
            </Row>
          {/if}

          <Row label={t('geminiKeyLabel')} help={t('geminiKeyHelp')} stacked>
            <div class="key-row">
              <TextField
                type="password"
                bind:value={geminiKeyInput}
                placeholder={t('keyPlaceholder')}
                class="flex-1"
              />
              <Button
                variant="primary"
                size="sm"
                loading={savingKey === 'gemini'}
                disabled={!geminiKeyInput.trim()}
                onclick={() => void saveKey('gemini', geminiKeyInput)}
              >
                {common('save')}
              </Button>
              {#if accountFor('gemini')?.connected}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => void disconnectProvider('gemini')}
                >
                  {t('disconnect')}
                </Button>
              {/if}
            </div>
            {#snippet below()}
              <span class="status-line">
                {geminiAccount?.connected
                  ? t('connectedTag', { label: geminiAccount.label ?? '' })
                  : t('notConnectedTag')}
              </span>
            {/snippet}
          </Row>

          <Row label={t('openaiKeyLabel')} help={t('openaiKeyHelp')} stacked>
            <div class="key-row">
              <TextField
                type="password"
                bind:value={openaiKeyInput}
                placeholder={t('keyPlaceholder')}
                class="flex-1"
              />
              <Button
                variant="secondary"
                size="sm"
                loading={savingKey === 'openai'}
                disabled={!openaiKeyInput.trim()}
                onclick={() => void saveKey('openai', openaiKeyInput)}
              >
                {common('save')}
              </Button>
              {#if openaiAccount?.connected}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => void disconnectProvider('openai')}
                >
                  {t('disconnect')}
                </Button>
              {/if}
            </div>
            {#snippet below()}
              <span class="status-line">
                {openaiAccount?.connected
                  ? t('connectedTag', { label: openaiAccount.label ?? '' })
                  : t('notConnectedTag')}
              </span>
            {/snippet}
          </Row>

          <Row label={t('anthropicKeyLabel')} help={t('anthropicKeyHelp')} stacked>
            <div class="key-row">
              <TextField
                type="password"
                bind:value={anthropicKeyInput}
                placeholder={t('keyPlaceholder')}
                class="flex-1"
              />
              <Button
                variant="secondary"
                size="sm"
                loading={savingKey === 'anthropic'}
                disabled={!anthropicKeyInput.trim()}
                onclick={() => void saveKey('anthropic', anthropicKeyInput)}
              >
                {common('save')}
              </Button>
              {#if anthropicAccount?.connected}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => void disconnectProvider('anthropic')}
                >
                  {t('disconnect')}
                </Button>
              {/if}
            </div>
            {#snippet below()}
              <span class="status-line">
                {anthropicAccount?.connected
                  ? t('connectedTag', { label: anthropicAccount.label ?? '' })
                  : t('notConnectedTag')}
              </span>
            {/snippet}
          </Row>

          <Row label={t('chatgptPlanLabel')} help={t('chatgptPlanHelp')}>
            <div class="key-row">
              <Button
                variant="secondary"
                size="sm"
                loading={savingKey === 'chatgpt_plan'}
                onclick={() => void connectChatGpt()}
              >
                {t('chatgptPlanBtn')}
              </Button>
              {#if chatgptAccount?.connected}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => void disconnectProvider('chatgpt_plan')}
                >
                  {t('disconnect')}
                </Button>
              {/if}
            </div>
            {#snippet below()}
              <span class="status-line">
                {chatgptAccount?.connected
                  ? t('connectedTag', { label: chatgptAccount.label ?? 'ChatGPT Plan' })
                  : t('notConnectedTag')}
              </span>
            {/snippet}
          </Row>

          <Row label={t('agyLabel')} help={t('agyHelp')}>
            <Button
              variant="secondary"
              size="sm"
              loading={savingKey === 'antigravity'}
              onclick={() => void connectAntigravity()}
            >
              {t('agyBtn')}
            </Button>
            {#snippet below()}
              <span class="status-line">
                {agyAccount?.connected
                  ? t('connectedTag', { label: agyAccount.label ?? 'agy' })
                  : (agyAccount?.warning ?? t('notConnectedTag'))}
              </span>
            {/snippet}
          </Row>
        </Section>
      </div>
    {:else if activeSection === 'voice'}
      <Section title={t('voiceTitle')} description={t('voiceDesc')}>
        {#if settings.providers}
          <Row label={t('voiceBackendLabel')} help={t('voiceBackendHelp')} icon="volume">
            <Select
              value={settings.providers.active_voice}
              options={voiceBackendOptions}
              onchange={(v) => updateProviderPref({ active_voice: v })}
              class="w-64"
            />
          </Row>
        {/if}
        {#if settings.wake}
          {#if !settings.wake.enabled}
            <Notice kind="info" class="mb-3">{t('wakeStatusOff')}</Notice>
          {:else if speechStatus?.listening}
            <Notice kind="success" class="mb-3">{t('wakeStatusListening')}</Notice>
          {:else if speechStatus && !speechStatus.model_found && speechStatus.last_error}
            <Notice kind="warning" class="mb-3">{t('wakeStatusMissing')}</Notice>
          {:else if speechStatus?.last_error}
            <Notice kind="warning" class="mb-3">{speechStatus.last_error}</Notice>
          {/if}
          <Row label={t('wakeEnabledLabel')} help={t('wakeEnabledHelp')} icon="mic">
            <Toggle
              checked={settings.wake.enabled}
              onchange={(v) => updateWakePref({ enabled: v })}
            />
          </Row>
          <Row label={t('wakePhrasesLabel')} help={t('wakePhrasesHelp')} stacked>
            <div class="phrase-list">
              {#each settings.wake.phrases as phrase, i (phrase.text + i)}
                <div class="phrase-chip">
                  <span>{phrase.text}</span>
                  <Button variant="ghost" size="sm" icon="close" onclick={() => removeWakePhrase(i)} />
                </div>
              {/each}
            </div>
            <div class="key-row mt-2">
              <TextField
                bind:value={newPhraseInput}
                placeholder={t('addPhrasePlaceholder')}
                class="flex-1"
              />
              <Button
                variant="secondary"
                size="sm"
                icon="plus"
                disabled={!newPhraseInput.trim()}
                onclick={addWakePhrase}
              >
                {common('add')}
              </Button>
            </div>
          </Row>
        {/if}
      </Section>
    {:else if activeSection === 'appearance'}
      <div class="stack">
        <Section title={t('appearanceTitle')} description={t('appearanceDesc')}>
          <Row label={t('monitorLabel')} help={t('monitorHelp')} icon="monitor">
            <Select
              value={selectedMonitor}
              options={monitorOptions}
              onchange={updateMonitor}
              class="w-60"
            />
          </Row>
          <Row label={t('fullscreenLabel')} help={t('fullscreenHelp')}>
            <Segmented
              value={settings.overlay.fullscreen}
              options={fullscreenOptions}
              onchange={updateFullscreen}
            />
          </Row>
          <Row label={t('alwaysVisibleLabel')} help={t('alwaysVisibleHelp')}>
            <Toggle
              checked={settings.overlay.always_visible ?? false}
              onchange={updateAlwaysVisible}
            />
          </Row>
          <Row label={t('reduceMotionLabel')} help={t('reduceMotionHelp')}>
            <Toggle
              checked={settings.overlay.reduce_motion}
              onchange={updateReduceMotion}
            />
          </Row>
        </Section>

        <Section title={t('previewTitle')} description={t('previewDesc')}>
          {#snippet actions()}
            {#if previewing}
              <Button variant="ghost" size="sm" icon="stop" onclick={() => void triggerPreview(null)}>
                {t('previewStop')}
              </Button>
            {/if}
          {/snippet}
          <div class="preview-grid">
            {#each ORB_STATES as orbState (orbState)}
              <button
                type="button"
                class={['preview-chip', { active: previewing === orbState }]}
                onclick={() => void triggerPreview(orbState)}
              >
                <StateBadge state={orbState} variant="dot" name />
              </button>
            {/each}
          </div>
        </Section>
      </div>
    {:else if activeSection === 'shortcuts'}
      <Section title={t('shortcutsTitle')} description={t('shortcutsDesc')}>
        <Row label={t('talkLabel')} help={t('talkHelp')} icon="mic">
          <div class="hotkey-controls">
            {#if recording === 'talk'}
              <span class="recording-pill">{t('recordingPrompt')}</span>
              <Button variant="ghost" size="sm" onclick={() => void stopRecording()}>
                {common('cancel')}
              </Button>
            {:else}
              {#if settings.hotkeys.talk}
                <Kbd chord={settings.hotkeys.talk} />
              {:else}
                <span class="muted">{t('hotkeyOff')}</span>
              {/if}
              <Button variant="secondary" size="sm" onclick={() => void startRecording('talk')}>
                {t('record')}
              </Button>
              {#if settings.hotkeys.talk !== DEFAULT_TALK_HOTKEY}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => updateHotkey('talk', DEFAULT_TALK_HOTKEY)}
                >
                  {common('reset')}
                </Button>
              {/if}
              {#if settings.hotkeys.talk}
                <Button variant="ghost" size="sm" onclick={() => updateHotkey('talk', '')}>
                  {t('clear')}
                </Button>
              {/if}
            {/if}
          </div>
          {#snippet below()}
            {#if talkStatus?.problem === 'in_use'}
              <Notice kind="warning">{t('hotkeyInUse')}</Notice>
            {:else if talkStatus?.problem === 'failed'}
              <Notice kind="error">{t('hotkeyFailed')}</Notice>
            {/if}
          {/snippet}
        </Row>

        <Row label={t('panelLabel')} help={t('panelHelp')} icon="keyboard">
          <div class="hotkey-controls">
            {#if recording === 'panel'}
              <span class="recording-pill">{t('recordingPrompt')}</span>
              <Button variant="ghost" size="sm" onclick={() => void stopRecording()}>
                {common('cancel')}
              </Button>
            {:else}
              {#if settings.hotkeys.panel}
                <Kbd chord={settings.hotkeys.panel} />
              {:else}
                <span class="muted">{t('hotkeyOff')}</span>
              {/if}
              <Button variant="secondary" size="sm" onclick={() => void startRecording('panel')}>
                {t('record')}
              </Button>
              {#if settings.hotkeys.panel !== DEFAULT_PANEL_HOTKEY}
                <Button
                  variant="ghost"
                  size="sm"
                  onclick={() => updateHotkey('panel', DEFAULT_PANEL_HOTKEY)}
                >
                  {common('reset')}
                </Button>
              {/if}
              {#if settings.hotkeys.panel}
                <Button variant="ghost" size="sm" onclick={() => updateHotkey('panel', '')}>
                  {t('clear')}
                </Button>
              {/if}
            {/if}
          </div>
          {#snippet below()}
            {#if panelStatus?.problem === 'in_use'}
              <Notice kind="warning">{t('hotkeyInUse')}</Notice>
            {:else if panelStatus?.problem === 'failed'}
              <Notice kind="error">{t('hotkeyFailed')}</Notice>
            {/if}
          {/snippet}
        </Row>
      </Section>
    {:else if activeSection === 'usage'}
      <Section title={t('usageTitle')} description={t('usageDesc')}>
        <Row label={t('todaySpendLabel')}>
          <span class="mono">${(usage?.today_usd ?? 0).toFixed(4)}</span>
        </Row>
        <Row label={t('monthSpendLabel')}>
          <span class="mono">${(usage?.month_usd ?? 0).toFixed(4)}</span>
        </Row>
        <Row label={t('todayRequestsLabel')}>
          <span class="mono">{usage?.today_requests ?? 0}</span>
        </Row>
        <Row label={t('dailyLimitLabel')} help={t('dailyLimitHelp')}>
          <div class="key-row">
            <TextField bind:value={dailyLimitInput} class="w-24" />
            <Button variant="secondary" size="sm" onclick={saveDailyLimit}>
              {common('save')}
            </Button>
          </div>
        </Row>
      </Section>
    {:else if activeSection === 'about'}
      <div class="stack">
        <Section title={t('aboutTitle')} description={t('aboutDesc')}>
          <Row label={t('versionLabel')}>
            <span class="mono selectable">{info?.version ?? '—'}</span>
          </Row>
          <Row label={t('buildLabel')}>
            <span class="muted">{info?.debug ? t('buildDebug') : t('buildRelease')}</span>
          </Row>
          <Row label={common('quit')}>
            <Button variant="danger" size="sm" icon="power" onclick={() => void quitApp()}>
              {common('quit')}
            </Button>
          </Row>
        </Section>
        <Notice kind="info">{t('privacyNotice')}</Notice>
        <Notice kind="info">{t('licensesNotice')}</Notice>
      </div>
    {/if}
  </main>
</div>

<style>
  .shell {
    display: grid;
    grid-template-columns: 210px 1fr;
    height: 100%;
    background: var(--color-ink-900);
  }

  .sidebar {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 18px 12px;
    border-right: 1px solid var(--color-line);
    background: var(--color-ink-950);
  }

  .sidebar-brand {
    display: flex;
    flex-direction: column;
    padding: 0 10px;
  }

  .sidebar-title {
    font-family: var(--font-display);
    font-size: var(--text-heading);
    font-weight: 600;
  }

  .sidebar-sub {
    color: var(--color-faint);
    font-size: var(--text-help);
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .nav-item {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border: 1px solid transparent;
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--color-dim);
    font: inherit;
    font-size: var(--text-control);
    text-align: left;
    transition:
      background-color var(--duration-fast) var(--ease-out-soft),
      color var(--duration-fast) var(--ease-out-soft);
  }

  .nav-item:hover {
    background: rgb(255 255 255 / 0.05);
    color: var(--color-text);
  }

  .nav-item.active {
    border-color: rgb(79 216 255 / 0.22);
    background: rgb(79 216 255 / 0.1);
    color: var(--color-text);
  }

  .content {
    padding: 24px 28px;
    min-width: 0;
  }

  .stack {
    display: flex;
    flex-direction: column;
    gap: 24px;
  }

  .loading {
    color: var(--color-dim);
  }

  .key-row {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
  }

  .status-line {
    color: var(--color-faint);
    font-size: var(--text-help);
  }

  .phrase-list {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .phrase-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 6px 4px 10px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    background: var(--color-ink-850);
    font-size: var(--text-control);
  }

  .preview-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(145px, 1fr));
    gap: 8px;
    padding: 14px 16px;
  }

  .preview-chip {
    display: flex;
    align-items: center;
    padding: 8px 12px;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-control);
    background: var(--color-ink-850);
    color: var(--color-text);
    font: inherit;
    transition:
      border-color var(--duration-fast) var(--ease-out-soft),
      background-color var(--duration-fast) var(--ease-out-soft);
  }

  .preview-chip:hover {
    border-color: var(--color-line-strong);
    background: var(--color-ink-800);
  }

  .preview-chip.active {
    border-color: var(--color-accent);
    box-shadow: var(--shadow-glow);
  }

  .hotkey-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .recording-pill {
    padding: 4px 10px;
    border: 1px solid var(--color-accent);
    border-radius: var(--radius-control);
    background: rgb(79 216 255 / 0.12);
    color: var(--color-accent);
    font-size: var(--text-help);
  }

  .muted {
    color: var(--color-faint);
    font-size: var(--text-control);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-control);
    color: var(--color-dim);
  }

  .memory-box {
    width: 100%;
    padding: 10px 12px;
    border: 1px solid var(--color-line-strong);
    border-radius: var(--radius-control);
    background: var(--color-ink-950);
    color: var(--color-text);
    font-family: var(--font-sans);
    font-size: var(--text-control);
    resize: vertical;
  }
</style>
