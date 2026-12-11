mod common;

use std::process::{Command, Output};

use axum::http::StatusCode;
use common::*;
use qms_api::auth::{hash_token, verify_password};
use qms_api::db::{load_chain, Tx};
use qms_api::tenant_admin::{
    create_actor, create_tenant, issue_machine_token, revoke_machine_token, set_tenant_status,
    CreateActor, CreateTenant, MAX_MACHINE_TOKEN_TTL_SECONDS,
};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

const INITIAL_PASSWORD: &str = "IsolatedAdminPass123!";
const ACTOR_PASSWORD: &str = "IsolatedActorPass456!";
const MACHINE_SECRET: &str = "isolated-machine-secret-0123456789abcdef";

async fn enterprise(app: &TestApp, code: &str, email: &str) -> (Uuid, Uuid) {
    let created = create_tenant(
        &app.admin_pool,
        CreateTenant {
            company_name: &format!("Enterprise {code}"),
            tenant_code: code,
            admin_email: email,
            admin_name: "Initial tenant administrator",
            password: INITIAL_PASSWORD,
        },
    )
    .await
    .expect("admit enterprise");
    (created.tenant_id, created.admin_actor_id)
}

async fn machine(app: &TestApp, tenant: Uuid, kind: &str, gate: &str) -> Uuid {
    create_actor(
        &app.admin_pool,
        CreateActor {
            tenant_id: tenant,
            name: "Explicitly scoped connector",
            email: &format!("{}@example.test", Uuid::new_v4()),
            kind,
            max_gate: gate,
            roles: &["SOURCE_SYSTEM".to_string()],
            source_systems: &["LIMS".to_string()],
            password: None,
        },
    )
    .await
    .expect("create machine actor")
}

async fn enterprise_login(app: &TestApp, code: &str, email: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/auth/login").body(json!({
            "company_name": format!("Enterprise {code}"), "email": email, "password": INITIAL_PASSWORD,
        })),
    )
    .await
}

async fn admin_tx(app: &TestApp, tenant: Uuid) -> Tx {
    let mut tx = app.admin_pool.begin().await.expect("admin transaction");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(tenant.to_string())
        .execute(&mut *tx)
        .await
        .expect("pin admin tenant");
    tx
}

