//! `qms-admin` — privileged tenant admission and credential maintenance, plus
//! E2E preparation and backup/restore evidence for the acceptance gates.
//!
//! Commands:
//!   qms-admin migrate [--database-url URL] [--create-database NAME]
//!   qms-admin seed    [--database-url URL]
//!   qms-admin prepare [--database-url URL] [--create-database NAME]
//!   qms-admin backup  --database-url URL --output DIR [--object-store-root DIR]
//!   qms-admin restore --database-url URL --backup DIR [--create-database NAME]
//!                     [--object-store-root DIR]
//!
//! `--database-url` defaults to `$QMS_ADMIN_DATABASE_URL`, then to
//! `$QMS_DATABASE_URL` for legacy maintenance only. Admission commands require
//! an explicitly supplied privileged URL or `$QMS_ADMIN_DATABASE_URL`; they
//! never fall back to the runtime URL or mutate database roles/configuration.
//!
//! `prepare` = `migrate` + `seed`. It is idempotent for `migrate`; `seed`
//! refuses to run twice against the same database.
//!
//! `backup` writes a self-describing bundle: the database dump, a copy of the
//! content-addressed object store and a manifest that records the SM3 digest of
//! every file plus the row count of every table. `restore` verifies the whole
//! bundle against that manifest before it touches anything, refuses a target
//! database that already contains tables and re-checks the row counts after
//! loading, so a restored environment can be shown to hold the same records.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;

use qms_api::config::ObjectStoreConfig;
use qms_api::db::run_migrations;
use qms_api::seed::{seed, SeedOptions};
use qms_api::storage::{build_backend, ObjectBackend};
use qms_api::tenant_admin::{
    self, ConfigureSso, CreateActor, CreateTenant, InitStandalone, SetBranding, UpsertSite,
};
use qms_kernel::canonical::sm3_hex;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use uuid::Uuid;

const APP_ROLE: &str = "qms_app";

const TENANT_A: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
const TENANT_B: Uuid = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
const QA_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0001);
const AGENT_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0002);
const SOURCE_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0003);
const SOURCE_B_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0006);
const DIRECTOR_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0004);
const OPERATOR_ACTOR_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0005);
const TENANT_B_ACTOR_ID: Uuid = Uuid::from_u128(0xbbbb_0000_0000_0000_0000_0000_0000_0001);

const QA_EMAIL: &str = "qa@example.test";
const QA_PASSWORD: &str = "QaPass123!";
const DIRECTOR_EMAIL: &str = "director@example.test";
const DIRECTOR_PASSWORD: &str = "Director456!";
const OPERATOR_EMAIL: &str = "operator@example.test";
const OPERATOR_PASSWORD: &str = "Operator789!";
const TENANT_B_EMAIL: &str = "qa-b@example.test";
const TENANT_B_PASSWORD: &str = "QaPass456!";

const AGENT_TOKEN: &str = "test-agent-token-000000000001";
const SOURCE_TOKEN: &str = "test-source-token-000000000001";

fn usage() -> &'static str {
    "usage: qms-admin <command> [options]\n\
     \n\
     maintenance: migrate | seed | prepare | backup | restore\n\
     admission (separate privileged admin URL required):\n\
       init-standalone --company-name NAME --tenant-code CODE --admin-email EMAIL --admin-name NAME\n\
                       [--display-name TEXT] [--short-name TEXT] [--subtitle TEXT] [--logo-badge TEXT]\n\
                       [--default-site-code CODE] [--default-site-name NAME]\n\
       set-branding --tenant-id ID [--display-name TEXT] [--short-name TEXT] [--subtitle TEXT] [--logo-badge TEXT]\n\
       upsert-site --tenant-id ID --code CODE --name NAME [--short-name TEXT] [--status ACTIVE|INACTIVE]\n\
       configure-sso --tenant-id ID --provider DINGTALK|FEISHU|WECOM --client-id ID\n\
                     [--enabled true|false] [--display-name TEXT] [--corp-id ID] [--agent-id ID]\n\
                     [--api-base-url https://open.feishu.cn|https://open.larksuite.com]\n\
       create-tenant --company-name NAME --tenant-code CODE --admin-email EMAIL --admin-name NAME\n\
       create-actor --tenant-id ID --name NAME --email EMAIL --kind HUMAN|AGENT|SYSTEM\n\
                    --max-gate G0|G1|G2|G3 --roles LIST --source-systems LIST [--site-scope LIST] [--sso-only true|false]\n\
       set-tenant-status --tenant-id ID --status ACTIVE|SUSPENDED|ARCHIVED --reason TEXT\n\
       issue-machine-token --tenant-id ID --actor-id ID --expires-in-seconds SECONDS\n\
       revoke-machine-token --tenant-id ID --credential-id ID --reason TEXT\n\
     LIST is comma-separated; an explicitly empty LIST grants no roles/source systems.\n\
     Initial tenant admin is HUMAN, G0, TENANT_ADMIN only (no quality approval grant).\n\
     AGENT ceiling is G1, SYSTEM ceiling is G2; machine TTL is 1..2592000 seconds.\n\
     \n\
     options:\n\
       --database-url URL       superuser connection (default $QMS_ADMIN_DATABASE_URL)\n\
       --create-database NAME   create the database before migrating or restoring\n\
       --output DIR             backup bundle directory (backup)\n\
       --backup DIR             backup bundle directory (restore)\n\
       --object-store-root DIR  content-addressed object store (default $QMS_OBJECT_STORE_ROOT)\n\
     \n\
     environment:\n\
       QMS_ADMIN_DATABASE_URL  superuser connection used to create the role and migrate\n\
       QMS_DATABASE_URL        fallback for legacy maintenance only, never admission\n\
       QMS_INITIAL_ADMIN_PASSWORD  initial HUMAN tenant-admin password (create-tenant)\n\
       QMS_INITIAL_ACTOR_PASSWORD  HUMAN password (create-actor only)\n\
       QMS_MACHINE_TOKEN       operator-injected random secret >=32 chars (never printed)\n\
       QMS_OBJECT_STORE_ROOT   object store root when --object-store-root is not passed\n\
       QMS_PG_BIN              directory that holds pg_dump and psql\n"
}

