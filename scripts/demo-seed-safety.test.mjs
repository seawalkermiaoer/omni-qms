import test from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { seedKey, demoClock, commandDeadline, mappedFieldPaths, assertDemoTarget, verifyDemoIdentity, verifyDemoResults } from './demo-seed-safety.mjs'

test('operation identity includes Chinese text and does not depend on mutable payload', () => {
  const key = seedKey('POST', '/objects/RiskItem/records', '风险一')
  assert.equal(key, seedKey('POST', '/objects/RiskItem/records', '风险一', { changed: true }))
  assert.notEqual(key, seedKey('POST', '/objects/RiskItem/records', '风险二'))
  assert.notEqual(key, seedKey('PUT', '/objects/RiskItem/records', '风险一'))
  assert.match(key, /^[\x21-\x7e]+$/)
  assert.throws(() => seedKey('POST', '/events', undefined))
})

test('only a named isolated demo database and local non-development API are accepted', () => {
  assert.doesNotThrow(() => assertDemoTarget('http://127.0.0.1:8082', 'qms_demo_ivbag_review'))
  for (const [url, db] of [
    ['http://example.test:8082', 'qms_demo_ivbag'],
    ['http://127.0.0.1:8080', 'qms_demo_ivbag'],
    ['http://127.0.0.1:8082', 'qms'],
    ['http://127.0.0.1:8082', 'qms_e2e'],
    ['http://127.0.0.1:8082', undefined],
    ['http://127.0.0.1:8082/path', 'qms_demo_ivbag'],
  ]) assert.throws(() => assertDemoTarget(url, db))
})

test('seed and preparation commands reject the development database before connecting', () => {
  for (const script of ['seed-demo-ivbag.mjs', 'prepare-demo-ivbag.mjs']) {
    const result = spawnSync(process.execPath, ['--permission', `--allow-fs-read=${fileURLToPath(new URL('./', import.meta.url))}`, fileURLToPath(new URL(script, import.meta.url))], {
      encoding: 'utf8',
      env: { ...process.env, DEMO_DATABASE_NAME: 'qms', DEMO_API_BASE_URL: 'http://127.0.0.1:8082' },
    })
    assert.notEqual(result.status, 0)
    assert.match(result.stderr, /DEMO_DATABASE_NAME must name an isolated demo database/)
    assert.doesNotMatch(result.stderr, /ECONNREFUSED|psql.*failed|password|Bearer/)
  }
})

function inspectPostgresCommand(script, overrides) {
  const scripts = fileURLToPath(new URL('./', import.meta.url))
  const result = spawnSync(process.execPath, [
    '--permission', `--allow-fs-read=${scripts}`, '--input-type=module', '-e', `
      import childProcess from 'node:child_process';
      import { syncBuiltinESMExports } from 'node:module';
      childProcess.execFileSync = (file, args, options) => {
        const names = ['PGHOST', 'PGHOSTADDR', 'PGPORT', 'PGUSER', 'PGDATABASE', 'PGSERVICE', 'PGSERVICEFILE', 'PGOPTIONS'];
        console.log(JSON.stringify({ file, args, env: Object.fromEntries(Object.entries(options.env).filter(([name]) => names.includes(name.toUpperCase()))) }));
        throw new Error('CAPTURED_PSQL');
      };
      syncBuiltinESMExports();
      try { await import(${JSON.stringify(new URL(script, import.meta.url).href)}); }
      catch (error) { if (error.message !== 'CAPTURED_PSQL') throw error; }
    `,
  ], {
    encoding: 'utf8',
    env: { ...process.env, DEMO_DATABASE_NAME: 'qms_demo_ivbag_sandbox', DEMO_API_BASE_URL: 'http://127.0.0.1:8082', ...overrides },
  })
  assert.equal(result.error, undefined)
  assert.equal(result.status, 0, result.stderr)
  const command = JSON.parse(result.stdout)
  assert.match(command.file, /psql\.exe$/)
  return command
}

