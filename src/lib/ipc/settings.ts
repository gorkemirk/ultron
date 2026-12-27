import type { UiLanguage } from './app';
import type { ProviderId, VoiceBackendId } from './brain';
import { call, on, type Unlisten } from './core';

export interface WakePhrase {
  text: string;
  enabled: boolean;
  sensitivity: number;
}

export interface ExternalMcpServer {
  name: string;
  command: string;
  args: string[];
  enabled: boolean;
}

export interface Settings {
  version: number;
  general: {
    language: Language;
  };
  overlay: {
    /** `MonitorInfo.id` of the monitor the orb lives on; `null` follows the primary monitor. */
    monitor: string | null;
    fullscreen: FullscreenBehavior;
    /** Calm animation: no fast motion, no flashes. */
    reduce_motion: boolean;
    /** When false (default), orb stays hidden until summoned by wake word or hotkey. */
    always_visible?: boolean;
  };
  hotkeys: {
    /** Tap to start or end a conversation, hold to talk while it is held. */
    talk: string;
    /** Opens and closes the panel. */
    panel: string;
  };
  providers?: {
    active_brain: ProviderId;
    active_voice: VoiceBackendId;
    gemini_model: string;
    gemini_live_model: string;
    openai_model: string;
    anthropic_model: string;
    google_search_enabled: boolean;
    daily_spend_limit_usd: number;
    voice_name: string;
  };
  wake?: {
    enabled: boolean;
    phrases: WakePhrase[];
    mic_device: string | null;
  };
  safety?: {
    confirm_t2_when_tainted: boolean;
    autostart: boolean;
    external_mcp_servers: ExternalMcpServer[];
  };
}

/** `system` follows Windows: Turkish on a Turkish system, English everywhere else. */
export type Language = 'system' | UiLanguage;

/** What the overlay does while a full-screen app is in front. */
export type FullscreenBehavior = 'hide' | 'show';

export const DEFAULT_TALK_HOTKEY = 'Ctrl+Alt+Space';
export const DEFAULT_PANEL_HOTKEY = 'Ctrl+Alt+Shift+Space';

/** Command `settings_get`. Any window. */
export function getSettings(): Promise<Settings> {
  return call<Settings>('settings_get');
}

/**
 * Command `settings_set`: saves the whole settings object and applies it at once (shortcuts are
 * registered again, the overlay moves, the language changes). Returns what was actually saved,
 * which can differ from what was sent: invalid values are repaired. Settings window only.
 */
export function saveSettings(settings: Settings): Promise<Settings> {
  return call<Settings>('settings_set', { settings });
}

/** Event `settings:changed`, sent to every window after a save. */
export function onSettings(handler: (settings: Settings) => void): Promise<Unlisten> {
  return on<Settings>('settings:changed', handler);
}

export interface MonitorInfo {
  /** Windows device name, for example `\\.\DISPLAY1`. The value of `overlay.monitor`. */
  id: string;
  /** 1-based position in Windows' own order, for labels such as "Ekran 2". */
  number: number;
  primary: boolean;
  /** Size in physical pixels. */
  width: number;
  height: number;
  /** 1.0 at 100 % display scaling. */
  scale: number;
  /** True for the monitor the orb is on right now. */
  current: boolean;
}

/** Command `monitors_list`. Settings window only. */
export function listMonitors(): Promise<MonitorInfo[]> {
  return call<MonitorInfo[]>('monitors_list');
}

export type HotkeyAction = 'talk' | 'panel';

export interface HotkeyStatus {
  action: HotkeyAction;
  /** The chord from the settings; empty when the shortcut is turned off. */
  chord: string;
  /** True when Windows accepted the registration and the shortcut works. */
  registered: boolean;
  /** Why it does not work, when it should: usually another program owns the same shortcut. */
  problem: 'in_use' | 'failed' | null;
}

/** Command `hotkeys_status`: one entry per action. Settings window only. */
export function hotkeyStatus(): Promise<HotkeyStatus[]> {
  return call<HotkeyStatus[]>('hotkeys_status');
}

/** Event `hotkeys:status`, sent to the settings window whenever a registration changes. */
export function onHotkeyStatus(handler: (status: HotkeyStatus[]) => void): Promise<Unlisten> {
  return on<HotkeyStatus[]>('hotkeys:status', handler);
}

/**
 * Command `hotkeys_capture`: while a shortcut is being recorded in the settings window, the
 * global shortcuts must not fire (pressing the current chord would otherwise open the panel
 * instead of being recorded). `true` suspends them, `false` restores them; the main process
 * restores them by itself when the settings window closes. Settings window only.
 */
export function captureHotkeys(capturing: boolean): Promise<void> {
  return call<void>('hotkeys_capture', { capturing });
}

/** The pages of the settings window. */
export const SETTINGS_SECTIONS = [
  'general',
  'accounts',
  'voice',
  'appearance',
  'shortcuts',
  'usage',
  'about',
] as const;

export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

/**
 * Command `settings_open`: opens the settings window (or brings it to the front), optionally on
 * one page. Panel window only; the tray menu does the same from Rust.
 */
export function openSettings(section?: SettingsSection): Promise<void> {
  return call<void>('settings_open', { section: section ?? null });
}

/**
 * Event `settings:navigate`, sent to the settings window when it is asked to show a page while
 * it is already open. A window that is just starting asks `settings_initial_section` instead.
 */
export function onSettingsNavigate(handler: (section: SettingsSection) => void): Promise<Unlisten> {
  return on<SettingsSection>('settings:navigate', handler);
}

/**
 * Command `settings_initial_section`: the page the window was opened for, or `null` for the
 * first page. Settings window only; the answer is forgotten after the first call.
 */
export function initialSettingsSection(): Promise<SettingsSection | null> {
  return call<SettingsSection | null>('settings_initial_section');
}