struct Args {
    command: String,
    database_url: Option<String>,
    create_database: Option<String>,
    output: Option<String>,
    backup: Option<String>,
    object_store_root: Option<String>,
    admission: BTreeMap<String, String>,
}

fn parse_args() -> Result<Args, String> {
    let mut command: Option<String> = None;
    let mut database_url: Option<String> = None;
    let mut create_database: Option<String> = None;
    let mut output: Option<String> = None;
    let mut backup: Option<String> = None;
    let mut object_store_root: Option<String> = None;
    let mut admission = BTreeMap::new();

    let mut iterator = std::env::args().skip(1);
    while let Some(argument) = iterator.next() {
        match argument.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--database-url" => {
                database_url = Some(
                    iterator
                        .next()
                        .ok_or_else(|| "--database-url needs a value".to_string())?,
                );
            }
            "--create-database" => {
                create_database = Some(
                    iterator
                        .next()
                        .ok_or_else(|| "--create-database needs a value".to_string())?,
                );
            }
            "--output" => {
                output = Some(
                    iterator
                        .next()
                        .ok_or_else(|| "--output needs a value".to_string())?,
                );
            }
            "--backup" => {
                backup = Some(
                    iterator
                        .next()
                        .ok_or_else(|| "--backup needs a value".to_string())?,
                );
            }
            "--object-store-root" => {
                object_store_root = Some(
                    iterator
                        .next()
                        .ok_or_else(|| "--object-store-root needs a value".to_string())?,
                );
            }
            flag @ ("--company-name"
            | "--tenant-code"
            | "--admin-email"
            | "--admin-name"
            | "--tenant-id"
            | "--name"
            | "--email"
            | "--kind"
            | "--max-gate"
            | "--roles"
            | "--source-systems"
            | "--site-scope"
            | "--sso-only"
            | "--display-name"
            | "--short-name"
            | "--subtitle"
            | "--logo-badge"
            | "--default-site-code"
            | "--default-site-name"
            | "--code"
            | "--provider"
            | "--enabled"
            | "--client-id"
            | "--corp-id"
            | "--agent-id"
            | "--api-base-url"
            | "--status"
            | "--reason"
            | "--actor-id"
            | "--credential-id"
            | "--expires-in-seconds") => {
                let value = iterator
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                if admission.insert(flag.to_string(), value).is_some() {
                    return Err(format!("{flag} may only be passed once"));
                }
            }
            other if other.starts_with('-') => {
                // Do not echo an accidental --password=SECRET or --token=SECRET.
                return Err(
                    "unknown flag; passwords/tokens are accepted only from environment".to_string(),
                );
            }
            other => {
                if command.is_some() {
                    return Err("unexpected positional argument".to_string());
                }
                command = Some(other.to_string());
            }
        }
    }

    let command = command.ok_or_else(|| "a command is required".to_string())?;
    Ok(Args {
        command,
        database_url,
        create_database,
        output,
        backup,
        object_store_root,
        admission,
    })
}

fn is_admission_command(command: &str) -> bool {
    matches!(
        command,
        "init-standalone"
            | "set-branding"
            | "upsert-site"
            | "configure-sso"
            | "create-tenant"
            | "create-actor"
            | "set-tenant-status"
            | "issue-machine-token"
            | "revoke-machine-token"
    )
}

fn resolve_url(args: &Args) -> Result<String, String> {
    args.database_url
        .clone()
        .or_else(|| std::env::var("QMS_ADMIN_DATABASE_URL").ok())
        .or_else(|| {
            if is_admission_command(&args.command) {
                None
            } else {
                std::env::var("QMS_DATABASE_URL").ok()
            }
        })
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            "no database url: pass --database-url or set QMS_ADMIN_DATABASE_URL".to_string()
        })
}

