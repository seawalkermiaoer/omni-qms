@echo off
rem Starts the local OMNI-QMS stack: bundled PostgreSQL, the Rust API and the Vite dev server.
rem Usage: run-dev.bat
setlocal
cd /d "%~dp0"
set "ROOT=%CD%"

set "PGBIN=%ROOT%\.tools\postgres\pgsql\bin"
set "PGDATA=%ROOT%\.tools\pgdata"

"%PGBIN%\pg_ctl.exe" -D "%PGDATA%" status >nul 2>&1
if errorlevel 1 (
  "%PGBIN%\pg_ctl.exe" -D "%PGDATA%" -l "%ROOT%\.tools\pg.log" -o "-p 55432 -c listen_addresses=127.0.0.1 -c timezone=UTC" start
  if errorlevel 1 echo postgres failed to start, see .tools\pg.log & exit /b 1
)

set "QMS_DATABASE_URL=postgres://qms_app@127.0.0.1:55432/qms"
set "QMS_APP_ENV=development"
set "QMS_HTTP_HOST=127.0.0.1"
set "QMS_HTTP_PORT=8080"
set "QMS_OBJECT_STORE_ROOT=%ROOT%\.tools\dev-object-store"
set "QMS_AGENT_TOKEN=test-agent-token-000000000001"
set "QMS_AGENT_ACTOR_ID=aaaa0000-0000-0000-0000-000000000002"
set "QMS_AGENT_TENANT_ID=11111111-1111-1111-1111-111111111111"
set "QMS_SOURCE_TOKEN=test-source-token-000000000001"
set "QMS_SOURCE_ACTOR_ID=aaaa0000-0000-0000-0000-000000000003"
set "QMS_SOURCE_TENANT_ID=11111111-1111-1111-1111-111111111111"

if not exist "%ROOT%\target\debug\qms-api.exe" echo missing target\debug\qms-api.exe, run cargo build first & exit /b 1
start "omni-qms-api" "%ROOT%\target\debug\qms-api.exe"

start "omni-qms-web" /D "%ROOT%\apps\web" "C:\Program Files\nodejs\node.exe" "%ROOT%\apps\web\node_modules\vite\bin\vite.js" --host 127.0.0.1 --port 5173

echo api  http://127.0.0.1:8080/health
echo web  http://127.0.0.1:5173/
