//! The persistent Outbox worker.
//!
//! Final plan sections 3.6, 3.9 and 3.10: a control command is written back
//! through the source system's business API — never by touching the source
//! database — and the delivery keeps a persistent checkpoint so that a crashed
//! worker never strands a command and two workers never deliver the same
//! command at the same time. Retries are bounded and back off; once the bound is
//! exhausted the message is dead-lettered and only a human replay revives it.
//!
//! A successful send is not a verified isolation: this module never touches the
//! containment action, which stays pending until a receipt is acknowledged.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, begin_tenant_context, AuditParams};
use crate::error::ApiError;
use qms_kernel::command::{assert_business_api_channel, deadline_allows_delivery};
use qms_kernel::outbox::{
    record_attempt, DeliveryError, DeliveryOutcome, DeliveryState, DEFAULT_MAX_ATTEMPTS,
};
use qms_kernel::outbox_worker::{
    command_target, is_claimable, lease_deadline, next_attempt_at, DEFAULT_LEASE_SECONDS,
};

/// Why the worker could not do its job.
#[derive(Debug, Error)]
pub enum WorkerError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("platform error: {0}")]
    Platform(#[from] ApiError),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("the delivery policy refused the attempt: {0}")]
    Policy(&'static str),
}

/// Where one source system accepts control commands.
#[derive(Clone, Debug)]
pub struct Endpoint {
    /// `http://host:port` — plaintext HTTP only, see [`Endpoint::from_url`].
    pub base_url: String,
    /// The path (and query) the command is posted to.
    pub path: String,
    /// The bearer token the source system expects, when it needs one.
    pub token: Option<String>,
}

impl Endpoint {
    pub fn new(base_url: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            path: path.into(),
            token: None,
        }
    }

    pub fn with_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Reads an endpoint from a full URL.
    ///
    /// This worker speaks plaintext HTTP/1.1 only. TLS has to terminate in an
    /// egress proxy in front of the source system until a TLS client is a
    /// declared dependency; `https://` is refused rather than silently
    /// downgraded. A channel that would write to a source database is refused by
    /// the kernel: the platform never touches a source master table.
    pub fn from_url(raw: &str) -> Result<Self, WorkerError> {
        assert_business_api_channel(raw).map_err(|error| WorkerError::Config(error.message()))?;
        let parsed = url::Url::parse(raw.trim())
            .map_err(|_| WorkerError::Config("invalid endpoint URL".into()))?;
        if parsed.scheme() != "http"
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
            || raw.chars().any(char::is_control)
        {
            return Err(WorkerError::Config(
                "endpoint must be HTTP without credentials, fragments or control characters".into(),
            ));
        }
        let host = parsed
            .host_str()
            .ok_or_else(|| WorkerError::Config("endpoint has no host".into()))?;
        let port = parsed.port().unwrap_or(80);
        let mut path = parsed.path().to_string();
        if let Some(query) = parsed.query() {
            path.push('?');
            path.push_str(query);
        }
        Ok(Self {
            base_url: format!("http://{host}:{port}"),
            path,
            token: None,
        })
    }
}

/// Everything the worker needs to run.
#[derive(Clone, Debug)]
pub struct WorkerConfig {
    /// The single tenant this worker serves. Row level security does the rest.
    pub tenant_id: Uuid,
    /// Identifies the claim in the checkpoint so an operator can see who holds it.
    pub worker_id: String,
    /// Source system name to endpoint. A command for a system that is not
    /// configured here is left for a human.
    pub endpoints: BTreeMap<String, Endpoint>,
    /// How long a claim is held before another worker may take the message over.
    pub lease_seconds: i64,
    /// The whole delivery attempt — connect, write, read — must finish in this.
    pub request_timeout: Duration,
    /// How many messages one pass may claim.
    pub batch_size: i64,
}

impl WorkerConfig {
    pub fn new(
        tenant_id: Uuid,
        worker_id: impl Into<String>,
        endpoints: BTreeMap<String, Endpoint>,
    ) -> Self {
        Self {
            tenant_id,
            worker_id: worker_id.into(),
            endpoints,
            lease_seconds: DEFAULT_LEASE_SECONDS,
            request_timeout: Duration::from_secs(10),
            batch_size: 10,
        }
    }

