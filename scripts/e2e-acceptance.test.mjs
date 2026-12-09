import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, writeFileSync, mkdtempSync, mkdirSync, readdirSync, rmSync, symlinkSync } from 'node:fs'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { spawnSync } from 'node:child_process'
import { createServer } from 'node:net'

const source = readFileSync(new URL('./e2e-acceptance.sh', import.meta.url), 'utf8')

// Never execute the full acceptance script: only its preflight/reset section,
// with DROP and rm replaced by shell functions that cannot touch any data.
function runPreflight(root, overrides = {}) {
  const start = source.indexOf('DB=')
  const end = source.indexOf('log "migrate and seed"', start)
  assert.ok(start > 0 && end > start)
  const env = { ...process.env }
  for (const name of ['QMS_E2E_DB', 'QMS_HTTP_PORT', 'QMS_OBJECT_STORE_ROOT']) delete env[name]
  Object.assign(env, { ROOT: root.replaceAll('\\', '/'), PGHOST: '127.0.0.1', PGPORT: '55432', PGUSER: 'qms', PGHOSTADDR: '', PGSERVICE: '' })
  for (const [name, value] of Object.entries(overrides)) {
    for (const existing of Object.keys(env)) {
      if (existing.toUpperCase() === name.toUpperCase()) delete env[existing]
    }
    env[name] = value
  }
  return spawnSync('bash', ['-c', `
set -euo pipefail
fake_psql() {
  printf 'PSQL_ARGS=%s\\n' "$*"
  for name in PGSERVICE PGSERVICEFILE PGOPTIONS; do
    if [[ -v "$name" ]]; then printf 'PSQL_UNSAFE_ENV=%s\\n' "$name"; fi
  done
  printf 'FAKE_DROP\\n'
}
rm() { printf 'FAKE_RM\\n'; }
PSQL=fake_psql
${source.slice(start, end)}
printf 'TARGET=%s|%s|%s\\n' "$DB" "$API_BASE_URL" "$OBJECT_STORE_ROOT"
`], {
    encoding: 'utf8',
    timeout: 15_000,
    env,
  })
}

function sandbox(t) {
  const root = mkdtempSync(join(tmpdir(), 'qms-e2e-safety-'))
  mkdirSync(join(root, '.tools'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  return root
}

function assertRejectedBeforeReset(result, diagnostic) {
  assert.equal(result.error, undefined)
  assert.notEqual(result.status, 0, result.stdout)
  assert.doesNotMatch(result.stdout, /FAKE_DROP|FAKE_RM/)
  assert.match(result.stderr, diagnostic)
}

async function listen() {
  const server = createServer()
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen({ host: '127.0.0.1', port: 0, exclusive: true }, resolve)
  })
  return server
}

function close(server) {
  return new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()))
}

async function freePort() {
  const server = await listen()
  const port = server.address().port
  await close(server)
  return String(port)
}

let moduleRun = 0
async function loadTestModule(path, overrides = {}) {
  const names = ['E2E_BASE_URL', 'E2E_API_BASE_URL']
  const previous = Object.fromEntries(names.map((name) => [name, process.env[name]]))
  for (const name of names) delete process.env[name]
  Object.assign(process.env, overrides)
  try {
    const url = new URL(path, import.meta.url)
    url.searchParams.set('safety-test', String(moduleRun++))
    return await import(url.href)
  } finally {
    for (const name of names) {
      if (previous[name] === undefined) delete process.env[name]
      else process.env[name] = previous[name]
    }
  }
}

test('acceptance defaults to a dedicated API port', () => {
  assert.match(source, /API_PORT="\$\{QMS_HTTP_PORT:?-8081\}"/)
})

test('unsafe database names fail before DROP or rm', (t) => {
  const root = sandbox(t)
  for (const db of ['', 'postgres', 'qms', 'qms_e2e_', 'qms_e2e-qa', 'qms_e2e_QA', 'qms_e2e;DROP DATABASE qms', 'qms_e2e"', 'qms_e2e_'.padEnd(64, 'a')]) {
    assertRejectedBeforeReset(runPreflight(root, { QMS_E2E_DB: db }), /QMS_E2E_DB/)
  }
})

