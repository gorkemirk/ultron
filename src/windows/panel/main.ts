import '../../app.css';
import { mount } from 'svelte';
import { initI18n } from '../../lib/i18n';
import { reportErrors } from '../../lib/ipc/log';
import Panel from './Panel.svelte';

reportErrors();

const target = document.getElementById('app');
if (!target) throw new Error('panel.html has no #app element');

void initI18n().then(() => mount(Panel, { target }));