    /// Reads the configuration from the process environment.
    ///
    /// * `QMS_OUTBOX_TENANT_ID` — required, the tenant this worker serves.
    /// * `QMS_OUTBOX_ENDPOINTS` — required, `SYSTEM=url` pairs separated by `;`.
    /// * `QMS_OUTBOX_WORKER_ID` — optional, defaults to `qms-outbox-worker`.
    /// * `QMS_OUTBOX_LEASE_SECONDS`, `QMS_OUTBOX_TIMEOUT_MS`,
    ///   `QMS_OUTBOX_BATCH_SIZE` — optional tuning.
    pub fn from_env() -> Result<Self, WorkerError> {
        let tenant_id = std::env::var("QMS_OUTBOX_TENANT_ID")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .and_then(|value| Uuid::parse_str(value.trim()).ok())
            .ok_or_else(|| {
                WorkerError::Config("QMS_OUTBOX_TENANT_ID must be a tenant uuid".to_string())
            })?;

        let raw_endpoints = std::env::var("QMS_OUTBOX_ENDPOINTS")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                WorkerError::Config(
                    "QMS_OUTBOX_ENDPOINTS must list SYSTEM=url pairs, for example WMS=http://127.0.0.1:9001/api/v1/commands".to_string(),
                )
            })?;

        let mut endpoints = BTreeMap::new();
        for pair in raw_endpoints
            .split(';')
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let (system, url) = pair.split_once('=').ok_or_else(|| {
                WorkerError::Config("an endpoint is not a SYSTEM=url pair".into())
            })?;
            endpoints.insert(system.trim().to_string(), Endpoint::from_url(url)?);
        }
        if endpoints.is_empty() {
            return Err(WorkerError::Config(
                "QMS_OUTBOX_ENDPOINTS listed no endpoint".to_string(),
            ));
        }

        let worker_id = std::env::var("QMS_OUTBOX_WORKER_ID")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "qms-outbox-worker".to_string());

        let mut config = WorkerConfig::new(tenant_id, worker_id, endpoints);
        if let Some(lease) = env_i64("QMS_OUTBOX_LEASE_SECONDS") {
            config.lease_seconds = lease;
        }
        if let Some(timeout) = env_i64("QMS_OUTBOX_TIMEOUT_MS") {
            config.request_timeout = Duration::from_millis(timeout.max(1) as u64);
        }
        if let Some(batch) = env_i64("QMS_OUTBOX_BATCH_SIZE") {
            config.batch_size = batch.max(1);
        }
        Ok(config)
    }

    /// The source systems this worker may deliver to.
    pub fn systems(&self) -> Vec<String> {
        self.endpoints.keys().cloned().collect()
    }
}