fn validate_command_options(args: &Args) -> Result<(), String> {
    let (required_flags, optional_flags): (&[&str], &[&str]) = match args.command.as_str() {
        "init-standalone" => (
            &[
                "--company-name",
                "--tenant-code",
                "--admin-email",
                "--admin-name",
            ],
            &[
                "--display-name",
                "--short-name",
                "--subtitle",
                "--logo-badge",
                "--default-site-code",
                "--default-site-name",
            ],
        ),
        "set-branding" => (
            &["--tenant-id"],
            &[
                "--display-name",
                "--short-name",
                "--subtitle",
                "--logo-badge",
            ],
        ),
        "upsert-site" => (
            &["--tenant-id", "--code", "--name"],
            &["--short-name", "--status"],
        ),
        "configure-sso" => (
            &["--tenant-id", "--provider", "--client-id"],
            &[
                "--enabled",
                "--display-name",
                "--corp-id",
                "--agent-id",
                "--api-base-url",
            ],
        ),
        "create-tenant" => (
            &[
                "--company-name",
                "--tenant-code",
                "--admin-email",
                "--admin-name",
            ],
            &[],
        ),
        "create-actor" => (
            &[
                "--tenant-id",
                "--name",
                "--email",
                "--kind",
                "--max-gate",
                "--roles",
                "--source-systems",
            ],
            &["--site-scope", "--sso-only"],
        ),
        "set-tenant-status" => (&["--tenant-id", "--status", "--reason"], &[]),
        "issue-machine-token" => (&["--tenant-id", "--actor-id", "--expires-in-seconds"], &[]),
        "revoke-machine-token" => (&["--tenant-id", "--credential-id", "--reason"], &[]),
        "migrate" | "seed" | "prepare" | "backup" | "restore" => {
            if !args.admission.is_empty() {
                return Err("admission flags cannot be used with maintenance commands".to_string());
            }
            return Ok(());
        }
        _ => return Err("unknown command".to_string()),
    };
    if args.create_database.is_some()
        || args.output.is_some()
        || args.backup.is_some()
        || args.object_store_root.is_some()
    {
        return Err(
            "admission commands cannot use database creation, backup or object store flags"
                .to_string(),
        );
    }
    for flag in args.admission.keys() {
        if !required_flags.contains(&flag.as_str()) && !optional_flags.contains(&flag.as_str()) {
            return Err(format!("{flag} is not valid for this command"));
        }
    }
    for flag in required_flags {
        required(args, flag)?;
    }
    Ok(())
}

fn optional<'a>(args: &'a Args, flag: &str) -> Option<&'a str> {
    args.admission.get(flag).map(String::as_str)
}

fn parse_bool_flag(raw: Option<&str>, default: bool, flag: &str) -> Result<bool, String> {
    match raw {
        None => Ok(default),
        Some("true" | "1" | "yes") => Ok(true),
        Some("false" | "0" | "no") => Ok(false),
        Some(_) => Err(format!("{flag} must be true or false")),
    }
}

fn required<'a>(args: &'a Args, flag: &str) -> Result<&'a str, String> {
    args.admission
        .get(flag)
        .map(String::as_str)
        .ok_or_else(|| format!("{flag} is required"))
}

fn uuid_argument(args: &Args, flag: &str) -> Result<Uuid, String> {
    Uuid::parse_str(required(args, flag)?).map_err(|_| format!("{flag} must be a UUID"))
}

fn environment_secret(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("{name} must be supplied through the environment"))
}

fn comma_list(value: &str, flag: &str) -> Result<Vec<String>, String> {
    if value.is_empty() {
        return Ok(Vec::new());
    }
    value
        .split(',')
        .map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                Err(format!("{flag} contains a blank entry"))
            } else {
                Ok(entry.to_string())
            }
        })
        .collect()
}