#[tokio::test]
async fn admits_non_demo_enterprise_and_g0_identity_admin_without_quality_escalation() {
    let app = create_app().await;
    let (tenant, actor) = enterprise(&app, "ENTERPRISE-1", "admin-one@example.test").await;
    let row = sqlx::query(
        "SELECT t.name, t.status, t.is_demo AS tenant_demo, a.kind, a.roles, a.max_gate,
                a.is_demo AS actor_demo, a.active, c.password_hash
           FROM tenants t JOIN actors a ON a.tenant_id = t.id
           JOIN auth_credentials c ON c.tenant_id = t.id AND c.actor_id = a.id
          WHERE t.id = $1 AND a.id = $2",
    )
    .bind(tenant)
    .bind(actor)
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(row.get::<String, _>("name"), "Enterprise ENTERPRISE-1");
    assert_eq!(row.get::<String, _>("status"), "ACTIVE");
    assert_eq!(row.get::<String, _>("kind"), "HUMAN");
    assert_eq!(row.get::<String, _>("max_gate"), "G0");
    assert_eq!(row.get::<Vec<String>, _>("roles"), vec!["TENANT_ADMIN"]);
    assert!(!row.get::<bool, _>("tenant_demo"));
    assert!(!row.get::<bool, _>("actor_demo"));
    assert!(row.get::<bool, _>("active"));
    let password_hash: String = row.get("password_hash");
    assert_ne!(password_hash, INITIAL_PASSWORD);
    assert!(verify_password(&password_hash, INITIAL_PASSWORD));

    let (status, login) = enterprise_login(&app, "ENTERPRISE-1", "admin-one@example.test").await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let token = login["token"].as_str().unwrap();
    let (status, me) = send(&app, Req::get("/api/v1/auth/me").token(token)).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["actor"]["id"], actor.to_string());
    assert_eq!(me["actor"]["max_gate"], "G0");

    let mut tx = admin_tx(&app, tenant).await;
    let chain = load_chain(&mut tx, tenant).await.unwrap();
    assert!(chain.iter().any(|r| r.action == "TENANT_CREATED"));
    assert!(chain.iter().any(|r| r.action == "ACTOR_CREATED"));
    for record in &chain {
        let payload = record.payload.to_string();
        assert!(!payload.contains(INITIAL_PASSWORD));
        assert!(!payload.contains(&password_hash));
        if matches!(record.action.as_str(), "TENANT_CREATED" | "ACTOR_CREATED") {
            assert!(record.payload["database_role"].is_string());
            assert_eq!(record.payload["via"], "QMS_ADMIN_CLI");
        }
    }
    assert!(qms_kernel::audit::verify_chain(tenant, &chain).valid);
    tx.commit().await.unwrap();
    let (status, _) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(token)
            .idem(&idem_key())
            .body(json!({"title": "Must not bypass quality duties", "severity": "MAJOR", "site_id": "SITE-A"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    app.cleanup().await;
}

#[tokio::test]
async fn duplicate_names_codes_and_invalid_admission_roll_back_without_orphans() {
    let app = create_app().await;
    enterprise(&app, "UNIQUE-CODE", "unique@example.test").await;
    let before: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM tenants), (SELECT count(*) FROM actors),
                (SELECT count(*) FROM auth_credentials), (SELECT count(*) FROM audit_records)",
    )
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    for (name, code, email, password) in [
        (
            "Other company",
            " UNIQUE-CODE ",
            "other@example.test",
            INITIAL_PASSWORD,
        ),
        (
            " Enterprise UNIQUE-CODE ",
            "OTHER-CODE",
            "other@example.test",
            INITIAL_PASSWORD,
        ),
        (" ", "BLANK-NAME", "other@example.test", INITIAL_PASSWORD),
        ("Other company", " ", "other@example.test", INITIAL_PASSWORD),
        ("Other company", "BAD-EMAIL", " ", INITIAL_PASSWORD),
        ("Other company", "NO-PASSWORD", "other@example.test", " "),
        (
            "Other company",
            "SHORT-PASSWORD",
            "other@example.test",
            "short",
        ),
    ] {
        assert!(create_tenant(
            &app.admin_pool,
            CreateTenant {
                company_name: name,
                tenant_code: code,
                admin_email: email,
                admin_name: "Administrator",
                password,
            },
        )
        .await
        .is_err());
    }
    let after: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM tenants), (SELECT count(*) FROM actors),
                (SELECT count(*) FROM auth_credentials), (SELECT count(*) FROM audit_records)",
    )
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(before, after);
    app.cleanup().await;
}

#[tokio::test]
async fn same_email_can_administer_multiple_tenants_with_scoped_login() {
    let app = create_app().await;
    let (_, actor_a) = enterprise(&app, "EMAIL-A", "shared-admin@example.test").await;
    let (_, actor_b) = enterprise(&app, "EMAIL-B", "shared-admin@example.test").await;
    for (code, actor) in [("EMAIL-A", actor_a), ("EMAIL-B", actor_b)] {
        let (status, body) = enterprise_login(&app, code, "shared-admin@example.test").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["actor"]["id"], actor.to_string());
    }
    app.cleanup().await;
}

#[tokio::test]
async fn explicit_human_quality_role_and_gate_require_separate_actor_creation() {
    let app = create_app().await;
    let (tenant, initial) = enterprise(&app, "QUALITY-ROLE", "identity@example.test").await;
    let actor = create_actor(
        &app.admin_pool,
        CreateActor {
            tenant_id: tenant,
            name: "Approved quality manager",
            email: "approved@example.test",
            kind: "HUMAN",
            max_gate: "G3",
            roles: &["QA_MANAGER".to_string()],
            source_systems: &[],
            password: Some(ACTOR_PASSWORD),
        },
    )
    .await
    .unwrap();
    let row = sqlx::query("SELECT max_gate, roles FROM actors WHERE id = $1 AND tenant_id = $2")
        .bind(actor)
        .bind(tenant)
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("max_gate"), "G3");
    assert_eq!(row.get::<Vec<String>, _>("roles"), vec!["QA_MANAGER"]);
    let gate: String = sqlx::query_scalar("SELECT max_gate FROM actors WHERE id = $1")
        .bind(initial)
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    assert_eq!(gate, "G0");
    assert!(create_actor(
        &app.admin_pool,
        CreateActor {
            tenant_id: tenant,
            name: "Duplicate",
            email: "approved@example.test",
            kind: "HUMAN",
            max_gate: "G3",
            roles: &["QA_MANAGER".to_string()],
            source_systems: &[],
            password: Some(ACTOR_PASSWORD),
        },
    )
    .await
    .is_err());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM actors WHERE tenant_id = $1")
        .bind(tenant)
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
    app.cleanup().await;
}

