//! `qms-admin` — prepares a database for the browser E2E suite.
//!
//! Commands:
//!   qms-admin migrate [--database-url URL] [--create-database NAME]
//!   qms-admin seed    [--database-url URL]
//!   qms-admin prepare [--database-url URL] [--create-database NAME]
//!
//! `--database-url` defaults to `$QMS_ADMIN_DATABASE_URL`, then to
//! `$QMS_DATABASE_URL`. The connection must be able to create the `qms_app`
//! role and apply migrations, so it is normally the superuser URL.
//!
//! `prepare` = `migrate` + `seed`. It is idempotent for `migrate`; `seed`
//! refuses to run twice against the same database.

use std::process::ExitCode;

use qms_api::db::run_migrations;
use qms_api::seed::{seed, SeedOptions};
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
    "usage: qms-admin <migrate|seed|prepare> [--database-url URL] [--create-database NAME]\n\
     \n\
     environment:\n\
       QMS_ADMIN_DATABASE_URL  superuser connection used to create the role and migrate\n\
       QMS_DATABASE_URL        fallback when QMS_ADMIN_DATABASE_URL is not set\n"
}

struct Args {
    command: String,
    database_url: Option<String>,
    create_database: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut command: Option<String> = None;
    let mut database_url: Option<String> = None;
    let mut create_database: Option<String> = None;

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
            other if other.starts_with('-') => {
                return Err(format!("unknown flag {other}"));
            }
            other => {
                if command.is_some() {
                    return Err(format!("unexpected argument {other}"));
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
    })
}

fn resolve_url(args: &Args) -> Result<String, String> {
    args.database_url
        .clone()
        .or_else(|| std::env::var("QMS_ADMIN_DATABASE_URL").ok())
        .or_else(|| std::env::var("QMS_DATABASE_URL").ok())
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| {
            "no database url: pass --database-url or set QMS_ADMIN_DATABASE_URL".to_string()
        })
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

    let base = match resolve_url(&args) {
        Ok(base) => base,
        Err(message) => {
            eprintln!("qms-admin: {message}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    let result = match args.command.as_str() {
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
