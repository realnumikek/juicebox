import { svelte, vitePreprocess } from '@sveltejs/vite-plugin-svelte'
import { join } from 'node:path'
import { defineConfig, normalizePath } from 'vite'

const demo = import.meta.dirname
/** With forward slashes, or Vite would load the file a second time under another name. */
const standIn = (file: string) => normalizePath(join(demo, file))

export default defineConfig({
  root: demo,
  plugins: [
    svelte({ configFile: false, preprocess: vitePreprocess(), compilerOptions: { runes: true } }),
    {
      // The only difference to the real app: whatever would leave the page ends up in the demo's
      // stand-ins instead.
      name: 'stand-ins',
      enforce: 'pre',
      resolveId(id, importer) {
        if (id === '@tauri-apps/api/window') return standIn('window.ts')
        if (/(^|\/)ipc$/.test(id) && importer?.replaceAll('\\', '/').includes('/app/src/')) return standIn('ipc.ts')
      },
    },
  ],
  clearScreen: false,
  server: { port: 5274, strictPort: true, fs: { allow: ['..'] } },
  preview: { port: 5275, strictPort: false },
  build: {
    target: 'esnext', modulePreload: false, outDir: 'dist', emptyOutDir: true, chunkSizeWarningLimit: 2000,
    rolldownOptions: { input: [join(demo, 'index.html'), join(demo, 'scene.html')] },
  },
})
