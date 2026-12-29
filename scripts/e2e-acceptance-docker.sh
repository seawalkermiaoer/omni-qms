#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RUN="qms-e2e-$(date +%s)-$$"
IMAGE="${QMS_E2E_IMAGE:-omni-qms-api:e2e}"
DB="${QMS_E2E_DB:-qms_e2e}"
API_PORT="${QMS_HTTP_PORT:-8081}"
PG_PORT="${PGPORT:-55433}"
if [[ ! "$DB" =~ ^qms_e2e(_[a-z0-9_]+)?$ ]] || (( ${#DB} > 63 )); then
  printf 'QMS_E2E_DB must be qms_e2e or qms_e2e_[a-z0-9_]+.\n' >&2; exit 1
fi
for port in "$API_PORT" "$PG_PORT"; do
  if [[ ! "$port" =~ ^[1-9][0-9]{0,4}$ ]] || (( port > 65535 || port == 8080 )); then
    printf 'Acceptance ports must be 1..65535, excluding 8080.\n' >&2; exit 1
  fi
done
node - "$API_PORT" "$PG_PORT" <<'NODE'
const net = require('node:net')
for (const port of process.argv.slice(2).map(Number)) {
  const server = net.createServer()
  server.on('error', error => { console.error(`Acceptance port ${port} unavailable: ${error.code}`); process.exitCode = 1 })
  server.listen({ host: '127.0.0.1', port, exclusive: true }, () => server.close())
}
NODE
if [[ -z "${QMS_E2E_IMAGE:-}" ]]; then
  docker build -f "$ROOT/deploy/Dockerfile.api" -t "$IMAGE" "$ROOT"
fi
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/qms-e2e.XXXXXX")"
cleanup() {
  local ids
  ids="$(docker ps -aq --filter "label=qms.e2e.run=$RUN")"
  if [[ -n "$ids" ]]; then docker rm -f $ids >/dev/null; fi
  docker network rm "$RUN" >/dev/null 2>&1 || true
  docker volume rm "$RUN-objects" >/dev/null 2>&1 || true
  rm -rf "$SCRATCH"
}
trap cleanup EXIT
export QMS_E2E_RUN="$RUN" QMS_E2E_IMAGE="$IMAGE"
docker network create "$RUN" >/dev/null
docker run -d --name "$RUN-pg" --label "qms.e2e.run=$RUN" --network "$RUN" \
  -p "127.0.0.1:$PG_PORT:5432" -e POSTGRES_USER=qms -e POSTGRES_DB=postgres \
  -e POSTGRES_HOST_AUTH_METHOD=trust postgres:17-bookworm >/dev/null
ready=false
for _ in $(seq 1 60); do
  if docker exec "$RUN-pg" pg_isready -U qms -d postgres >/dev/null 2>&1; then ready=true; break; fi
  sleep 1
done
if [[ "$ready" != true ]]; then printf 'Acceptance PostgreSQL did not become ready.\n' >&2; exit 1; fi
docker run --rm --network "$RUN" "$IMAGE" qms-admin prepare \
  --database-url "postgres://qms@$RUN-pg:5432/postgres" --create-database "$DB" >/dev/null
export QMS_AGENT_TOKEN=test-agent-token-000000000001
export QMS_SOURCE_TOKEN=test-source-token-000000000001
export QMS_SOURCE_B_TOKEN=test-source-b-token-00000000001
export QMS_SECRET_ENCRYPTION_KEY="$(node -e 'process.stdout.write(require("node:crypto").randomBytes(32).toString("base64"))')"
TENANT=11111111-1111-1111-1111-111111111111
export E2E_WORKER_DATABASE_URL="postgres://qms_app@host.docker.internal:$PG_PORT/$DB"
export E2E_TENANT_A="$TENANT"
export E2E_API_BASE_URL="http://127.0.0.1:$API_PORT"
export E2E_WORKER_BIN="$SCRATCH/worker"
cat > "$E2E_WORKER_BIN" <<'WORKER'
#!/usr/bin/env bash
set -euo pipefail
export QMS_OUTBOX_ENDPOINTS="${QMS_OUTBOX_ENDPOINTS//127.0.0.1/host.docker.internal}"
exec docker run --rm --label "qms.e2e.run=$QMS_E2E_RUN" \
  -e QMS_DATABASE_URL -e QMS_OUTBOX_TENANT_ID -e QMS_OUTBOX_ENDPOINTS -e QMS_OUTBOX_WORKER_ID \
  -e QMS_OUTBOX_POLL_MS -e QMS_OUTBOX_BATCH_SIZE -e QMS_OUTBOX_LEASE_SECONDS -e QMS_OUTBOX_TIMEOUT_MS \
  "$QMS_E2E_IMAGE" qms-outbox-worker
WORKER
chmod 700 "$E2E_WORKER_BIN"
docker run -d --name "$RUN-api" --label "qms.e2e.run=$RUN" --network "$RUN" \
  -p "127.0.0.1:$API_PORT:8080" -v "$RUN-objects:/var/lib/qms/objects" \
  -e "QMS_DATABASE_URL=postgres://qms_app@$RUN-pg:5432/$DB" -e QMS_APP_ENV=development \
  -e QMS_HTTP_HOST=0.0.0.0 -e QMS_HTTP_PORT=8080 -e "QMS_PUBLIC_BASE_URL=http://localhost:$API_PORT" \
  -e QMS_AGENT_TOKEN -e QMS_SOURCE_TOKEN -e QMS_SOURCE_B_TOKEN -e QMS_SECRET_ENCRYPTION_KEY \
  -e "QMS_AGENT_TENANT_ID=$TENANT" -e "QMS_SOURCE_TENANT_ID=$TENANT" -e "QMS_SOURCE_B_TENANT_ID=$TENANT" \
  -e QMS_AGENT_ACTOR_ID=aaaa0000-0000-0000-0000-000000000002 \
  -e QMS_SOURCE_ACTOR_ID=aaaa0000-0000-0000-0000-000000000003 \
  -e QMS_SOURCE_B_ACTOR_ID=aaaa0000-0000-0000-0000-000000000006 \
  "$IMAGE" >/dev/null
ready=false
for _ in $(seq 1 60); do
  if curl -fsS "$E2E_API_BASE_URL/health" >/dev/null 2>&1; then ready=true; break; fi
  if [[ "$(docker inspect -f '{{.State.Running}}' "$RUN-api")" != true ]]; then
    docker logs "$RUN-api"; exit 1
  fi
  sleep 1
done
if [[ "$ready" != true ]]; then printf 'Acceptance API did not become ready.\n' >&2; exit 1; fi
cd "$ROOT/apps/web"
for round in 1 2; do
  printf '\n=== Playwright acceptance round %s (shared database) ===\n' "$round"
  npm run test:e2e -- "$@"
done
pending="$(docker exec "$RUN-pg" psql -U qms -d "$DB" -XAt -v ON_ERROR_STOP=1 \
  -c "SELECT count(*) FROM outbox_messages WHERE status='PENDING' AND cloudevent->'data'->>'target_source_system' IS NOT NULL")"
if [[ "$pending" != 0 ]]; then printf 'Acceptance left %s pending control commands.\n' "$pending" >&2; exit 1; fi