#[derive(Clone)]
pub struct WorkerFleet {
    pub tenants: Vec<WorkerConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TenantWorkerInput {
    tenant_id: Uuid,
    worker_id: Option<String>,
    endpoints: BTreeMap<String, EndpointInput>,
    lease_seconds: Option<i64>,
    timeout_ms: Option<u64>,
    batch_size: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndpointInput {
    url: String,
    token: Option<String>,
}

impl WorkerFleet {
    pub fn from_json(raw: &str) -> Result<Self, WorkerError> {
        let inputs: Vec<TenantWorkerInput> = serde_json::from_str(raw).map_err(|_| {
            WorkerError::Config("QMS_OUTBOX_TENANTS must be a tenant configuration array".into())
        })?;
        if inputs.is_empty() {
            return Err(WorkerError::Config(
                "at least one tenant is required".into(),
            ));
        }
        let mut tenants = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for input in inputs {
            if input.tenant_id.is_nil() || !seen.insert(input.tenant_id) {
                return Err(WorkerError::Config(
                    "tenant IDs must be nonempty and unique".into(),
                ));
            }
            if input.endpoints.is_empty() {
                return Err(WorkerError::Config(
                    "each tenant needs its own source endpoints".into(),
                ));
            }
            let mut endpoints = BTreeMap::new();
            for (system, source) in input.endpoints {
                if system.trim().is_empty() || system != system.trim() {
                    return Err(WorkerError::Config(
                        "source system names must be nonblank and trimmed".into(),
                    ));
                }
                let mut endpoint = Endpoint::from_url(&source.url).map_err(|_| {
                    WorkerError::Config("invalid source business API endpoint".into())
                })?;
                if source
                    .token
                    .as_ref()
                    .is_some_and(|token| token.is_empty() || token.chars().any(char::is_control))
                {
                    return Err(WorkerError::Config(
                        "source bearer tokens must not contain control characters".into(),
                    ));
                }
                endpoint.token = source.token;
                endpoints.insert(system, endpoint);
            }
            let worker_id = input
                .worker_id
                .unwrap_or_else(|| format!("qms-outbox-{}", input.tenant_id));
            if worker_id.trim().is_empty() {
                return Err(WorkerError::Config("worker ID must not be blank".into()));
            }
            let mut config = WorkerConfig::new(input.tenant_id, worker_id, endpoints);
            if let Some(lease) = input.lease_seconds {
                if lease <= 0 {
                    return Err(WorkerError::Config("lease_seconds must be positive".into()));
                }
                config.lease_seconds = lease;
            }
            if let Some(timeout) = input.timeout_ms {
                if timeout == 0 {
                    return Err(WorkerError::Config("timeout_ms must be positive".into()));
                }
                config.request_timeout = Duration::from_millis(timeout);
            }
            if config.request_timeout.as_secs() >= config.lease_seconds as u64 {
                return Err(WorkerError::Config(
                    "delivery timeout must be shorter than the claim lease".into(),
                ));
            }
            if let Some(batch) = input.batch_size {
                if batch <= 0 {
                    return Err(WorkerError::Config("batch_size must be positive".into()));
                }
                config.batch_size = batch;
            }
            tenants.push(config);
        }
        Ok(Self { tenants })
    }

    pub fn from_env() -> Result<Self, WorkerError> {
        match std::env::var("QMS_OUTBOX_TENANTS") {
            Ok(raw) => {
                if std::env::var("QMS_OUTBOX_TENANT_ID").is_ok()
                    || std::env::var("QMS_OUTBOX_ENDPOINTS").is_ok()
                {
                    return Err(WorkerError::Config(
                        "use either QMS_OUTBOX_TENANTS or single-tenant configuration, not both"
                            .into(),
                    ));
                }
                Self::from_json(&raw)
            }
            Err(std::env::VarError::NotPresent) => Ok(Self {
                tenants: vec![WorkerConfig::from_env()?],
            }),
            Err(_) => Err(WorkerError::Config(
                "QMS_OUTBOX_TENANTS is not valid Unicode".into(),
            )),
        }
    }
}

pub async fn run_fleet_once(
    pool: &PgPool,
    fleet: &WorkerFleet,
) -> Vec<(Uuid, Result<DeliveryReport, WorkerError>)> {
    let mut reports = Vec::with_capacity(fleet.tenants.len());
    for config in &fleet.tenants {
        reports.push((config.tenant_id, run_once(pool, config).await));
    }
    reports
}

pub async fn run_fleet_forever(pool: &PgPool, fleet: &WorkerFleet, poll_interval: Duration) {
    loop {
        for (tenant_id, result) in run_fleet_once(pool, fleet).await {
            if let Err(error) = result {
                eprintln!("qms-outbox-worker tenant {tenant_id}: {error}");
            }
        }
        tokio::time::sleep(poll_interval).await;
    }
}

fn env_i64(name: &str) -> Option<i64> {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
}

/// One message this worker holds a claim on.
#[derive(Clone, Debug)]
pub struct ClaimedMessage {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub cloudevent: Value,
    pub attempts: i32,
    pub target_system: String,
}

/// What one pass over the outbox did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeliveryReport {
    pub claimed: usize,
    pub delivered: usize,
    pub failed: usize,
    pub dead_lettered: usize,
    pub expired: usize,
}

/// Claims the next due command for this tenant, or `None` when nothing is due.
///
/// The claim is committed before any network call: a crashed worker therefore
/// leaves an expiring lease that another worker takes over, instead of
/// stranding the command or delivering it twice.
pub async fn claim_next(
    pool: &PgPool,
    config: &WorkerConfig,
) -> Result<Option<ClaimedMessage>, WorkerError> {
    let systems = config.systems();
    if systems.is_empty() {
        return Ok(None);
    }

    let mut tx = begin_tenant(pool, config.tenant_id).await?;
    let rows = sqlx::query(
        "SELECT id, cloudevent, status, attempts, claim_expires_at, next_attempt_at
           FROM outbox_messages
          WHERE tenant_id = $1
            AND status = 'PENDING'
            AND (claim_expires_at IS NULL OR claim_expires_at <= now())
            AND (next_attempt_at IS NULL OR next_attempt_at <= now())
            AND cloudevent->'data'->>'target_source_system' = ANY($2)
          ORDER BY created_at ASC
          FOR UPDATE SKIP LOCKED
          LIMIT $3",
    )
    .bind(config.tenant_id)
    .bind(&systems)
    .bind(config.batch_size)
    .fetch_all(&mut *tx)
    .await?;

    let now = Utc::now();
    for row in rows {
        let state = DeliveryState::parse(row.get::<String, _>("status").as_str())
            .unwrap_or(DeliveryState::Pending);
        let claim_expires_at = row.get::<Option<DateTime<Utc>>, _>("claim_expires_at");
        let due_at = row.get::<Option<DateTime<Utc>>, _>("next_attempt_at");
        if !is_claimable(state, claim_expires_at, due_at, now) {
            continue;
        }

        let cloudevent: Value = row.get("cloudevent");
        let Some(target_system) = command_target(&cloudevent) else {
            continue;
        };
        if !config.endpoints.contains_key(&target_system) {
            continue;
        }

        let id: Uuid = row.get("id");
        sqlx::query(
            "UPDATE outbox_messages
                SET claimed_by = $3, claimed_at = $4, claim_expires_at = $5
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(config.tenant_id)
        .bind(id)
        .bind(&config.worker_id)
        .bind(now)
        .bind(lease_deadline(now, config.lease_seconds))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        return Ok(Some(ClaimedMessage {
            id,
            tenant_id: config.tenant_id,
            cloudevent,
            attempts: row.get("attempts"),
            target_system,
        }));
    }

    tx.commit().await?;
    Ok(None)
}

/// Writes one command back through the source system's business API.
///
/// A command that passed its deadline is never sent: acting on it would isolate
/// a target the decision no longer covers. A refused, timed out or unreachable
/// endpoint is a failure that stays visible; it is never treated as a delivery.
pub async fn deliver(config: &WorkerConfig, message: &ClaimedMessage) -> (DeliveryOutcome, String) {
    if let Some(deadline_at) = message_deadline(&message.cloudevent) {
        if let Err(error) = deadline_allows_delivery(deadline_at, Utc::now()) {
            return (DeliveryOutcome::Expired, error.message());
        }
    }
    let Some(endpoint) = config.endpoints.get(&message.target_system) else {
        return (
            DeliveryOutcome::Failed,
            format!("no endpoint is configured for {}", message.target_system),
        );
    };
    let body = serde_json::to_vec(&message.cloudevent).unwrap_or_default();
    match post_json(
        endpoint,
        &body,
        &idempotency_key(&message.cloudevent),
        config.request_timeout,
    )
    .await
    {
        Ok(status) if (200..300).contains(&status) => {
            (DeliveryOutcome::Delivered, format!("HTTP {status}"))
        }
        Ok(status) => (DeliveryOutcome::Failed, format!("HTTP {status}")),
        Err(detail) => (DeliveryOutcome::Failed, detail),
    }
}

/// Records the outcome of one attempt through the kernel policy and the audit
/// chain, and releases the claim.
pub async fn record_outcome(
    pool: &PgPool,
    config: &WorkerConfig,
    message: &ClaimedMessage,
    outcome: DeliveryOutcome,
    detail: &str,
) -> Result<DeliveryState, WorkerError> {
    let mut tx = begin_tenant_context(pool, config.tenant_id).await?;
    // Lock the tenant before its audit chain, but retain outcomes after suspension.
    let _: bool = sqlx::query_scalar("SELECT qms_tenant_is_active()")
        .fetch_one(&mut *tx)
        .await?;
    let row = sqlx::query(
        "SELECT status, attempts FROM outbox_messages
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(config.tenant_id)
    .bind(message.id)
    .fetch_one(&mut *tx)
    .await?;

    let current = DeliveryState::parse(row.get::<String, _>("status").as_str())
        .unwrap_or(DeliveryState::Pending);
    let attempts = row.get::<i32, _>("attempts");
    let decision = record_attempt(current, attempts, DEFAULT_MAX_ATTEMPTS, outcome)
        .map_err(|error| WorkerError::Policy(policy_reason(&error)))?;

    let failed = matches!(outcome, DeliveryOutcome::Failed | DeliveryOutcome::Expired);
    let due_at = if failed && decision.state == DeliveryState::Pending {
        Some(next_attempt_at(Utc::now(), decision.attempts))
    } else {
        None
    };

    sqlx::query(
        "UPDATE outbox_messages
            SET status = $3,
                attempts = $4,
                last_error = CASE WHEN $5 THEN $6 ELSE NULL END,
                published_at = CASE WHEN $3 = 'PUBLISHED' THEN COALESCE(published_at, now()) ELSE published_at END,
                dead_lettered_at = CASE WHEN $3 = 'DEAD_LETTER' THEN now() ELSE dead_lettered_at END,
                expired_at = CASE WHEN $3 = 'EXPIRED' THEN now() ELSE expired_at END,
                claimed_by = NULL,
                claimed_at = NULL,
                claim_expires_at = NULL,
                next_attempt_at = $7
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(config.tenant_id)
    .bind(message.id)
    .bind(decision.state.as_str())
    .bind(decision.attempts)
    .bind(failed)
    .bind(detail)
    .bind(due_at)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            config.tenant_id,
            "SYSTEM",
            config.tenant_id,
            "OUTBOX_DELIVERY_ATTEMPT",
            "PLATFORM",
            json!({
                "outbox_message_id": message.id,
                "worker_id": config.worker_id,
                "target_source_system": message.target_system,
                "outcome": outcome.as_str(),
                "detail": detail,
                "attempts": decision.attempts,
                "max_attempts": DEFAULT_MAX_ATTEMPTS,
                "status": decision.state.as_str(),
            }),
        )
        .object("OUTBOX_MESSAGE", message.id),
    )
    .await?;

    tx.commit().await?;
    Ok(decision.state)
}

/// Claims and delivers everything that is due, then returns what happened.
pub async fn run_once(pool: &PgPool, config: &WorkerConfig) -> Result<DeliveryReport, WorkerError> {
    let mut report = DeliveryReport::default();
    while report.claimed < config.batch_size.max(1) as usize {
        let Some(message) = claim_next(pool, config).await? else {
            break;
        };
        report.claimed += 1;

        let (outcome, detail) = deliver(config, &message).await;
        let state = record_outcome(pool, config, &message, outcome, &detail).await?;
        match outcome {
            DeliveryOutcome::Delivered => report.delivered += 1,
            DeliveryOutcome::Failed => report.failed += 1,
            DeliveryOutcome::Expired => report.expired += 1,
        }
        if state == DeliveryState::DeadLetter {
            report.dead_lettered += 1;
        }
    }
    Ok(report)
}

/// Runs until the process is stopped, sleeping only when nothing was due.
pub async fn run_forever(
    pool: &PgPool,
    config: &WorkerConfig,
    poll_interval: Duration,
) -> Result<(), WorkerError> {
    loop {
        let report = run_once(pool, config).await?;
        if report.claimed == 0 {
            tokio::time::sleep(poll_interval).await;
        }
    }
}

fn policy_reason(error: &DeliveryError) -> &'static str {
    match error {
        DeliveryError::AlreadyDelivered => "a delivered command is never attempted again",
        DeliveryError::DeadLettered => {
            "a dead letter is never retried automatically; a human replay gives it a fresh budget"
        }
        DeliveryError::Expired => {
            "a command that passed its deadline is never delivered; a new command has to be issued"
        }
        DeliveryError::InvalidMaxAttempts => "the delivery bound must be at least one",
    }
}

/// The deadline a command carries, when it declares one.
fn message_deadline(cloudevent: &Value) -> Option<DateTime<Utc>> {
    cloudevent
        .get("data")?
        .get("deadline_at")?
        .as_str()
        .and_then(|raw| DateTime::parse_from_rfc3339(raw).ok())
        .map(|parsed| parsed.with_timezone(&Utc))
}

/// The key the source system can deduplicate on: the command id when the
/// message carries one, otherwise the CloudEvent id.
fn idempotency_key(cloudevent: &Value) -> String {
    cloudevent
        .get("data")
        .and_then(|data| data.get("command_id"))
        .and_then(Value::as_str)
        .or_else(|| cloudevent.get("id").and_then(Value::as_str))
        .unwrap_or_default()
        .to_string()
}

fn header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|window| window == b"\r\n\r\n")
}

