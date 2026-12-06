#!/usr/bin/env bash
# One-command acceptance run: provision a database, start the API, run Playwright.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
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
  alias="$SELF_CONTAINED/lib${name#lib}"
  alias="${alias%.a}.dll.a"
  [ -f "$alias" ] || cp "$lib" "$alias"
done

DB="${QMS_E2E_DB:-qms_e2e}"
API_PORT="${QMS_HTTP_PORT:-8080}"
API_BASE_URL="http://127.0.0.1:${API_PORT}"
SUPERUSER_URL="postgres://qms@127.0.0.1:${PGPORT}/postgres"
OBJECT_STORE_ROOT="${QMS_OBJECT_STORE_ROOT:-$ROOT/.tools/e2e-object-store}"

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
PGDATABASE=postgres "$PSQL" -q -c "DROP DATABASE IF EXISTS \"${DB}\" WITH (FORCE);"
rm -rf "$OBJECT_STORE_ROOT"

log "migrate and seed"
cargo run --quiet -p qms-api --bin qms-admin -- prepare \
  --database-url "$SUPERUSER_URL" \
  --create-database "$DB"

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
  if curl -fsS "${API_BASE_URL}/health" >/dev/null 2>&1; then break; fi
  sleep 1
done
curl -fsS "${API_BASE_URL}/health" >/dev/null

log "playwright acceptance suite"
cd "$ROOT/apps/web"
E2E_API_BASE_URL="$API_BASE_URL" npm run test:e2e -- "$@"