async fn admission_command(args: &Args, url: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        // A connection error must not echo the URL or its credentials.
        .map_err(|_| "could not connect to the privileged administration database".to_string())?;
    let result = async {
        match args.command.as_str() {
            "init-standalone" => {
                let password = environment_secret("QMS_INITIAL_ADMIN_PASSWORD")?;
                let company_name = required(args, "--company-name")?;
                let default_site_code = optional(args, "--default-site-code").unwrap_or("MAIN");
                let default_site_name =
                    optional(args, "--default-site-name").unwrap_or(company_name);
                let out = tenant_admin::init_standalone(
                    &pool,
                    InitStandalone {
                        company_name,
                        tenant_code: required(args, "--tenant-code")?,
                        admin_email: required(args, "--admin-email")?,
                        admin_name: required(args, "--admin-name")?,
                        password: &password,
                        display_name: optional(args, "--display-name"),
                        short_name: optional(args, "--short-name"),
                        subtitle: optional(args, "--subtitle"),
                        logo_badge: optional(args, "--logo-badge"),
                        default_site_code,
                        default_site_name,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
                println!(
                    "initialized standalone tenant {} (admin {}, default site {})",
                    out.tenant_id, out.admin_actor_id, out.default_site_id
                );
            }
            "set-branding" => {
                let tenant_id = uuid_argument(args, "--tenant-id")?;
                tenant_admin::set_branding(
                    &pool,
                    SetBranding {
                        tenant_id,
                        display_name: optional(args, "--display-name"),
                        short_name: optional(args, "--short-name"),
                        subtitle: optional(args, "--subtitle"),
                        logo_badge: optional(args, "--logo-badge"),
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("updated branding for tenant {tenant_id}");
            }
            "upsert-site" => {
                let site_id = tenant_admin::upsert_site(
                    &pool,
                    UpsertSite {
                        tenant_id: uuid_argument(args, "--tenant-id")?,
                        code: required(args, "--code")?,
                        name: required(args, "--name")?,
                        short_name: optional(args, "--short-name"),
                        status: optional(args, "--status").unwrap_or("ACTIVE"),
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("upserted site {site_id}");
            }
            "configure-sso" => {
                let secret = environment_secret("QMS_SSO_CLIENT_SECRET")?;
                let enc_key = environment_secret("QMS_SECRET_ENCRYPTION_KEY")?;
                let enabled = parse_bool_flag(optional(args, "--enabled"), true, "--enabled")?;
                let id = tenant_admin::configure_sso(
                    &pool,
                    ConfigureSso {
                        tenant_id: uuid_argument(args, "--tenant-id")?,
                        provider: required(args, "--provider")?,
                        enabled,
                        display_name: optional(args, "--display-name"),
                        client_id: required(args, "--client-id")?,
                        client_secret: &secret,
                        corp_id: optional(args, "--corp-id"),
                        agent_id: optional(args, "--agent-id"),
                        encryption_key_b64: &enc_key,
                        api_base_url: optional(args, "--api-base-url"),
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("configured SSO provider {id}; client secret encrypted and not printed");
            }
            "create-tenant" => {
                let password = environment_secret("QMS_INITIAL_ADMIN_PASSWORD")?;
                let created = tenant_admin::create_tenant(
                    &pool,
                    CreateTenant {
                        company_name: required(args, "--company-name")?,
                        tenant_code: required(args, "--tenant-code")?,
                        admin_email: required(args, "--admin-email")?,
                        admin_name: required(args, "--admin-name")?,
                        password: &password,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
                println!(
                    "created tenant {} with HUMAN G0 TENANT_ADMIN {}",
                    created.tenant_id, created.admin_actor_id
                );
            }
            "create-actor" => {
                let kind = required(args, "--kind")?;
                let sso_only = parse_bool_flag(optional(args, "--sso-only"), false, "--sso-only")?;
                let password = if kind == "HUMAN" && !sso_only {
                    Some(environment_secret("QMS_INITIAL_ACTOR_PASSWORD")?)
                } else {
                    None
                };
                let roles = comma_list(required(args, "--roles")?, "--roles")?;
                let source_systems =
                    comma_list(required(args, "--source-systems")?, "--source-systems")?;
                let site_scope = match optional(args, "--site-scope") {
                    Some(raw) => comma_list(raw, "--site-scope")?,
                    None => Vec::new(),
                };
                let actor = tenant_admin::create_actor_scoped(
                    &pool,
                    CreateActor {
                        tenant_id: uuid_argument(args, "--tenant-id")?,
                        name: required(args, "--name")?,
                        email: required(args, "--email")?,
                        kind,
                        max_gate: required(args, "--max-gate")?,
                        roles: &roles,
                        source_systems: &source_systems,
                        password: password.as_deref(),
                    },
                    &site_scope,
                    sso_only,
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("created actor {actor}");
            }
            "set-tenant-status" => {
                let tenant = uuid_argument(args, "--tenant-id")?;
                tenant_admin::set_tenant_status(
                    &pool,
                    tenant,
                    required(args, "--status")?,
                    required(args, "--reason")?,
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("tenant {tenant} status updated; data retained");
            }
            "issue-machine-token" => {
                let token = environment_secret("QMS_MACHINE_TOKEN")?;
                let seconds = required(args, "--expires-in-seconds")?
                    .parse::<i64>()
                    .map_err(|_| "--expires-in-seconds must be a positive integer".to_string())?;
                let credential = tenant_admin::issue_machine_token(
                    &pool,
                    uuid_argument(args, "--tenant-id")?,
                    uuid_argument(args, "--actor-id")?,
                    seconds,
                    &token,
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("issued machine credential {credential}; raw token not printed");
            }
            "revoke-machine-token" => {
                let credential = uuid_argument(args, "--credential-id")?;
                tenant_admin::revoke_machine_token(
                    &pool,
                    uuid_argument(args, "--tenant-id")?,
                    credential,
                    required(args, "--reason")?,
                )
                .await
                .map_err(|error| error.to_string())?;
                println!("revoked machine credential {credential}");
            }
            _ => return Err("unknown admission command".to_string()),
        }
        Ok(())
    }
    .await;
    pool.close().await;
    result
}

fn with_database(base: &str, database: &str) -> Result<String, String> {
    let mut parsed = url::Url::parse(base).map_err(|error| format!("invalid url: {error}"))?;
    parsed.set_path(&format!("/{database}"));
    Ok(parsed.to_string())
}

async fn ensure_app_role(admin: &PgPool) -> Result<(), String> {
    admin
        .execute(
            format!(
                "DO $$ BEGIN
                   IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{APP_ROLE}') THEN
                     CREATE ROLE {APP_ROLE} LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION NOBYPASSRLS;
                   END IF;
                 END $$;"
            )
            .as_str(),
        )
        .await
        .map_err(|error| format!("could not create the {APP_ROLE} role: {error}"))?;
    Ok(())
}

async fn create_database(base: &str, name: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(base)
        .await
        .map_err(|error| format!("connect: {error}"))?;
    ensure_app_role(&pool).await?;
    let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM pg_database WHERE datname = $1")
        .bind(name)
        .fetch_optional(&pool)
        .await
        .map_err(|error| format!("lookup database: {error}"))?;
    if exists.is_none() {
        pool.execute(format!("CREATE DATABASE \"{name}\"").as_str())
            .await
            .map_err(|error| format!("create database {name}: {error}"))?;
        println!("created database {name}");
    } else {
        println!("database {name} already exists");
    }
    pool.close().await;
    Ok(())
}

async fn migrate(url: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .map_err(|error| format!("connect: {error}"))?;
    ensure_app_role(&pool).await?;
    run_migrations(&pool)
        .await
        .map_err(|error| format!("migrate: {error}"))?;
    pool.close().await;
    println!("migrations applied");
    Ok(())
}

async fn seed_database(url: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .map_err(|error| format!("connect: {error}"))?;

    let existing: i64 = sqlx::query_scalar("SELECT count(*) FROM tenants")
        .fetch_one(&pool)
        .await
        .map_err(|error| format!("read tenants: {error}"))?;
    if existing > 0 {
        pool.close().await;
        return Err("the database already contains tenants; refusing to seed twice".to_string());
    }

    let options = SeedOptions {
        tenant_a: TENANT_A,
        tenant_b: TENANT_B,
        qa_actor_id: QA_ACTOR_ID,
        agent_actor_id: AGENT_ACTOR_ID,
        source_actor_id: SOURCE_ACTOR_ID,
        source_b_actor_id: SOURCE_B_ACTOR_ID,
        source_b_systems: vec![
            "LMS".to_string(),
            "HR".to_string(),
            "ERP".to_string(),
            "OA".to_string(),
            "DMS".to_string(),
        ],
        director_actor_id: DIRECTOR_ACTOR_ID,
        operator_actor_id: OPERATOR_ACTOR_ID,
        operator_email: OPERATOR_EMAIL.to_string(),
        operator_password: OPERATOR_PASSWORD.to_string(),
        tenant_b_actor_id: TENANT_B_ACTOR_ID,
        qa_email: QA_EMAIL.to_string(),
        qa_password: QA_PASSWORD.to_string(),
        director_email: DIRECTOR_EMAIL.to_string(),
        director_password: DIRECTOR_PASSWORD.to_string(),
        tenant_b_email: TENANT_B_EMAIL.to_string(),
        tenant_b_password: TENANT_B_PASSWORD.to_string(),
        source_systems: vec!["LIMS".to_string(), "WMS".to_string(), "MES".to_string()],
    };

    seed(&pool, &options)
        .await
        .map_err(|error| format!("seed: {error}"))?;
    pool.close().await;

    println!("seeded synthetic development data");
    println!();
    println!("  tenant A            {TENANT_A}");
    println!("  tenant B            {TENANT_B}");
    println!("  QA manager          {QA_EMAIL} / {QA_PASSWORD}");
    println!("  quality director    {DIRECTOR_EMAIL} / {DIRECTOR_PASSWORD}");
    println!("  operator            {OPERATOR_EMAIL} / {OPERATOR_PASSWORD}");
    println!("  tenant B QA         {TENANT_B_EMAIL} / {TENANT_B_PASSWORD}");
    println!("  agent token         {AGENT_TOKEN}");
    println!("  source token        {SOURCE_TOKEN}");
    println!();
    println!("  these are demo credentials and are refused when QMS_APP_ENV=production");
    Ok(())
}

// ------------------------------------------------------------ backup/restore

const BACKUP_FORMAT: &str = "omni-qms-backup/1";
const DUMP_FILE: &str = "database.sql";
const OBJECTS_DIR: &str = "objects";
const MANIFEST_FILE: &str = "manifest.json";

fn resolve_backend(args: &Args) -> Result<Arc<dyn ObjectBackend>, String> {
    let mut config = ObjectStoreConfig::from_env().map_err(|e| e.to_string())?;
    if let ObjectStoreConfig::Filesystem { root } = &mut config {
        if let Some(override_root) = args
            .object_store_root
            .clone()
            .or_else(|| std::env::var("QMS_OBJECT_STORE_ROOT").ok())
            .filter(|value| !value.trim().is_empty())
        {
            *root = PathBuf::from(override_root);
        }
    }
    build_backend(&config).map_err(|e| e.to_string())
}

fn pg_tool(name: &str) -> Result<Command, String> {
    let directory = std::env::var("QMS_PG_BIN")
        .ok()
        .filter(|value| !value.trim().is_empty());
    match directory {
        Some(directory) => {
            let base = PathBuf::from(directory);
            let executable = base.join(format!("{name}.exe"));
            let plain = base.join(name);
            if executable.exists() {
                Ok(Command::new(executable))
            } else if plain.exists() {
                Ok(Command::new(plain))
            } else {
                Err(format!("{name} was not found in {}", base.display()))
            }
        }
        None => Ok(Command::new(name)),
    }
}

fn run_tool(mut command: Command, what: &str) -> Result<(), String> {
    let output = command
        .output()
        .map_err(|error| format!("could not run {what}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{what} failed with {:?}:\n{}\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn database_name(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| {
            parsed
                .path_segments()
                .and_then(|mut s| s.next_back().map(str::to_string))
        })
        .unwrap_or_else(|| "unknown".to_string())
}

/// Every base table in the public schema with its row count, so a restore can
/// be shown to hold the same records the backup took.
async fn row_counts(url: &str) -> Result<Vec<(String, i64)>, String> {
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(url)
        .await
        .map_err(|error| format!("connect: {error}"))?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name FROM information_schema.tables
          WHERE table_schema = 'public' AND table_type = 'BASE TABLE'
          ORDER BY table_name",
    )
    .fetch_all(&pool)
    .await
    .map_err(|error| format!("list tables: {error}"))?;

    let mut counts = Vec::with_capacity(tables.len());
    for table in tables {
        if !table
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return Err(format!("refusing to count unexpected table name {table}"));
        }
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*)::bigint FROM \"{table}\""))
            .fetch_one(&pool)
            .await
            .map_err(|error| format!("count {table}: {error}"))?;
        counts.push((table, count));
    }
    pool.close().await;
    Ok(counts)
}

/// The stored evidence objects as `(tenant_id, content_hash, bytes)`.
fn collect_objects(root: &Path) -> Result<Vec<(String, String, i64)>, String> {
    let mut objects = Vec::new();
    if !root.exists() {
        return Ok(objects);
    }
    let tenants = std::fs::read_dir(root)
        .map_err(|error| format!("read object store {}: {error}", root.display()))?;
    for tenant in tenants {
        let tenant = tenant.map_err(|error| format!("read object store entry: {error}"))?;
        if !tenant
            .file_type()
            .map_err(|error| format!("read object store entry type: {error}"))?
            .is_dir()
        {
            continue;
        }
        let tenant_id = tenant.file_name().to_string_lossy().to_string();
        let entries = std::fs::read_dir(tenant.path())
            .map_err(|error| format!("read tenant objects: {error}"))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("read tenant object: {error}"))?;
            if !entry
                .file_type()
                .map_err(|error| format!("read object type: {error}"))?
                .is_file()
            {
                continue;
            }
            let content_hash = entry.file_name().to_string_lossy().to_string();
            let bytes = std::fs::metadata(entry.path())
                .map_err(|error| format!("stat {}: {error}", entry.path().display()))?
                .len() as i64;
            objects.push((tenant_id.clone(), content_hash, bytes));
        }
    }
    objects.sort();
    Ok(objects)
}

fn file_digest(path: &Path) -> Result<(i64, String), String> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    Ok((bytes.len() as i64, sm3_hex(&bytes)))
}

async fn backup(url: &str, output: &Path, backend: &dyn ObjectBackend) -> Result<(), String> {
    if output.exists() {
        return Err(format!(
            "{} already exists; refusing to overwrite an existing backup",
            output.display()
        ));
    }
    std::fs::create_dir_all(output)
        .map_err(|error| format!("create {}: {error}", output.display()))?;

    let counts = row_counts(url).await?;

    let dump_path = output.join(DUMP_FILE);
    let mut dump = pg_tool("pg_dump")?;
    dump.args([
        "--format=plain",
        "--no-owner",
        "--no-tablespaces",
        "--file",
        dump_path.to_str().ok_or("dump path is not valid UTF-8")?,
        url,
    ]);
    run_tool(dump, "pg_dump")?;

    let objects_root = output.join(OBJECTS_DIR);
    let mut objects = Vec::new();
    for (tenant_id, content_hash) in backend.list().await.map_err(|e| e.to_string())? {
        let bytes = backend
            .get(tenant_id, &content_hash)
            .await
            .map_err(|e| e.to_string())?;
        let target = objects_root.join(tenant_id.to_string()).join(&content_hash);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        std::fs::write(&target, &bytes)
            .map_err(|error| format!("write {}: {error}", target.display()))?;
        objects.push(json!({
            "tenant_id": tenant_id.to_string(),
            "content_hash": content_hash,
            "bytes": bytes.len() as i64,
        }));
    }

    let (dump_bytes, dump_digest) = file_digest(&dump_path)?;
    let manifest = json!({
        "format": BACKUP_FORMAT,
        "created_at": chrono::Utc::now().to_rfc3339(),
        "database": database_name(url),
        "dump": {
            "file": DUMP_FILE,
            "bytes": dump_bytes,
            "sm3": dump_digest,
        },
        "objects": objects,
        "row_counts": counts
            .iter()
            .map(|(table, count)| (table.clone(), json!(count)))
            .collect::<serde_json::Map<String, Value>>(),
    });
    std::fs::write(
        output.join(MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest)
            .map_err(|error| format!("render manifest: {error}"))?,
    )
    .map_err(|error| format!("write manifest: {error}"))?;

    println!("backup written to {}", output.display());
    println!("  database      {}", database_name(url));
    println!("  dump          {dump_bytes} bytes, sm3 {dump_digest}");
    println!("  objects       {}", objects.len());
    println!("  tables        {}", counts.len());
    Ok(())
}

fn read_manifest(bundle: &Path) -> Result<Value, String> {
    let path = bundle.join(MANIFEST_FILE);
    let bytes =
        std::fs::read(&path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let manifest: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} is not valid JSON: {error}", path.display()))?;
    if manifest["format"] != json!(BACKUP_FORMAT) {
        return Err(format!(
            "{} is not a {BACKUP_FORMAT} bundle",
            path.display()
        ));
    }
    Ok(manifest)
}

/// Verifies the whole bundle before anything is created: the dump must match
/// the recorded digest and every stored object must be present, must match its
/// content-addressed name and must be listed in the manifest.
fn verify_bundle(bundle: &Path, manifest: &Value) -> Result<(), String> {
    let dump_path = bundle.join(DUMP_FILE);
    let (bytes, digest) = file_digest(&dump_path)?;
    if manifest["dump"]["sm3"] != json!(digest) || manifest["dump"]["bytes"] != json!(bytes) {
        return Err(format!(
            "{} does not match the digest recorded in the manifest: expected {}, found {digest}",
            dump_path.display(),
            manifest["dump"]["sm3"]
        ));
    }

    let listed = manifest["objects"]
        .as_array()
        .ok_or("the manifest does not list objects")?
        .iter()
        .map(|object| {
            (
                object["tenant_id"].as_str().unwrap_or_default().to_string(),
                object["content_hash"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect::<Vec<_>>();

    let mut expected = listed.clone();
    expected.sort();
    let present = collect_objects(&bundle.join(OBJECTS_DIR))?
        .into_iter()
        .map(|(tenant_id, content_hash, _)| (tenant_id, content_hash))
        .collect::<Vec<_>>();
    for object in &expected {
        if !present.contains(object) {
            return Err(format!(
                "stored evidence is missing from the bundle: {}/{}",
                object.0, object.1
            ));
        }
    }
    for object in &present {
        if !expected.contains(object) {
            return Err(format!(
                "the bundle holds evidence the manifest does not list: {}/{}",
                object.0, object.1
            ));
        }
    }

    for (tenant_id, content_hash, _) in collect_objects(&bundle.join(OBJECTS_DIR))? {
        let path = bundle
            .join(OBJECTS_DIR)
            .join(&tenant_id)
            .join(&content_hash);
        let (_, digest) = file_digest(&path)?;
        if digest != content_hash {
            return Err(format!(
                "{} does not match its content-addressed digest {content_hash}: found {digest}",
                path.display()
            ));
        }
    }
    Ok(())
}

async fn create_empty_database(base: &str, name: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(base)
        .await
        .map_err(|error| format!("connect: {error}"))?;
    ensure_app_role(&pool).await?;
    let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM pg_database WHERE datname = $1")
        .bind(name)
        .fetch_optional(&pool)
        .await
        .map_err(|error| format!("lookup database: {error}"))?;
    if exists.is_some() {
        pool.close().await;
        return Err(format!(
            "refusing to restore: database {name} already exists"
        ));
    }
    pool.execute(format!("CREATE DATABASE \"{name}\"").as_str())
        .await
        .map_err(|error| format!("create database {name}: {error}"))?;
    pool.close().await;
    Ok(())
}

async fn ensure_empty_target(url: &str) -> Result<(), String> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .map_err(|error| format!("connect to the restore target: {error}"))?;
    let tables: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM information_schema.tables
          WHERE table_schema = 'public' AND table_type = 'BASE TABLE'",
    )
    .fetch_one(&pool)
    .await
    .map_err(|error| format!("inspect the restore target: {error}"))?;
    if tables > 0 {
        pool.close().await;
        return Err(format!(
            "refusing to restore: {} already contains {tables} tables",
            database_name(url)
        ));
    }
    ensure_app_role(&pool).await?;
    pool.close().await;
    Ok(())
}

async fn restore(
    base: &str,
    bundle: &Path,
    create_database: Option<&str>,
    backend: &dyn ObjectBackend,
) -> Result<(), String> {
    let manifest = read_manifest(bundle)?;
    verify_bundle(bundle, &manifest)?;

    let target = match create_database {
        Some(name) => {
            create_empty_database(base, name).await?;
            with_database(base, name)?
        }
        None => base.to_string(),
    };
    ensure_empty_target(&target).await?;

    let mut load = pg_tool("psql")?;
    load.args([
        "--dbname",
        &target,
        "--quiet",
        "--variable",
        "ON_ERROR_STOP=1",
        "--file",
        bundle
            .join(DUMP_FILE)
            .to_str()
            .ok_or("dump path is not valid UTF-8")?,
    ]);
    run_tool(load, "psql")?;

    let mut restored_objects = 0usize;
    for (tenant_id, content_hash, _) in collect_objects(&bundle.join(OBJECTS_DIR))? {
        let source = bundle
            .join(OBJECTS_DIR)
            .join(&tenant_id)
            .join(&content_hash);
        let bytes = std::fs::read(&source)
            .map_err(|error| format!("read {}: {error}", source.display()))?;
        let tenant = Uuid::parse_str(&tenant_id)
            .map_err(|error| format!("invalid tenant id {tenant_id}: {error}"))?;
        // put is immutable: identical bytes are a no-op, different bytes under an
        // existing digest are refused, so a restore can never replace evidence.
        backend
            .put(tenant, &content_hash, &bytes)
            .await
            .map_err(|e| e.to_string())?;
        restored_objects += 1;
    }

    let expected: Vec<(String, i64)> = manifest["row_counts"]
        .as_object()
        .ok_or("the manifest does not record row counts")?
        .iter()
        .map(|(table, count)| (table.clone(), count.as_i64().unwrap_or_default()))
        .collect();
    let actual = row_counts(&target).await?;
    for (table, expected_count) in &expected {
        match actual.iter().find(|(name, _)| name == table) {
            Some((_, actual_count)) if actual_count == expected_count => {}
            Some((_, actual_count)) => {
                return Err(format!(
                    "restored table {table} holds {actual_count} rows, the backup recorded {expected_count}"
                ));
            }
            None => {
                return Err(format!("restored database is missing table {table}"));
            }
        }
    }

    println!("restored into {}", database_name(&target));
    println!("  tables        {}", actual.len());
    println!("  objects       {restored_objects}");
    println!("  dump sm3      {}", manifest["dump"]["sm3"]);
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) if message.is_empty() => {
            print!("{}", usage());
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("qms-admin: {message}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    if let Err(message) = validate_command_options(&args) {
        eprintln!("qms-admin: {message}\n\n{}", usage());
        return ExitCode::from(2);
    }

    let base = match resolve_url(&args) {
        Ok(base) => base,
        Err(message) => {
            eprintln!("qms-admin: {message}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    let result = match args.command.as_str() {
        command if is_admission_command(command) => admission_command(&args, &base).await,
        "migrate" => {
            if let Some(name) = &args.create_database {
                if let Err(error) = create_database(&base, name).await {
                    eprintln!("qms-admin: {error}");
                    return ExitCode::FAILURE;
                }
                migrate(&with_database(&base, name).unwrap_or(base.clone())).await
            } else {
                migrate(&base).await
            }
        }
        "seed" => seed_database(&base).await,
        "backup" => {
            let output = match &args.output {
                Some(output) => PathBuf::from(output),
                None => {
                    eprintln!("qms-admin: backup needs --output DIR\n\n{}", usage());
                    return ExitCode::from(2);
                }
            };
            let backend = match resolve_backend(&args) {
                Ok(backend) => backend,
                Err(message) => {
                    eprintln!("qms-admin: {message}");
                    return ExitCode::from(2);
                }
            };
            backup(&base, &output, backend.as_ref()).await
        }
        "restore" => {
            let bundle = match &args.backup {
                Some(bundle) => PathBuf::from(bundle),
                None => {
                    eprintln!("qms-admin: restore needs --backup DIR\n\n{}", usage());
                    return ExitCode::from(2);
                }
            };
            let backend = match resolve_backend(&args) {
                Ok(backend) => backend,
                Err(message) => {
                    eprintln!("qms-admin: {message}");
                    return ExitCode::from(2);
                }
            };
            restore(
                &base,
                &bundle,
                args.create_database.as_deref(),
                backend.as_ref(),
            )
            .await
        }
        "prepare" => {
            let target = match &args.create_database {
                Some(name) => {
                    if let Err(error) = create_database(&base, name).await {
                        eprintln!("qms-admin: {error}");
                        return ExitCode::FAILURE;
                    }
                    with_database(&base, name).unwrap_or_else(|_| base.clone())
                }
                None => base.clone(),
            };
            match migrate(&target).await {
                Ok(()) => seed_database(&target).await,
                Err(error) => Err(error),
            }
        }
        other => {
            eprintln!("qms-admin: unknown command {other}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("qms-admin: {message}");
            ExitCode::FAILURE
        }
    }
}
