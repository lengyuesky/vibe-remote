import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import { copyFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url))

export default defineConfig({
  root: here('./desktop/'),
  base: './',
  publicDir: false,
  plugins: [
    vue(),
    {
      name: 'desktop-icon',
      writeBundle() {
        copyFileSync(here('./public/icon-192.png'), here('../desktop/dist/icon-192.png'))
      },
    },
  ],
  build: {
    target: 'es2022',
    outDir: here('../desktop/dist/'),
    emptyOutDir: true,
  },
})
