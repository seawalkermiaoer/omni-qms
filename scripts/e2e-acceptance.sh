#!/usr/bin/env bash
# One-command acceptance run: provision a database, start the API, run Playwright.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) ;;
  *) exec bash "$ROOT/scripts/e2e-acceptance-docker.sh" "$@" ;;
esac
export PATH="/c/Program Files/nodejs:$ROOT/.tools/cargo/bin:$PATH"
export RUSTUP_HOME="$ROOT/.tools/rustup"
export CARGO_HOME="$ROOT/.tools/cargo"
export RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-gnu

PSQL="$ROOT/.tools/postgres/pgsql/bin/psql.exe"
export PGHOST="${PGHOST:-127.0.0.1}"
export PGPORT="${PGPORT:-55432}"
export PGUSER="${PGUSER:-qms}"

# The bundled windows-gnu toolchain ships no GNU assembler, so dlltool cannot
# build raw-dylib import libraries. The workspace patches windows-link to use
# plain imports, and std still asks the linker for `kernel32.dll`, so every
# self-contained import library also needs a `lib<name>.dll.a` alias.
SELF_CONTAINED="$ROOT/.tools/rustup/toolchains/$RUSTUP_TOOLCHAIN/lib/rustlib/x86_64-pc-windows-gnu/lib/self-contained"
for lib in "$SELF_CONTAINED"/lib*.a; do
  name="$(basename "$lib")"
  case "$name" in *.dll.a) continue ;; esac
  alias="${lib%.a}.dll.a"
  [ -f "$alias" ] || cp "$lib" "$alias"
done

DB="${QMS_E2E_DB-qms_e2e}"
API_PORT="${QMS_HTTP_PORT-8081}"
OBJECT_STORE_ROOT="${QMS_OBJECT_STORE_ROOT-$ROOT/.tools/e2e-object-store}"

# Bash is case-sensitive, but Windows libpq environment lookup is not.
while IFS= read -r pg_name; do
  case "${pg_name^^}" in
    PGHOST|PGHOSTADDR|PGPORT|PGUSER|PGDATABASE|PGSERVICE|PGSERVICEFILE|PGOPTIONS)
      if [[ "$pg_name" != "${pg_name^^}" ]]; then
        printf 'Noncanonical PostgreSQL environment variable %s; use uppercase names\n' "$pg_name" >&2
        exit 1
      fi
      ;;
  esac
done < <(compgen -e)

# DROP and migration must address the same local PostgreSQL instance.
if [[ "$PGHOST" != '127.0.0.1' || "$PGUSER" != 'qms' || -n "${PGSERVICE-}" ]] ||
   [[ -n "${PGHOSTADDR-}" && "$PGHOSTADDR" != '127.0.0.1' ]]; then
  printf 'PGHOST/PGHOSTADDR must target 127.0.0.1, PGUSER must be qms, and PGSERVICE must be unset\n' >&2
  exit 1
fi
unset PGSERVICE PGSERVICEFILE PGOPTIONS
if [[ ! "$PGPORT" =~ ^[0-9]{1,5}$ ]]; then
  printf 'PGPORT must be an integer from 1 to 65535\n' >&2
  exit 1
