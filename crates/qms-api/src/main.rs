//! The OMNI-QMS HTTP server.
//!
//! Configuration comes from the environment only. The service makes no LLM
//! calls and reaches no external network.

use std::net::SocketAddr;

use qms_api::config::AppConfig;
use qms_api::state::AppState;
use sqlx::postgres::PgPoolOptions;

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("qms-api: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = AppConfig::from_env()?;

    let host = std::env::var("QMS_HTTP_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
    let port: u16 = std::env::var("QMS_HTTP_PORT")
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(8080);
    let address: SocketAddr = format!("{host}:{port}").parse()?;

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect(&config.database_url)
        .await?;

    qms_api::db::validate_runtime_role(&pool).await?;

    println!(
        "qms-api listening on http://{address} (env={}, database isolation verified)",
        config.env
    );

    let state = AppState::new(config, pool);
    let router = qms_api::build_router(state);

    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, router).await?;

    Ok(())
}