#[tokio::test]
async fn suspension_archive_revoke_credentials_preserve_data_and_are_audited() {
    let app = create_app().await;
    let (tenant, human) = enterprise(&app, "LIFECYCLE", "lifecycle@example.test").await;
    let actor = machine(&app, tenant, "SYSTEM", "G2").await;
    let credential = issue_machine_token(&app.admin_pool, tenant, actor, 3600, MACHINE_SECRET)
        .await
        .unwrap();
    let (status, login) = enterprise_login(&app, "LIFECYCLE", "lifecycle@example.test").await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let session = login["token"].as_str().unwrap();
    let document = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO controlled_documents
         (id, tenant_id, doc_no, title, version, status, category, content_hash)
         VALUES ($1, $2, 'RETAINED', 'Retained evidence', '1', 'EFFECTIVE', 'QA', 'digest')",
    )
    .bind(document)
    .bind(tenant)
    .execute(&app.admin_pool)
    .await
    .unwrap();
    assert!(
        set_tenant_status(&app.admin_pool, tenant, "ARCHIVED", "No direct archive")
            .await
            .is_err()
    );
    assert!(set_tenant_status(&app.admin_pool, tenant, "SUSPENDED", " ")
        .await
        .is_err());
    assert!(
        set_tenant_status(&app.admin_pool, tenant, "UNKNOWN", "Invalid status")
            .await
            .is_err()
    );
    set_tenant_status(&app.admin_pool, tenant, "SUSPENDED", "Contract review")
        .await
        .unwrap();
    assert_ne!(
        enterprise_login(&app, "LIFECYCLE", "lifecycle@example.test")
            .await
            .0,
        StatusCode::OK
    );
    for token in [session, MACHINE_SECRET] {
        assert_ne!(
            send(&app, Req::get("/api/v1/auth/me").token(token)).await.0,
            StatusCode::OK
        );
    }
    assert!(qms_api::db::begin_tenant(&app.app_pool, tenant)
        .await
        .is_err());
    assert!(
        issue_machine_token(&app.admin_pool, tenant, actor, 3600, MACHINE_SECRET)
            .await
            .is_err()
    );
    assert!(create_actor(
        &app.admin_pool,
        CreateActor {
            tenant_id: tenant,
            name: "Not admitted",
            email: "blocked@example.test",
            kind: "SYSTEM",
            max_gate: "G1",
            roles: &[],
            source_systems: &[],
            password: None,
        },
    )
    .await
    .is_err());
    let revoked: bool =
        sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM machine_credentials WHERE id = $1")
            .bind(credential)
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert!(revoked);
    let sessions_revoked: bool = sqlx::query_scalar(
        "SELECT bool_and(revoked_at IS NOT NULL) FROM sessions WHERE tenant_id = $1",
    )
    .bind(tenant)
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert!(sessions_revoked);
    set_tenant_status(&app.admin_pool, tenant, "ACTIVE", "Review approved")
        .await
        .unwrap();
    for token in [session, MACHINE_SECRET] {
        assert_ne!(
            send(&app, Req::get("/api/v1/auth/me").token(token)).await.0,
            StatusCode::OK
        );
    }
    // A revoked secret can never be reissued, even after reactivation.
    assert!(
        issue_machine_token(&app.admin_pool, tenant, actor, 3600, MACHINE_SECRET)
            .await
            .is_err()
    );
    let (status, fresh) = enterprise_login(&app, "LIFECYCLE", "lifecycle@example.test").await;
    assert_eq!(status, StatusCode::OK, "{fresh}");
    set_tenant_status(&app.admin_pool, tenant, "SUSPENDED", "End of service")
        .await
        .unwrap();
    set_tenant_status(&app.admin_pool, tenant, "ARCHIVED", "Retention only")
        .await
        .unwrap();
    for status in ["ACTIVE", "SUSPENDED", "ARCHIVED"] {
        assert!(
            set_tenant_status(&app.admin_pool, tenant, status, "Terminal archive")
                .await
                .is_err()
        );
    }
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM actors WHERE tenant_id = $1),
                (SELECT count(*) FROM auth_credentials WHERE actor_id = $2 AND tenant_id = $1),
                (SELECT count(*) FROM controlled_documents WHERE id = $3 AND tenant_id = $1)",
    )
    .bind(tenant)
    .bind(human)
    .bind(document)
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(counts, (2, 1, 1));
    let mut tx = admin_tx(&app, tenant).await;
    let chain = load_chain(&mut tx, tenant).await.unwrap();
    assert_eq!(
        chain
            .iter()
            .filter(|r| r.action == "TENANT_STATUS_CHANGED")
            .count(),
        4
    );
    assert!(chain
        .iter()
        .any(|r| r.payload["reason"] == "Retention only"));
    for record in &chain {
        assert!(!record.payload.to_string().contains(MACHINE_SECRET));
        assert!(!record.payload.to_string().contains(INITIAL_PASSWORD));
    }
    assert!(qms_kernel::audit::verify_chain(tenant, &chain).valid);
    tx.commit().await.unwrap();
    app.cleanup().await;
}

