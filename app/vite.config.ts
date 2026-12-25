import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5273, strictPort: true, watch: { ignored: ['**/src-tauri/**'] } },
  // The app always runs in the evergreen WebView2, so nothing has to be compiled down.
  build: { target: 'esnext', modulePreload: false },
  test: { include: ['src/**/*.test.ts'] },
})
