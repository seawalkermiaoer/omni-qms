#!/usr/bin/env bash
set -euo pipefail
DEPLOY="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BUNDLE="${1:?Supply a backup bundle directory}"
DATABASE="${2:?Supply a new database named qms_restore_NAME}"
if [[ ! "$DATABASE" =~ ^qms_restore_[a-z0-9_]+$ ]] || (( ${#DATABASE} > 63 )); then
  printf 'Restore target must be a new qms_restore_NAME database (at most 63 characters).\n' >&2
  exit 1
fi
BUNDLE="$(cd "$BUNDLE" && pwd)"
COMPOSE=(docker compose --project-directory "$DEPLOY" --env-file "$DEPLOY/.env" -f "$DEPLOY/docker-compose.yml")
"${COMPOSE[@]}" run --rm --user 0:0 -v "$BUNDLE:/restore:ro" -v "${DATABASE}_objects:/restore-objects" \
  admin restore --create-database "$DATABASE" --backup /restore --object-store-root /restore-objects
printf 'Restored into isolated database %s and volume %s_objects. The live database is unchanged.\n' "$DATABASE" "$DATABASE"