#[tokio::test]
async fn machine_credentials_are_hash_only_scoped_finite_non_demo_and_revocable() {
    let app = create_app().await;
    let (tenant, human) = enterprise(&app, "MACHINES-A", "machines-a@example.test").await;
    let (other, _) = enterprise(&app, "MACHINES-B", "machines-b@example.test").await;
    let actor = machine(&app, tenant, "AGENT", "G1").await;
    assert!(
        issue_machine_token(&app.admin_pool, other, actor, 3600, MACHINE_SECRET)
            .await
            .is_err()
    );
    assert!(
        issue_machine_token(&app.admin_pool, tenant, human, 3600, MACHINE_SECRET)
            .await
            .is_err()
    );
    assert!(issue_machine_token(
        &app.admin_pool,
        TENANT_A,
        AGENT_ACTOR_ID,
        3600,
        MACHINE_SECRET
    )
    .await
    .is_err());
    for ttl in [0, -1, MAX_MACHINE_TOKEN_TTL_SECONDS + 1, i64::MAX] {
        assert!(
            issue_machine_token(&app.admin_pool, tenant, actor, ttl, MACHINE_SECRET)
                .await
                .is_err()
        );
    }
    assert!(
        issue_machine_token(&app.admin_pool, tenant, actor, 3600, "short")
            .await
            .is_err()
    );
    let credential = issue_machine_token(&app.admin_pool, tenant, actor, 3600, MACHINE_SECRET)
        .await
        .unwrap();
    let stored: Value =
        sqlx::query_scalar("SELECT to_jsonb(c) FROM machine_credentials c WHERE id = $1")
            .bind(credential)
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert_eq!(stored["token_hash"], hash_token(MACHINE_SECRET));
    assert!(!stored.to_string().contains(MACHINE_SECRET));
    assert!(stored["expires_at"].is_string());
    assert!(stored["revoked_at"].is_null());
    let (status, me) = send(&app, Req::get("/api/v1/auth/me").token(MACHINE_SECRET)).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["actor"]["id"], actor.to_string());
    assert!(
        revoke_machine_token(&app.admin_pool, other, credential, "Wrong tenant")
            .await
            .is_err()
    );
    assert!(revoke_machine_token(
        &app.admin_pool,
        tenant,
        Uuid::new_v4(),
        "Missing credential"
    )
    .await
    .is_err());
    assert!(
        revoke_machine_token(&app.admin_pool, tenant, credential, " ")
            .await
            .is_err()
    );
    let revoked: bool =
        sqlx::query_scalar("SELECT revoked_at IS NOT NULL FROM machine_credentials WHERE id = $1")
            .bind(credential)
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert!(!revoked);
    revoke_machine_token(&app.admin_pool, tenant, credential, "Credential rotation")
        .await
        .unwrap();
    assert_ne!(
        send(&app, Req::get("/api/v1/auth/me").token(MACHINE_SECRET))
            .await
            .0,
        StatusCode::OK
    );
    assert!(
        revoke_machine_token(&app.admin_pool, tenant, credential, "Already revoked")
            .await
            .is_err()
    );
    let actor_audit: Value = sqlx::query_scalar(
        "SELECT payload FROM audit_records WHERE tenant_id = $1 AND action = 'MACHINE_TOKEN_REVOKED'",
    ).bind(tenant).fetch_one(&app.admin_pool).await.unwrap();
    assert_eq!(actor_audit["actor_id"], actor.to_string());
    assert_eq!(actor_audit["reason"], "Credential rotation");
    assert!(!actor_audit.to_string().contains(MACHINE_SECRET));
    let expired_secret = "isolated-expiring-machine-0123456789abcdef";
    let expired = issue_machine_token(&app.admin_pool, tenant, actor, 1, expired_secret)
        .await
        .unwrap();
    sqlx::query("UPDATE machine_credentials SET expires_at = now() - interval '1 second' WHERE tenant_id = $1 AND actor_id = $2 AND id = $3")
        .bind(tenant).bind(actor).bind(expired).execute(&app.admin_pool).await.unwrap();
    assert_ne!(
        send(&app, Req::get("/api/v1/auth/me").token(expired_secret))
            .await
            .0,
        StatusCode::OK
    );
    app.cleanup().await;
}

