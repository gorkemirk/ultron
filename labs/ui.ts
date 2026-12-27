import '../src/app.css';
import { mount } from 'svelte';
import { initI18n } from '../src/lib/i18n';
import type { Language } from '../src/lib/ipc/settings';
import { fakeApp } from './ui/fake-app';
import Gallery from './ui/Gallery.svelte';

const query = new URLSearchParams(location.search);

// The same order as in a real window: fake main process, language, then mount.
const app = fakeApp(query);
await initI18n();

const target = document.getElementById('app');
if (!target) throw new Error('labs/ui.html has no #app element');

const only = (query.get('only') ?? '').split(',').filter((part) => part.length > 0);
mount(Gallery, { target, props: { app, only } });

// `switch=en`: change the language after everything is on screen, the way a save in the
// settings window would. What the screenshot shows afterwards is what updated without a reload.
const switchTo = query.get('switch');
if (switchTo === 'tr' || switchTo === 'en' || switchTo === 'system') {
  const language: Language = switchTo;
  setTimeout(() => app.update((settings) => (settings.general.language = language)), 300);
}

// `focus=<selector>`: put the keyboard focus somewhere, to look at its focus ring.
const focus = query.get('focus');
if (focus) {
  setTimeout(() => document.querySelector<HTMLElement>(focus)?.focus(), 400);
}
