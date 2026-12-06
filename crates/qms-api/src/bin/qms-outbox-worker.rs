//! `qms-outbox-worker` — the persistent Outbox worker process.
//!
//! Claims due control commands, writes them back through the source system's
//! business API and records the outcome in the audit chain. It must connect as
//! the non-superuser application role so that row level security stays the
//! enforcement point.
//!
//! Environment:
//!   QMS_DATABASE_URL        the application role connection string
//!   QMS_OUTBOX_TENANT_ID    the single tenant this worker serves
//!   QMS_OUTBOX_ENDPOINTS    `SYSTEM=url` pairs separated by `;`
//!   QMS_OUTBOX_WORKER_ID    optional, defaults to `qms-outbox-worker`
//!   QMS_OUTBOX_LEASE_SECONDS, QMS_OUTBOX_TIMEOUT_MS, QMS_OUTBOX_BATCH_SIZE,
//!   QMS_OUTBOX_POLL_MS      optional tuning
//!   QMS_OUTBOX_ONCE         optional, `1` runs a single pass and exits

use std::process::ExitCode;
use std::time::Duration;

use qms_api::outbox_worker::{run_forever, run_once, WorkerConfig};
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> ExitCode {
    let config = match WorkerConfig::from_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("qms-outbox-worker: {error}");
            return ExitCode::from(2);
        }
    };

    let database_url = match std::env::var("QMS_DATABASE_URL") {
        Ok(url) if !url.trim().is_empty() => url,
        _ => {
            eprintln!("qms-outbox-worker: QMS_DATABASE_URL is required");
            return ExitCode::from(2);
        }
    };

    let pool = match PgPoolOptions::new()
        .max_connections(4)
        .connect(&database_url)
        .await
    {
        Ok(pool) => pool,
        Err(error) => {
            eprintln!("qms-outbox-worker: connect: {error}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "qms-outbox-worker {} serving tenant {} for {:?}",
        config.worker_id,
        config.tenant_id,
        config.systems()
    );

    if std::env::var("QMS_OUTBOX_ONCE").as_deref() == Ok("1") {
        return match run_once(&pool, &config).await {
            Ok(report) => {
                println!(
                    "claimed {} delivered {} failed {} dead-lettered {}",
                    report.claimed, report.delivered, report.failed, report.dead_lettered
                );
                pool.close().await;
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("qms-outbox-worker: {error}");
                pool.close().await;
                ExitCode::FAILURE
            }
        };
    }

    let poll_interval = std::env::var("QMS_OUTBOX_POLL_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|millis| Duration::from_millis(millis.max(50)))
        .unwrap_or(Duration::from_millis(1000));

    let result = tokio::select! {
        outcome = run_forever(&pool, &config, poll_interval) => outcome,
        _ = tokio::signal::ctrl_c() => {
            println!("qms-outbox-worker: stopping on interrupt");
            Ok(())
        }
    };

    pool.close().await;
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("qms-outbox-worker: {error}");
            ExitCode::FAILURE
        }
    }
}
