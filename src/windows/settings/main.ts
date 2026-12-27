import '../../app.css';
import { mount } from 'svelte';
import { initI18n } from '../../lib/i18n';
import { reportErrors } from '../../lib/ipc/log';
import Settings from './Settings.svelte';

reportErrors();

const target = document.getElementById('app');
if (!target) throw new Error('settings.html has no #app element');

void initI18n().then(() => mount(Settings, { target }));
