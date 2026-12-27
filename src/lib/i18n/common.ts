import type { OrbState } from '../ipc/orb';
import { defineStrings } from './strings';

/**
 * Words that every window needs. Anything that belongs to one window lives in that window's own
 * `defineStrings` call, not here.
 *
 * Turkish addresses the user as "sen" (Ayarları aç, Yeniden dene), never as "siz".
 */
export const common = defineStrings({
  tr: {
    appName: 'Ultron',
    ok: 'Tamam',
    cancel: 'İptal',
    close: 'Kapat',
    save: 'Kaydet',
    apply: 'Uygula',
    done: 'Bitti',
    back: 'Geri',
    next: 'İleri',
    open: 'Aç',
    add: 'Ekle',
    remove: 'Kaldır',
    delete: 'Sil',
    edit: 'Düzenle',
    change: 'Değiştir',
    reset: 'Sıfırla',
    retry: 'Yeniden dene',
    copy: 'Kopyala',
    copied: 'Kopyalandı',
    send: 'Gönder',
    stop: 'Durdur',
    yes: 'Evet',
    no: 'Hayır',
    on: 'Açık',
    off: 'Kapalı',
    default: 'Varsayılan',
    system: 'Sistem',
    none: 'Yok',
    loading: 'Yükleniyor…',
    saving: 'Kaydediliyor…',
    saved: 'Kaydedildi',
    error: 'Hata',
    warning: 'Uyarı',
    info: 'Bilgi',
    settings: 'Ayarlar',
    openSettings: 'Ayarları aç',
    muteMic: 'Mikrofonu kapat',
    unmuteMic: 'Mikrofonu aç',
    quit: "Ultron'u kapat",
    learnMore: 'Daha fazla bilgi',
    unexpectedError: 'Bir şeyler ters gitti.',
    // A language is named in itself, whatever the interface language is.
    turkish: 'Türkçe',
    english: 'English',
  },
  en: {
    appName: 'Ultron',
    ok: 'OK',
    cancel: 'Cancel',
    close: 'Close',
    save: 'Save',
    apply: 'Apply',
    done: 'Done',
    back: 'Back',
    next: 'Next',
    open: 'Open',
    add: 'Add',
    remove: 'Remove',
    delete: 'Delete',
    edit: 'Edit',
    change: 'Change',
    reset: 'Reset',
    retry: 'Try again',
    copy: 'Copy',
    copied: 'Copied',
    send: 'Send',
    stop: 'Stop',
    yes: 'Yes',
    no: 'No',
    on: 'On',
    off: 'Off',
    default: 'Default',
    system: 'System',
    none: 'None',
    loading: 'Loading…',
    saving: 'Saving…',
    saved: 'Saved',
    error: 'Error',
    warning: 'Warning',
    info: 'Info',
    settings: 'Settings',
    openSettings: 'Open settings',
    muteMic: 'Turn the microphone off',
    unmuteMic: 'Turn the microphone on',
    quit: 'Quit Ultron',
    learnMore: 'Learn more',
    unexpectedError: 'Something went wrong.',
    turkish: 'Türkçe',
    english: 'English',
  },
});

/** A key of the shared strings, for props that take one. */
export type CommonKey = Parameters<typeof common>[0];

const orbStates = defineStrings({
  tr: {
    idle: 'Hazır',
    muted: 'Mikrofon kapalı',
    listening: 'Dinliyor',
    thinking: 'Düşünüyor',
    speaking: 'Konuşuyor',
    acting: 'Çalışıyor',
    confirm: 'Onay bekliyor',
    error: 'Hata',
  },
  en: {
    idle: 'Ready',
    muted: 'Mic off',
    listening: 'Listening',
    thinking: 'Thinking',
    speaking: 'Speaking',
    acting: 'Working',
    confirm: 'Waiting for approval',
    error: 'Error',
  },
});

/** What the orb is doing, in a word or two, in the interface language. Reactive like `t`. */
export function orbStateName(state: OrbState): string {
  return orbStates(state);
}
