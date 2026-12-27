import { fileURLToPath } from 'node:url';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vitest/config';

const page = (name: string) => fileURLToPath(new URL(`./${name}.html`, import.meta.url));

// One HTML entry per Tauri window. Tauri loads each by file name
// (for example `stage.html` in src-tauri/src/overlay/stage.rs), so add new windows here.
//
// The pages under labs/ are development aids: the dev server serves them (for example
// http://localhost:<port>/labs/orb.html), the production build leaves them out.
export default defineConfig({
  plugins: [svelte(), tailwindcss()],
  clearScreen: false,
  // Several lab servers can run at once; each needs a dependency cache of its own.
  cacheDir: process.env.VITE_CACHE_DIR ?? 'node_modules/.vite',
  server: {
    // `tauri dev` expects exactly this port. A lab server picks its own: `npx vite --port 14xx`.
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**', '**/docs/**', '**/.spike/**'],
    },
  },
  test: {
    // Only our own tests: the repository also holds build output and experiments.
    include: ['src/**/*.test.ts', 'labs/**/*.test.ts'],
    environment: 'node',
    passWithNoTests: true,
  },
  build: {
    target: 'esnext',
    rollupOptions: {
      input: {
        stage: page('stage'),
        panel: page('panel'),
        settings: page('settings'),
      },
    },
  },
});