test('PostgreSQL overrides cannot reset a different server from the migration target', async (t) => {
  const root = sandbox(t)
  const port = await freePort()
  for (const override of [
    { PGHOST: 'db.example.test' }, { PGHOST: '127.0.0.2' }, { PGUSER: 'postgres' },
    { PGHOSTADDR: '192.0.2.1' }, { PGSERVICE: 'production' },
    ...['', '0', '65536', '55432/other', '12345678901234567890'].map((PGPORT) => ({ PGPORT })),
  ]) {
    assertRejectedBeforeReset(runPreflight(root, { QMS_HTTP_PORT: port, ...override }), /PGHOST|PGUSER|PGPORT|PGSERVICE/)
  }
})

test('mixed-case PostgreSQL connection variables fail before reset on Windows', async (t) => {
  const root = sandbox(t)
  const port = await freePort()
  for (const name of ['pghostaddr', 'PgHostAddr', 'PgService', 'pgservicefile', 'pgoptions', 'pghost', 'pgport', 'pguser', 'pgdatabase']) {
    assertRejectedBeforeReset(runPreflight(root, { QMS_HTTP_PORT: port, [name]: 'synthetic-override' }), /Noncanonical PostgreSQL environment variable/)
  }
})

test('reset sessions ignore psql startup files and inherited service or session options', async (t) => {
  const root = sandbox(t)
  const port = await freePort()
  const result = runPreflight(root, {
    QMS_HTTP_PORT: port, PGSERVICE: '', PGSERVICEFILE: 'synthetic-service.conf', PGOPTIONS: '-c search_path=other_schema',
  })
  assert.equal(result.status, 0, result.stderr)
  assert.match(result.stdout, /PSQL_ARGS=-X -q -v ON_ERROR_STOP=1 -c DROP DATABASE/)
  assert.doesNotMatch(result.stdout, /PSQL_UNSAFE_ENV/)
})

test('nested object-store directories are not acceptance reset roots', async (t) => {
  const root = sandbox(t)
  const port = await freePort()
  assertRejectedBeforeReset(runPreflight(root, {
    QMS_HTTP_PORT: port, QMS_OBJECT_STORE_ROOT: `${root.replaceAll('\\', '/')}/.tools/postgres/e2e-object-store`,
  }), /QMS_OBJECT_STORE_ROOT/)
})

test('invalid or development API ports fail before DROP or rm', (t) => {
  const root = sandbox(t)
  for (const port of ['', '8080', '08080', '0', '65536', '-1', '1.5', '8081x', ' 8081', '12345678901234567890']) {
    assertRejectedBeforeReset(runPreflight(root, { QMS_HTTP_PORT: port }), /QMS_HTTP_PORT/)
  }
})

test('object-store traversal, dangerous names and external symlinks fail before reset', (t) => {
  const root = sandbox(t)
  const outside = join(root, 'outside')
  mkdirSync(outside)
  const externalLink = join(root, '.tools', 'e2e-object-store-link')
  symlinkSync(outside, externalLink, process.platform === 'win32' ? 'junction' : 'dir')
  const targets = [
    '', root, join(root, '.tools'), outside,
    `${root}/.tools/../e2e-object-store`,
    `${root}/.tools-sibling/e2e-object-store`,
    `${root}/.tools/objects`, `${root}/.tools/e2e-object-store-`,
    `${root}/.tools/e2e-object-store_backup`, `${root}/.tools/e2e-object-store-a.b`,
    externalLink, `${externalLink}/e2e-object-store-child`,
  ]
  for (const target of targets) {
    assertRejectedBeforeReset(runPreflight(root, { QMS_OBJECT_STORE_ROOT: target.replaceAll('\\', '/') }), /QMS_OBJECT_STORE_ROOT/)
  }
})

test('a symlinked .tools outside the repository is not an allowed reset root', (t) => {
  const root = sandbox(t)
  const repo = join(root, 'repo')
  mkdirSync(repo)
  symlinkSync(join(root, '.tools'), join(repo, '.tools'), process.platform === 'win32' ? 'junction' : 'dir')
  assertRejectedBeforeReset(runPreflight(repo), /QMS_OBJECT_STORE_ROOT/)
})