test('demo PostgreSQL commands pin the local server and discard inherited service routing', () => {
  for (const script of ['seed-demo-ivbag.mjs', 'prepare-demo-ivbag.mjs']) {
    const { env, args } = inspectPostgresCommand(script, {
      PGHOST: 'db.example.test', PGHOSTADDR: '192.0.2.1', PGPORT: '5432', PGUSER: 'postgres',
      PGDATABASE: 'qms', PGSERVICE: 'other-server', PGSERVICEFILE: 'synthetic-service.conf',
      PGOPTIONS: '-c search_path=other_schema',
    })
    assert.equal(env.PGHOST, '127.0.0.1')
    assert.equal(env.PGHOSTADDR, '127.0.0.1')
    assert.equal(env.PGPORT, '55432')
    assert.equal(env.PGUSER, 'qms')
    assert.ok(!Object.hasOwn(env, 'PGSERVICE'))
    assert.ok(!Object.hasOwn(env, 'PGSERVICEFILE'))
    if (script.startsWith('seed-')) {
      assert.equal(env.PGDATABASE, 'qms_demo_ivbag_sandbox')
      assert.equal(env.PGOPTIONS, '-c default_transaction_read_only=on')
    } else {
      assert.equal(args[args.indexOf('-d') + 1], 'postgres')
      assert.equal(env.PGOPTIONS, '')
    }
  }
})

test('mixed-case Windows PostgreSQL variables cannot survive the demo connection policy', () => {
  for (const script of ['seed-demo-ivbag.mjs', 'prepare-demo-ivbag.mjs']) {
    for (const overrides of [
      { PgService: 'other-server', PgServiceFile: 'synthetic-service.conf', PgHostAddr: '192.0.2.1', PgOptions: '-c search_path=other_schema' },
      { pgservice: 'other-server', pgservicefile: 'synthetic-service.conf', pghostaddr: '192.0.2.1', pgoptions: '-c search_path=other_schema' },
    ]) {
      const { env } = inspectPostgresCommand(script, overrides)
      assert.ok(Object.keys(env).every(name => name === name.toUpperCase()), 'noncanonical PostgreSQL environment variable survived')
      assert.ok(!Object.hasOwn(env, 'PGSERVICE'))
      assert.ok(!Object.hasOwn(env, 'PGSERVICEFILE'))
      assert.equal(env.PGHOSTADDR, '127.0.0.1')
    }
  }
})

test('an empty inherited PostgreSQL service is removed rather than resolved by libpq', () => {
  for (const script of ['seed-demo-ivbag.mjs', 'prepare-demo-ivbag.mjs']) {
    const { env } = inspectPostgresCommand(script, { PGSERVICE: '' })
    assert.ok(!Object.hasOwn(env, 'PGSERVICE'))
  }
})

test('demo names exceeding PostgreSQL identifier capacity fail before any subprocess', () => {
  assert.doesNotThrow(() => assertDemoTarget('http://127.0.0.1:8082', 'qms_demo_ivbag_'.padEnd(63, 'a')))
  assert.throws(() => assertDemoTarget('http://127.0.0.1:8082', 'qms_demo_ivbag_'.padEnd(64, 'a')), /63/)
})

test('database identity is verified by a read-only document request before any login', async () => {
  const document = { id: '69c9a1b6-2752-4e03-9ab6-926dc39b9bb4', tenant_id: 'tenant', doc_no: 'QM-2026', version: 'C.0', content_hash: 'hash' }
  let reads = 0
  const request = async (url, options) => {
    assert.equal(url, `http://127.0.0.1:8082/api/v1/documents/${document.id}`)
    assert.equal(options.method, 'GET')
    assert.equal(options.body, undefined)
    assert.equal(options.redirect, 'error')
    reads++
    return Response.json(document)
  }
  await verifyDemoIdentity('http://127.0.0.1:8082', document, 'synthetic', request)
  assert.equal(reads, 1)
  for (const response of [Response.json({}, { status: 404 }), Response.json({ ...document, id: 'another-db' }), Response.json({ ...document, content_hash: 'changed' })]) {
    await assert.rejects(verifyDemoIdentity('http://127.0.0.1:8082', document, 'synthetic', async () => response))
  }
  await assert.rejects(verifyDemoIdentity('http://127.0.0.1:8082', { ...document, id: 'cccc0000-0000-0000-0000-000000000001' }, 'synthetic', request))
  assert.equal(reads, 1)
})

