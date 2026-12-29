#!/usr/bin/env bash
set -euo pipefail
DEPLOY="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
COMPOSE=(docker compose --project-directory "$DEPLOY" --env-file "$DEPLOY/.env" -f "$DEPLOY/docker-compose.yml")
if [[ ! -f "$DEPLOY/.env" ]]; then
  printf 'Create deploy/.env from deploy/.env.example and supply passwords and encryption key.\n' >&2
  exit 1
fi
if (( $# < 4 )); then
  printf 'Usage: bash deploy/scripts/init.sh COMPANY_NAME TENANT_CODE ADMIN_EMAIL ADMIN_NAME [FACTORY_CODE] [FACTORY_NAME]\n' >&2
  exit 1
fi
"${COMPOSE[@]}" config -q
"${COMPOSE[@]}" build db api web
"${COMPOSE[@]}" up -d db
"${COMPOSE[@]}" run --rm migrate
"${COMPOSE[@]}" run --rm admin init-standalone \
  --company-name "$1" --tenant-code "$2" --admin-email "$3" --admin-name "$4" \
  --default-site-code "${5:-MAIN}" --default-site-name "${6:-Main factory}"
"${COMPOSE[@]}" up -d api web
printf 'Standalone deployment started. Check docker compose ps and /health before use.\n'
