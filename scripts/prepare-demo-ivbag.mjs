import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { COMPANY } from './demo-ivbag-data.mjs'
import { assertDemoTarget, demoPostgresEnv } from './demo-seed-safety.mjs'

const root = fileURLToPath(new URL('../', import.meta.url))
const database = process.env.DEMO_DATABASE_NAME
assertDemoTarget(process.env.DEMO_API_BASE_URL ?? 'http://127.0.0.1:8082', database)
const psql = `${root}/.tools/postgres/pgsql/bin/psql.exe`
const env = demoPostgresEnv()
const query = (db, sql) => execFileSync(psql, ['-XAt', '-v', 'ON_ERROR_STOP=1', '-d', db], { env, input: sql, encoding: 'utf8' }).trim()
assert.equal(query('postgres', `SELECT count(*) FROM pg_database WHERE datname = '${database}';`), '0', 'refusing to modify an existing database; choose a new demo name')
execFileSync(`${root}/target/debug/qms-admin.exe`, ['prepare', '--database-url', 'postgres://qms@127.0.0.1:55432/postgres', '--create-database', database], { cwd: root, env, stdio: ['ignore', 'ignore', 'inherit'] })
const sqlString = value => `'${value.replaceAll("'", "''")}'`
const names = [
  ['aaaa0000-0000-0000-0000-000000000001', '沈静'],
  ['aaaa0000-0000-0000-0000-000000000004', '顾建华'],
  ['aaaa0000-0000-0000-0000-000000000005', '陆明'],
  ['aaaa0000-0000-0000-0000-000000000002', '模拟质量草稿智能体（未执行模型）'],
  ['aaaa0000-0000-0000-0000-000000000003', '模拟 LIMS/WMS/MES 集成服务'],
  ['aaaa0000-0000-0000-0000-000000000006', '模拟 ERP/HR/LMS/OA/DMS 集成服务'],
]
query(database, `BEGIN;
UPDATE tenants SET code = 'RK-IVBAG', name = ${sqlString(COMPANY.name)} WHERE id = '11111111-1111-1111-1111-111111111111' AND is_demo = true;
${names.map(([id, name]) => `UPDATE actors SET display_name = ${sqlString(name)} WHERE id = '${id}' AND is_demo = true;`).join('\n')}
COMMIT;`)
execFileSync(process.execPath, [`${root}/scripts/demo-documents-sql.mjs`], { cwd: root, stdio: 'inherit' })
execFileSync(psql, ['-X', '-v', 'ON_ERROR_STOP=1', '-d', database, '-f', `${root}/.tools/demo-documents.sql`], { env, stdio: 'inherit' })
console.log(`Prepared isolated database ${database}; no existing database was reset.`)
