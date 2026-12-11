use std::process::ExitCode;
use std::time::Duration;

use qms_api::db::validate_runtime_role;
use qms_api::outbox_worker::{run_fleet_forever, run_fleet_once, WorkerFleet};
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() -> ExitCode {
    let fleet = match WorkerFleet::from_env() {
        Ok(fleet) => fleet,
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
    if let Err(error) = validate_runtime_role(&pool).await {
        eprintln!("qms-outbox-worker: {error}");
        pool.close().await;
        return ExitCode::FAILURE;
    }
    for config in &fleet.tenants {
        println!(
            "qms-outbox-worker {} serving tenant {} for {:?}",
            config.worker_id,
            config.tenant_id,
            config.systems()
        );
    }
    if std::env::var("QMS_OUTBOX_ONCE").as_deref() == Ok("1") {
        let mut failed = false;
        for (tenant_id, result) in run_fleet_once(&pool, &fleet).await {
            match result {
                Ok(report) => println!(
                    "tenant {tenant_id}: claimed {} delivered {} failed {} dead-lettered {}",
                    report.claimed, report.delivered, report.failed, report.dead_lettered
                ),
                Err(error) => {
                    failed = true;
                    eprintln!("qms-outbox-worker tenant {tenant_id}: {error}");
                }
            }
        }
        pool.close().await;
        return if failed {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    let poll_interval = std::env::var("QMS_OUTBOX_POLL_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|millis| Duration::from_millis(millis.max(50)))
        .unwrap_or(Duration::from_millis(1000));
    tokio::select! {
        _ = run_fleet_forever(&pool, &fleet, poll_interval) => {},
        _ = tokio::signal::ctrl_c() => println!("qms-outbox-worker: stopping on interrupt"),
    }
    pool.close().await;
    ExitCode::SUCCESS
}