test('an occupied API port fails before DROP or rm without reusing or killing its owner', async (t) => {
  const root = sandbox(t)
  const server = await listen()
  try {
    assertRejectedBeforeReset(runPreflight(root, { QMS_HTTP_PORT: String(server.address().port) }), /QMS_HTTP_PORT.*(unavailable|in use|occupied)/i)
    assert.equal(server.listening, true)
  } finally { await close(server) }
})

test('dedicated database, free API port and canonical object-store paths pass preflight', async (t) => {
  const root = sandbox(t)
  const port = await freePort()
  for (const db of ['qms_e2e', 'qms_e2e_review_01', 'qms_e2e_'.padEnd(63, 'a')]) {
    for (const directory of ['e2e-object-store', 'e2e-object-store-Review_01']) {
      const result = runPreflight(root, {
        QMS_E2E_DB: db, QMS_HTTP_PORT: port,
        QMS_OBJECT_STORE_ROOT: `${root.replaceAll('\\', '/')}/.tools/unused/../${directory}`,
      })
      assert.equal(result.status, 0, result.stderr)
      assert.match(result.stdout, /FAKE_DROP\nFAKE_RM/)
      assert.ok(result.stdout.includes(`TARGET=${db}|http://127.0.0.1:${port}|`))
      assert.ok(result.stdout.trimEnd().endsWith(`/.tools/${directory}`))
      assert.doesNotMatch(result.stdout, /unused\/\.\./)
    }
  }
  const defaults = runPreflight(root, { QMS_HTTP_PORT: port })
  assert.equal(defaults.status, 0, defaults.stderr)
  assert.ok(defaults.stdout.includes(`TARGET=qms_e2e|http://127.0.0.1:${port}|`))
})

test('API readiness fails when its own process exits, even if health would succeed', () => {
  const start = source.indexOf('for _ in $(seq 1 90)')
  const end = source.indexOf('log "playwright acceptance suite"', start)
  assert.ok(start > 0 && end > start)
  const wait = source.slice(start, end)
  for (const [aliveChecks, expected] of [[0, 1], [1, 1], [100, 0]]) {
    const result = spawnSync('bash', ['-c', `
set -euo pipefail
checks=0
kill() { checks=$((checks + 1)); [ "$checks" -le "$ALIVE_CHECKS" ]; }
curl() { printf 'HEALTH_CALLED\\n' >&3; }
sleep() { :; }
exec 3>&1
${wait}
`], { encoding: 'utf8', env: { ...process.env, API_PID: '12345', API_BASE_URL: 'http://127.0.0.1:8081', ALIVE_CHECKS: String(aliveChecks) } })
    assert.equal(result.status, expected, result.stderr)
    if (aliveChecks === 0) assert.doesNotMatch(result.stdout, /HEALTH_CALLED/)
  }
})

test('Playwright uses dedicated defaults, strict Vite ports and never reuses a server', async () => {
  const { default: config } = await loadTestModule('../apps/web/playwright.config.ts')
  assert.equal(config.use.baseURL, 'http://127.0.0.1:5174')
  assert.equal(config.webServer.url, config.use.baseURL)
  assert.equal(config.webServer.reuseExistingServer, false)
  assert.match(config.webServer.command, /--port 5174\b/)
  assert.match(config.webServer.command, /--host 127\.0\.0\.1\b/)
  assert.match(config.webServer.command, /--strictPort\b/)
  assert.equal(config.webServer.env.E2E_API_BASE_URL, 'http://127.0.0.1:8081')
  const helper = await loadTestModule('../apps/web/e2e/support/api.ts')
  assert.equal(helper.apiBaseUrl, 'http://127.0.0.1:8081')
})

const invalidLocalUrls = [
  '', 'not-a-url', 'https://127.0.0.1:9000', 'http://example.com:9000',
  'http://0.0.0.0:9000', 'http://127.0.0.2:9000', 'http://127.1:9000',
  'http://2130706433:9000', 'http://localhost', 'http://localhost:0',
  'http://localhost:65536', 'http://localhost:9000/api', 'http://localhost:9000/.',
  'http://localhost:9000?x=1', 'http://localhost:9000?', 'http://localhost:9000#',
  'http://localhost:9000/#fragment', 'http://user:pass@localhost:9000',
  'http://@localhost:9000', ' http://localhost:9000', 'http://localhost:9000\n',
  'http://localhost:9000\\api',
]