fn declared_length(head: &[u8]) -> Option<usize> {
    String::from_utf8_lossy(head)
        .lines()
        .find_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
}

fn status_code(raw: &[u8]) -> Result<u16, String> {
    let head = String::from_utf8_lossy(raw);
    let line = head
        .lines()
        .next()
        .ok_or_else(|| "the source system sent an empty response".to_string())?;
    line.split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed status line: {line}"))
}

/// One HTTP/1.1 POST over a plain TCP socket.
///
/// Written by hand because no HTTP client crate is available in the offline
/// dependency set; the request is deliberately minimal and closes the
/// connection after the response so that no pooled socket can go stale.
async fn post_json(
    endpoint: &Endpoint,
    body: &[u8],
    idempotency_key: &str,
    timeout: Duration,
) -> Result<u16, String> {
    if endpoint.path.chars().any(char::is_control)
        || idempotency_key.chars().any(char::is_control)
        || endpoint
            .token
            .as_ref()
            .is_some_and(|token| token.chars().any(char::is_control))
    {
        return Err("HTTP request fields must not contain control characters".into());
    }
    let parsed =
        url::Url::parse(&endpoint.base_url).map_err(|_| "invalid endpoint URL".to_string())?;
    if parsed.scheme() != "http" {
        return Err(format!(
            "only plaintext http endpoints are supported: {}",
            endpoint.base_url
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("endpoint {} has no host", endpoint.base_url))?;
    let port = parsed.port().unwrap_or(80);
    let address = format!("{host}:{port}");

    tokio::time::timeout(timeout, async {
        let mut stream = TcpStream::connect(&address)
            .await
            .map_err(|error| format!("connect {address}: {error}"))?;

        let mut request = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nIdempotency-Key: {}\r\nConnection: close\r\n",
            endpoint.path,
            address,
            body.len(),
            idempotency_key
        );
        if let Some(token) = &endpoint.token {
            request.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        request.push_str("\r\n");

        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| format!("write request: {error}"))?;
        stream
            .write_all(body)
            .await
            .map_err(|error| format!("write body: {error}"))?;
        stream
            .flush()
            .await
            .map_err(|error| format!("flush: {error}"))?;

        let mut raw = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let read = stream
                .read(&mut chunk)
                .await
                .map_err(|error| format!("read response: {error}"))?;
            if read == 0 {
                break;
            }
            raw.extend_from_slice(&chunk[..read]);
            if let Some(end) = header_end(&raw) {
                match declared_length(&raw[..end]) {
                    Some(declared) if raw.len() >= end + 4 + declared => break,
                    Some(_) => {}
                    None => break,
                }
            }
        }

        status_code(&raw)
    })
    .await
    .map_err(|_| format!("timeout after {} ms", timeout.as_millis()))?
}
