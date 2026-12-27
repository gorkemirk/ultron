import '../src/app.css';
import { mountBench } from './orb/bench';
import { mountSheet } from './orb/sheet';

const root = document.getElementById('lab');
if (!root) throw new Error('labs/orb.html has no #lab element');

const query = new URLSearchParams(location.search);
if (query.has('sheet')) mountSheet(root, query);
else mountBench(root, query);
