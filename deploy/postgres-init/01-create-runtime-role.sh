#!/usr/bin/env bash
set -euo pipefail
: "${QMS_APP_DATABASE_PASSWORD:?Runtime database password is required}"
psql --username "$POSTGRES_USER" --dbname "$POSTGRES_DB" -X -q -v ON_ERROR_STOP=1 <<'SQL'
\getenv app_password QMS_APP_DATABASE_PASSWORD
SELECT format('CREATE ROLE qms_app LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS PASSWORD %L', :'app_password') \gexec
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
SQL