#[tokio::test]
async fn invalid_identity_kind_gate_and_inactive_actors_cannot_get_machine_credentials() {
    let app = create_app().await;
    let (tenant, _) = enterprise(&app, "INVALID-ACTOR", "invalid-actor@example.test").await;
    for (kind, gate, password) in [
        ("UNKNOWN", "G0", None),
        ("AGENT", "G2", None),
        ("AGENT", "G3", None),
        ("SYSTEM", "G3", None),
        ("HUMAN", "G4", Some(ACTOR_PASSWORD)),
        ("HUMAN", "G0", None),
        ("SYSTEM", "G1", Some(ACTOR_PASSWORD)),
    ] {
        assert!(create_actor(
            &app.admin_pool,
            CreateActor {
                tenant_id: tenant,
                name: "Invalid",
                email: "invalid@example.test",
                kind,
                max_gate: gate,
                roles: &[],
                source_systems: &[],
                password,
            },
        )
        .await
        .is_err());
    }
    let actor = machine(&app, tenant, "SYSTEM", "G2").await;
    sqlx::query("UPDATE actors SET active = false WHERE tenant_id = $1 AND id = $2")
        .bind(tenant)
        .bind(actor)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    assert!(
        issue_machine_token(&app.admin_pool, tenant, actor, 3600, MACHINE_SECRET)
            .await
            .is_err()
    );
    app.cleanup().await;
}

fn cli(app: &TestApp, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qms-admin"))
        .args(args)
        .env(
            "QMS_ADMIN_DATABASE_URL",
            replace_database(&admin_url(), &app.database),
        )
        .env("QMS_INITIAL_ADMIN_PASSWORD", INITIAL_PASSWORD)
        .env("QMS_INITIAL_ACTOR_PASSWORD", ACTOR_PASSWORD)
        .env("QMS_MACHINE_TOKEN", MACHINE_SECRET)
        .output()
        .expect("run privileged CLI")
}

fn assert_no_secrets(output: &Output) {
    for secret in [INITIAL_PASSWORD, ACTOR_PASSWORD, MACHINE_SECRET] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    }
}

