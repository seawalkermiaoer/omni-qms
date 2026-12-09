import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'

export function seedKey(method, path, operation) {
  assert.equal(typeof operation, 'string', 'every mutation needs a stable operation identity')
  assert.ok(operation.length > 0)
  return `ivbag-${createHash('sha256').update(JSON.stringify([method, path, operation])).digest('hex')}`
}

export function assertDemoTarget(base, database) {
  const url = new URL(base)
  assert.ok(url.protocol === 'http:' && url.hostname === '127.0.0.1', 'demo writes require loopback HTTP')
  assert.ok(url.port && url.port !== '8080', 'refusing the development API or an implicit port')
  assert.ok(url.pathname === '/' && !url.search && !url.hash && !url.username && !url.password)
  assert.match(database ?? '', /^qms_demo_ivbag(?:_[a-z0-9_]+)?$/, 'DEMO_DATABASE_NAME must name an isolated demo database')
  assert.ok(database.length <= 63, 'DEMO_DATABASE_NAME must not exceed 63 bytes')
}

export function demoPostgresEnv(environment = process.env) {
  const inherited = Object.entries(environment).filter(([name]) =>
    !/^PG(?:HOST(?:ADDR)?|PORT|USER|DATABASE|SERVICE(?:FILE)?|OPTIONS|CLIENTENCODING)$/i.test(name))
  return {
    ...Object.fromEntries(inherited),
    PGHOST: '127.0.0.1', PGHOSTADDR: '127.0.0.1', PGPORT: '55432', PGUSER: 'qms',
    PGCLIENTENCODING: 'UTF8', PGOPTIONS: '',
  }
}

export function demoClock(path, now = new Date()) {
  try {
    writeFileSync(path, JSON.stringify({ started_at: now.toISOString() }), { flag: 'wx' })
  } catch (error) {
    if (error.code !== 'EEXIST') throw error
  }
  const clock = new Date(JSON.parse(readFileSync(path, 'utf8')).started_at)
  assert.ok(Number.isFinite(clock.getTime()), 'invalid demo clock')
  return clock
}

export async function verifyDemoIdentity(base, document, token, request = fetch) {
  assert.match(document?.id ?? '', /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/, 'prepare a new demo database with a unique identity')
  const response = await request(`${base}/api/v1/documents/${document.id}`, {
    method: 'GET', redirect: 'error', headers: { Authorization: `Bearer ${token}` },
  })
  assert.equal(response.status, 200, 'API is not connected to the verified demo database')
  const actual = await response.json()
  for (const field of ['id', 'tenant_id', 'doc_no', 'version', 'content_hash']) {
    assert.equal(actual[field], document[field], `demo identity mismatch: ${field}`)
  }
}

export function mappedFieldPaths(value, prefix = '') {
  if (Array.isArray(value)) {
    const path = `${prefix}[]`
    return [...new Set(value.length ? value.flatMap(item => mappedFieldPaths(item, path)) : [path])].sort()
  }
  if (value !== null && typeof value === 'object' && Object.keys(value).length) {
    return [...new Set(Object.entries(value).flatMap(([key, child]) => mappedFieldPaths(child, prefix ? `${prefix}.${key}` : key)))].sort()
  }
  return prefix ? [prefix] : []
}

export function commandDeadline(persisted, now = new Date()) {
  return persisted ? new Date(persisted).toISOString() : new Date(now.getTime() + 3 * 86_400_000).toISOString()
}

export function verifyDemoResults({ audit, oq, trace, events, expectedEvents, commands, expectedCommandIds }) {
  assert.deepEqual(commands.map(c => c.id).sort(), [...expectedCommandIds].sort(), 'unexpected or missing control commands')
  assert.ok(commands.every(c => c.status === 'PUBLISHED'), 'simulated control commands must be delivered')
  assert.equal(audit.valid, true, 'audit chain must be valid')
  assert.equal(audit.broken_at_seq, null, 'audit chain has a break')
  assert.ok(audit.checked > 0, 'audit chain must contain evidence')
  for (const [name, checks] of [['checks', oq.checks], ['golden_loop', oq.golden_loop]]) {
    assert.ok(Array.isArray(checks) && checks.length > 0, `OQ ${name} is missing`)
    assert.ok(checks.every(c => c.result === 'PASS'), `OQ ${name} failed: ${JSON.stringify(checks.filter(c => c.result !== 'PASS'))}`)
  }
  assert.equal(trace.complete, true, 'upstream genealogy must be complete')
  assert.deepEqual(trace.blockers, [], 'genealogy has blockers')
  assert.ok(trace.edges.length > 0, 'empty genealogy is not evidence of coverage')
  assert.equal(events.items.length, expectedEvents.length, 'unexpected or missing events')
  for (const expected of expectedEvents) {
    assert.equal(events.items.find(e => e.id === expected.id)?.status, expected.status, `event ${expected.id}`)
  }
}
