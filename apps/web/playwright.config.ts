import { defineConfig, devices } from '@playwright/test'

function localHttpTarget(value: string, name: string, developmentPort: number): { url: string; host: string; port: number } {
  // Validate the raw value: URL parsing normalizes dot paths, default ports
  // and alternate spellings of loopback addresses before they can be rejected.
  const match = /^http:\/\/(127\.0\.0\.1|localhost|\[::1\]):([0-9]{1,5})\/?$/.exec(value)
  const host = match?.[1]
  const port = Number(match?.[2])
  if (!host || match?.[0] !== value || port < 1 || port > 65535 || port === developmentPort) {
    throw new Error(`${name} must be a local HTTP root URL with an explicit port (1-65535, excluding ${developmentPort}), without credentials, query or hash`)
  }
  return { url: `http://${host}:${port}`, host: host === '[::1]' ? '::1' : host, port }
}

const web = localHttpTarget(process.env.E2E_BASE_URL ?? 'http://127.0.0.1:5174', 'E2E_BASE_URL', 5173)
const api = localHttpTarget(process.env.E2E_API_BASE_URL ?? 'http://127.0.0.1:8081', 'E2E_API_BASE_URL', 8080)
const baseURL = web.url

export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  retries: 0,
  reporter: [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL,
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
    video: 'retain-on-failure',
  },
  webServer: {
    command: `npm run dev -- --host ${web.host} --port ${web.port} --strictPort`,
    url: baseURL,
    reuseExistingServer: false,
    env: { E2E_API_BASE_URL: api.url },
    timeout: 120_000,
  },
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'] } },
    { name: 'mobile', use: { ...devices['Pixel 7'] } },
  ],
})