test('Playwright rejects unsafe web targets before starting any server', async () => {
  for (const value of [...invalidLocalUrls, 'http://127.0.0.1:5173', 'http://localhost:05173/']) {
    await assert.rejects(loadTestModule('../apps/web/playwright.config.ts', { E2E_BASE_URL: value }), /E2E_BASE_URL/)
  }
})

test('Playwright and standalone API helpers reject unsafe API targets', async () => {
  for (const value of [...invalidLocalUrls, 'http://127.0.0.1:8080', 'http://localhost:08080/']) {
    for (const path of ['../apps/web/playwright.config.ts', '../apps/web/e2e/support/api.ts']) {
      await assert.rejects(loadTestModule(path, { E2E_API_BASE_URL: value }), /E2E_API_BASE_URL/)
    }
  }
})

test('validated custom local endpoints drive Vite command and API proxy environment', async () => {
  for (const [host, viteHost, port] of [['localhost', 'localhost', '9010'], ['127.0.0.1', '127.0.0.1', '80'], ['[::1]', '::1', '9012']]) {
    const url = `http://${host}:${port}`
    const env = { E2E_BASE_URL: `${url}/`, E2E_API_BASE_URL: `${url}/` }
    const { default: config } = await loadTestModule('../apps/web/playwright.config.ts', env)
    assert.equal(config.use.baseURL, url)
    assert.equal(config.webServer.url, url)
    assert.ok(config.webServer.command.includes(`--port ${port}`))
    assert.ok(config.webServer.command.includes(`--host ${viteHost}`))
    assert.match(config.webServer.command, /--strictPort\b/)
    assert.equal(config.webServer.reuseExistingServer, false)
    assert.equal(config.webServer.env.E2E_API_BASE_URL, url)
    const helper = await loadTestModule('../apps/web/e2e/support/api.ts', env)
    assert.equal(helper.apiBaseUrl, url)
  }
})

test('Windows import aliases use libname.dll.a and repeated runs do not create nested aliases', () => {
  const source = readFileSync(new URL('./e2e-acceptance.sh', import.meta.url), 'utf8')
  const start = source.indexOf('for lib in "$SELF_CONTAINED"')
  const end = source.indexOf('\ndone', start)
  assert.ok(start > 0 && end > start)
  const loop = source.slice(start, end + 5)
  const dir = mkdtempSync(join(tmpdir(), 'qms-import-alias-'))
  try {
    writeFileSync(join(dir, 'libkernel32.a'), 'synthetic import library')
    writeFileSync(join(dir, 'libuser32.dll.a'), 'existing alias')
    for (let run = 0; run < 2; run++) {
      const result = spawnSync('bash', ['-c', loop], { encoding: 'utf8', env: { ...process.env, SELF_CONTAINED: dir.replaceAll('\\', '/') } })
      assert.equal(result.status, 0, result.stderr)
      assert.deepEqual(readdirSync(dir).sort(), ['libkernel32.a', 'libkernel32.dll.a', 'libuser32.dll.a'])
      assert.equal(readFileSync(join(dir, 'libkernel32.dll.a'), 'utf8'), 'synthetic import library')
    }
  } finally { rmSync(dir, { recursive: true }) }
})

test('acceptance rejects pending control commands and failed residue queries', () => {
  const source = readFileSync(new URL('./e2e-acceptance.sh', import.meta.url), 'utf8')
  const start = source.indexOf('log "verify no pending control commands"')
  assert.ok(start > 0)
  const gate = source.slice(start)
  const setup = 'set -euo pipefail; log() { :; }; fake_psql() { printf "%s\\n" "$TEST_PENDING_COMMANDS"; return "$TEST_QUERY_EXIT"; }; '
  for (const [pending, queryExit, expected] of [['0', '0', 0], ['2', '0', 1], ['0', '2', 2]]) {
    const result = spawnSync('bash', ['-c', setup + gate], {
      encoding: 'utf8',
      env: { ...process.env, DB: 'qms_e2e', PSQL: 'fake_psql', TEST_PENDING_COMMANDS: pending, TEST_QUERY_EXIT: queryExit },
    })
    assert.equal(result.status, expected, result.stderr)
    if (pending === '2') assert.match(result.stderr, /2 pending control commands/)
  }
})
