import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { '@': new URL('./src', import.meta.url).pathname } },
  server: {
    // Playwright writes locked trace/report artifacts here; watching them crashes the dev server with EBUSY.
    watch: { ignored: ['**/playwright-report/**', '**/test-results/**'] },
    proxy: {
      '/api': process.env.E2E_API_BASE_URL ?? 'http://127.0.0.1:8080',
      '/health': process.env.E2E_API_BASE_URL ?? 'http://127.0.0.1:8080',
    },
  },
  test: {
    environment: 'jsdom',
    globals: true,
    include: ['src/**/*.test.{ts,tsx}'],
    setupFiles: ['./src/shared/test/setup.ts'],
    coverage: { provider: 'v8', reporter: ['text', 'html'] },
  },
})
