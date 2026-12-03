import vue from '@vitejs/plugin-vue'
import { defineConfig } from 'vite'

export default defineConfig({
  plugins: [vue()],
  // `npm run dev` uses the gateway on this computer.
  server: { proxy: { '/api': 'http://127.0.0.1:4100', '/v1': 'http://127.0.0.1:4100' } },
})