#[tokio::test]
async fn cli_uses_environment_secrets_and_runtime_app_role_is_denied() {
    let app = create_app().await;
    let output = cli(
        &app,
        &[
            "create-tenant",
            "--company-name",
            "CLI Enterprise",
            "--tenant-code",
            "CLI-ENTERPRISE",
            "--admin-email",
            "cli-admin@example.test",
            "--admin-name",
            "CLI Administrator",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_no_secrets(&output);
    let tenant: Uuid = sqlx::query_scalar("SELECT id FROM tenants WHERE code = 'CLI-ENTERPRISE'")
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    let tenant_text = tenant.to_string();
    let output = cli(
        &app,
        &[
            "create-actor",
            "--tenant-id",
            &tenant_text,
            "--name",
            "CLI connector",
            "--email",
            "cli-machine@example.test",
            "--kind",
            "SYSTEM",
            "--max-gate",
            "G2",
            "--roles",
            "SOURCE_SYSTEM",
            "--source-systems",
            "LIMS,WMS",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_no_secrets(&output);
    let actor: Uuid = sqlx::query_scalar(
        "SELECT id FROM actors WHERE tenant_id = $1 AND email = 'cli-machine@example.test'",
    )
    .bind(tenant)
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    let actor_text = actor.to_string();
    let output = cli(
        &app,
        &[
            "issue-machine-token",
            "--tenant-id",
            &tenant_text,
            "--actor-id",
            &actor_text,
            "--expires-in-seconds",
            "3600",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_no_secrets(&output);
    let credential: Uuid = sqlx::query_scalar(
        "SELECT id FROM machine_credentials WHERE tenant_id = $1 AND actor_id = $2",
    )
    .bind(tenant)
    .bind(actor)
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    let credential_text = credential.to_string();
    let output = cli(
        &app,
        &[
            "revoke-machine-token",
            "--tenant-id",
            &tenant_text,
            "--credential-id",
            &credential_text,
            "--reason",
            "Rotation approved",
        ],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_no_secrets(&output);
    let denied = create_tenant(
        &app.app_pool,
        CreateTenant {
            company_name: "Forbidden",
            tenant_code: "FORBIDDEN",
            admin_email: "forbidden@example.test",
            admin_name: "Forbidden",
            password: INITIAL_PASSWORD,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(denied.code, "PRIVILEGED_ADMIN_REQUIRED");
    let denied = create_actor(
        &app.app_pool,
        CreateActor {
            tenant_id: tenant,
            name: "Forbidden actor",
            email: "forbidden-actor@example.test",
            kind: "SYSTEM",
            max_gate: "G1",
            roles: &[],
            source_systems: &[],
            password: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(denied.code, "PRIVILEGED_ADMIN_REQUIRED");
    assert_eq!(
        set_tenant_status(&app.app_pool, tenant, "SUSPENDED", "Forbidden")
            .await
            .unwrap_err()
            .code,
        "PRIVILEGED_ADMIN_REQUIRED"
    );
    assert_eq!(
        issue_machine_token(&app.app_pool, tenant, actor, 3600, MACHINE_SECRET)
            .await
            .unwrap_err()
            .code,
        "PRIVILEGED_ADMIN_REQUIRED"
    );
    assert_eq!(
        revoke_machine_token(&app.app_pool, tenant, credential, "Forbidden")
            .await
            .unwrap_err()
            .code,
        "PRIVILEGED_ADMIN_REQUIRED"
    );
    let output = cli(
        &app,
        &[
            "set-tenant-status",
            "--database-url",
            &app.app_url,
            "--tenant-id",
            &tenant_text,
            "--status",
            "SUSPENDED",
            "--reason",
            "Forbidden",
        ],
    );
    assert!(!output.status.success());
    assert_no_secrets(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("PRIVILEGED_ADMIN_REQUIRED"));
    // Admission commands must not silently fall back to the runtime URL.
    let output = Command::new(env!("CARGO_BIN_EXE_qms-admin"))
        .args([
            "set-tenant-status",
            "--tenant-id",
            &tenant_text,
            "--status",
            "SUSPENDED",
            "--reason",
            "Forbidden",
        ])
        .env_remove("QMS_ADMIN_DATABASE_URL")
        .env("QMS_DATABASE_URL", &app.app_url)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert_no_secrets(&output);
    let output = cli(&app, &["issue-machine-token", "--token", MACHINE_SECRET]);
    assert!(!output.status.success());
    assert_no_secrets(&output);
    app.cleanup().await;
}