test('first execution anchors deadlines, retries reuse the same clock across days', () => {
  const dir = mkdtempSync(join(tmpdir(), 'qms-seed-clock-'))
  try {
    const path = join(dir, 'clock.json')
    const first = demoClock(path, new Date('2026-12-09T12:00:00Z'))
    const retry = demoClock(path, new Date('2026-12-11T12:00:00Z'))
    assert.equal(first.toISOString(), '2026-12-09T12:00:00.000Z')
    assert.equal(retry.toISOString(), first.toISOString())
  } finally { rmSync(dir, { recursive: true }) }
})

test('field mapping covers nested records and arrays with kernel-compatible paths', () => {
  assert.deepEqual(mappedFieldPaths({ kind: 'RECALL', quantities: { allocations: [{ unit: '袋', quantity: 6 }, { category: 'HELD', unit: '袋' }], explanations: [] }, empty: {}, maybe: null, tags: ['a', 'b'] }), [
    'empty', 'kind', 'maybe', 'quantities.allocations[].category', 'quantities.allocations[].quantity', 'quantities.allocations[].unit', 'quantities.explanations[]', 'tags[]',
  ])
})

test('unissued commands get a future deadline after a delayed resume; issued payloads stay identical', () => {
  const later = new Date('2026-12-20T12:00:00Z')
  assert.equal(commandDeadline('', later), '2026-12-23T12:00:00.000Z')
  assert.equal(commandDeadline('2026-12-12 12:00:00+00', later), '2026-12-12T12:00:00.000Z')
})

const results = () => ({
  audit: { valid: true, checked: 20, broken_at_seq: null },
  oq: { checks: [{ id: 'audit', result: 'PASS' }], golden_loop: [{ id: 'loop', result: 'PASS' }] },
  trace: { complete: true, edges: [{ id: 'edge' }], blockers: [] },
  events: { items: [{ id: 'e1', status: 'CAPA_IN_PROGRESS' }] },
  expectedEvents: [{ id: 'e1', status: 'CAPA_IN_PROGRESS' }],
  commands: [{ id: 'c1', status: 'PUBLISHED' }],
  expectedCommandIds: ['c1'],
})

test('verifier checks verdicts, evidence presence and expected event states', () => {
  assert.doesNotThrow(() => verifyDemoResults(results()))
  for (const mutate of [
    r => { r.audit.valid = false },
    r => { r.audit.broken_at_seq = 1 },
    r => { r.audit.checked = 0 },
    r => { r.oq.checks = [] },
    r => { r.oq.checks[0].result = 'FAIL' },
    r => { r.oq.golden_loop[0].result = 'FAIL' },
    r => { r.trace.complete = false },
    r => { r.trace.edges = [] },
    r => { r.trace.blockers = [{ code: 'MISSING_LOT' }] },
    r => { r.events.items[0].status = 'CLOSED' },
    r => { r.events.items.push({ id: 'unexpected', status: 'OPEN' }) },
    r => { r.commands[0].status = 'PENDING' },
    r => { r.commands = [] },
    r => { r.commands.push({ id: 'unexpected', status: 'PUBLISHED' }) },
    r => { r.commands[0].id = 'wrong-command' },
  ]) {
    const r = results()
    mutate(r)
    assert.throws(() => verifyDemoResults(r))
  }
})