fi
PGPORT=$((10#$PGPORT))
if (( PGPORT < 1 || PGPORT > 65535 )); then
  printf 'PGPORT must be an integer from 1 to 65535\n' >&2
  exit 1
fi
if [[ ! "$DB" =~ ^qms_e2e(_[a-z0-9_]+)?$ ]] || (( ${#DB} > 63 )); then
  printf 'QMS_E2E_DB must be qms_e2e or qms_e2e_[a-z0-9_]+, at most 63 bytes\n' >&2
  exit 1
fi
if [[ ! "$API_PORT" =~ ^[0-9]{1,5}$ ]]; then
  printf 'QMS_HTTP_PORT must be an integer from 1 to 65535, excluding 8080\n' >&2
  exit 1
fi
API_PORT=$((10#$API_PORT))
if (( API_PORT < 1 || API_PORT > 65535 || API_PORT == 8080 )); then
  printf 'QMS_HTTP_PORT must be an integer from 1 to 65535, excluding 8080\n' >&2
  exit 1
fi
API_BASE_URL="http://127.0.0.1:${API_PORT}"
SUPERUSER_URL="postgres://qms@127.0.0.1:${PGPORT}/postgres"

REPO_ROOT="$(realpath -e -- "$ROOT")"
if ! OBJECT_STORE_ROOT="$(realpath -m -- "$OBJECT_STORE_ROOT")"; then
  printf 'QMS_OBJECT_STORE_ROOT cannot be resolved safely\n' >&2
  exit 1
fi
# A symlinked .tools outside the repository is never an allowed deletion root.
if [[ "${OBJECT_STORE_ROOT%/*}" != "$REPO_ROOT/.tools" ]] ||
   [[ ! "${OBJECT_STORE_ROOT##*/}" =~ ^e2e-object-store(-[a-zA-Z0-9_-]+)?$ ]]; then
  printf 'QMS_OBJECT_STORE_ROOT must resolve inside this repository .tools to e2e-object-store or e2e-object-store-[a-zA-Z0-9_-]+\n' >&2
  exit 1
fi

# Probe the exact API bind address. Never stop or reuse another port owner.
node - "$API_PORT" <<'NODE'
const { createServer } = require('node:net')
const port = Number(process.argv[2])
const probe = createServer()
probe.once('error', (error) => {
  console.error(`QMS_HTTP_PORT ${port} is unavailable: ${error.code}`)
  process.exitCode = 1
})
probe.listen({ host: '127.0.0.1', port, exclusive: true }, () => probe.close())
NODE

TENANT_A="11111111-1111-1111-1111-111111111111"
AGENT_ACTOR="aaaa0000-0000-0000-0000-000000000002"
SOURCE_ACTOR="aaaa0000-0000-0000-0000-000000000003"
SOURCE_B_ACTOR="aaaa0000-0000-0000-0000-000000000006"
AGENT_TOKEN="test-agent-token-000000000001"
SOURCE_TOKEN="test-source-token-000000000001"
SOURCE_B_TOKEN="test-source-b-token-00000000001"
# The Playwright process drives the agent and source-system identities itself.
export QMS_AGENT_TOKEN="$AGENT_TOKEN"
export QMS_SOURCE_TOKEN="$SOURCE_TOKEN"
export QMS_SOURCE_B_TOKEN="$SOURCE_B_TOKEN"

log() { printf '\n=== %s ===\n' "$1"; }

log "reset database ${DB}"
PGDATABASE=postgres "$PSQL" -X -q -v ON_ERROR_STOP=1 -c "DROP DATABASE IF EXISTS \"${DB}\" WITH (FORCE);"
rm -rf "$OBJECT_STORE_ROOT"

log "migrate and seed"
cargo run --quiet -p qms-api --bin qms-admin -- prepare \
  --database-url "$SUPERUSER_URL" \
  --create-database "$DB" >/dev/null

log "build the outbox worker"
cargo build --quiet -p qms-api --bin qms-outbox-worker
WORKER_BIN="${CARGO_TARGET_DIR:-$ROOT/target}/debug/qms-outbox-worker"
[ -f "$WORKER_BIN.exe" ] && WORKER_BIN="$WORKER_BIN.exe"
export E2E_WORKER_BIN="$WORKER_BIN"
export E2E_WORKER_DATABASE_URL="postgres://qms_app@127.0.0.1:${PGPORT}/${DB}"
export E2E_TENANT_A="$TENANT_A"

log "start API on ${API_BASE_URL}"
QMS_DATABASE_URL="postgres://qms_app@127.0.0.1:${PGPORT}/${DB}" \
QMS_APP_ENV=development \
QMS_HTTP_HOST=127.0.0.1 \
QMS_HTTP_PORT="$API_PORT" \
QMS_AGENT_TOKEN="$AGENT_TOKEN" \
QMS_AGENT_ACTOR_ID="$AGENT_ACTOR" \
QMS_AGENT_TENANT_ID="$TENANT_A" \
QMS_SOURCE_TOKEN="$SOURCE_TOKEN" \
QMS_SOURCE_ACTOR_ID="$SOURCE_ACTOR" \
QMS_SOURCE_TENANT_ID="$TENANT_A" \
QMS_SOURCE_B_TOKEN="$SOURCE_B_TOKEN" \
QMS_SOURCE_B_ACTOR_ID="$SOURCE_B_ACTOR" \
QMS_SOURCE_B_TENANT_ID="$TENANT_A" \
QMS_SESSION_TTL_SECONDS=3600 \
QMS_OBJECT_STORE_ROOT="$OBJECT_STORE_ROOT" \
  cargo run --quiet -p qms-api --bin qms-api &
API_PID=$!
trap 'kill "$API_PID" 2>/dev/null || true' EXIT

for _ in $(seq 1 90); do
  if ! kill -0 "$API_PID" 2>/dev/null; then
    printf 'Acceptance API exited before becoming ready\n' >&2
    exit 1
  fi
  if curl -fsS "${API_BASE_URL}/health" >/dev/null 2>&1; then break; fi
  sleep 1
done
if ! kill -0 "$API_PID" 2>/dev/null; then
  printf 'Acceptance API exited before becoming ready\n' >&2
  exit 1
fi
curl -fsS "${API_BASE_URL}/health" >/dev/null
if ! kill -0 "$API_PID" 2>/dev/null; then
  printf 'Acceptance API exited during its readiness check\n' >&2
  exit 1
fi

log "playwright acceptance suite"
cd "$ROOT/apps/web"
E2E_API_BASE_URL="$API_BASE_URL" npm run test:e2e -- "$@"

log "verify no pending control commands"
PENDING_COMMANDS="$(PGDATABASE="$DB" "$PSQL" -X -At -v ON_ERROR_STOP=1 -c "SELECT count(*) FROM outbox_messages WHERE status = 'PENDING' AND cloudevent->'data'->>'target_source_system' IS NOT NULL")"
if [ "$PENDING_COMMANDS" != "0" ]; then
  printf 'Acceptance left %s pending control commands\n' "$PENDING_COMMANDS" >&2
  exit 1
fi
