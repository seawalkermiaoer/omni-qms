#!/usr/bin/env bash
set -euo pipefail
DEPLOY="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PARENT="${1:?Supply an existing backup parent directory}"
PARENT="$(cd "$PARENT" && pwd)"
BUNDLE="qms-$(date -u +%Y%m%dT%H%M%SZ)"
COMPOSE=(docker compose --project-directory "$DEPLOY" --env-file "$DEPLOY/.env" -f "$DEPLOY/docker-compose.yml")
SERVICES=()
while IFS= read -r service; do
  case "$service" in api|worker) SERVICES+=("$service") ;; esac
done < <("${COMPOSE[@]}" ps --status running --services)
if (( ${#SERVICES[@]} )); then "${COMPOSE[@]}" stop "${SERVICES[@]}"; fi
trap 'if (( ${#SERVICES[@]} )); then "${COMPOSE[@]}" up -d "${SERVICES[@]}"; fi' EXIT
"${COMPOSE[@]}" run --rm --user 0:0 -v "$PARENT:/backups" admin backup --output "/backups/$BUNDLE"
printf 'Backup bundle: %s/%s\n' "$PARENT" "$BUNDLE"
