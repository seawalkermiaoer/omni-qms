//! Tenant-qualified human login and stored machine identity regression tests.
//! All fixtures live in the isolated database created by the common harness.

mod common;

use axum::http::StatusCode;
use common::*;
use qms_api::auth::{hash_password, hash_token, resolve_token};
use qms_api::config::AppConfig;
use qms_api::state::AppState;
use qms_kernel::gate::{authorize, Action, Gate, IdentityKind};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

const SHARED_EMAIL: &str = "shared-auth@example.test";
const PASSWORD_A: &str = "SyntheticCompanyA123!";
const PASSWORD_B: &str = "SyntheticCompanyB456!";

struct Company {
    id: Uuid,
    name: String,
    code: String,
    human: Uuid,
    agent: Uuid,
    system: Uuid,
}

async fn company(app: &TestApp, password: &str) -> Company {
    let id = Uuid::new_v4();
    let fixture = Company {
        id,
        name: format!("Synthetic authentication enterprise {id}"),
        code: format!("AUTH-{id}"),
        human: Uuid::new_v4(),
        agent: Uuid::new_v4(),
        system: Uuid::new_v4(),
    };
    sqlx::query("INSERT INTO tenants (id, code, name, is_demo) VALUES ($1, $2, $3, false)")
        .bind(id)
        .bind(&fixture.code)
        .bind(&fixture.name)
        .execute(&app.admin_pool)
        .await
        .expect("insert isolated non-demo company");
    for (actor_id, kind, gate, email, roles, systems) in [
        (
            fixture.human,
            "HUMAN",
            "G3",
            Some(SHARED_EMAIL),
            vec!["QA_MANAGER"],
            vec!["LIMS"],
        ),
        (fixture.agent, "AGENT", "G1", None, vec!["AI_AGENT"], vec![]),
        (
            fixture.system,
            "SYSTEM",
            "G2",
            None,
            vec!["SOURCE_SYSTEM"],
            vec!["LIMS"],
        ),
    ] {
        sqlx::query(
            "INSERT INTO actors
                (id, tenant_id, kind, display_name, email, max_gate, roles,
                 allowed_source_systems, site_scope, is_demo)
             VALUES ($1, $2, $3, 'Synthetic authentication actor', $4, $5, $6, $7,
                     ARRAY['SITE-A'], false)",
        )
        .bind(actor_id)
        .bind(id)
        .bind(kind)
        .bind(email)
        .bind(gate)
        .bind(roles)
        .bind(systems)
        .execute(&app.admin_pool)
        .await
        .expect("insert isolated non-demo actor");
    }
    sqlx::query(
        "INSERT INTO auth_credentials (actor_id, tenant_id, password_hash) VALUES ($1, $2, $3)",
    )
    .bind(fixture.human)
    .bind(id)
    .bind(hash_password(password, fixture.human.as_bytes()).expect("hash fixture password"))
    .execute(&app.admin_pool)
    .await
    .expect("insert isolated human password hash");
    fixture
}

fn production_state(app: &TestApp) -> AppState {
    let mut config = AppConfig::production(&app.app_pool_connect_string());
    config.object_store = qms_api::config::ObjectStoreConfig::Filesystem {
        root: app.object_store_root.clone(),
    };
    AppState::new(config, app.app_pool.clone())
}

fn use_production(app: &mut TestApp) {
    app.router = qms_api::build_router(production_state(app));
}

async fn machine(app: &TestApp, tenant: Uuid, actor: Uuid) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let token = qms_api::auth::generate_session_token();
    sqlx::query(
        "INSERT INTO machine_credentials (id, tenant_id, actor_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '1 hour')",
    )
    .bind(id)
    .bind(tenant)
    .bind(actor)
    .bind(hash_token(&token))
    .execute(&app.admin_pool)
    .await
    .expect("store only the synthetic machine token hash");
    (id, token)
}

async fn login_company(app: &TestApp, company_name: &str, password: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/auth/login").body(json!({
            "company_name": company_name,
            "email": SHARED_EMAIL,
            "password": password
        })),
    )
    .await
}

async fn human_token(app: &TestApp, fixture: &Company, password: &str) -> String {
    let (status, body) = login_company(app, &fixture.name, password).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["token"]
        .as_str()
        .expect("opaque human token")
        .to_string()
}

async fn assert_token_denied(app: &TestApp, token: &str, code: &str) {
    let (status, body) = send(app, Req::get("/api/v1/auth/me").token(token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(error_code(&body), code, "{body}");
    assert_error_shape(&body);
}

#[tokio::test]
async fn same_email_is_resolved_by_exact_trimmed_company_name_only() {
    let mut app = create_app().await;
    let a = company(&app, PASSWORD_A).await;
    let b = company(&app, PASSWORD_B).await;
    use_production(&mut app);

    for (fixture, password) in [(&a, PASSWORD_A), (&b, PASSWORD_B)] {
        let (status, body) = login_company(&app, &format!("  {}  ", fixture.name), password).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["tenant_id"], fixture.id.to_string());
        assert_eq!(body["actor"]["id"], fixture.human.to_string());
    }

    // Neither a different company's password nor a code/id may select another tenant.
    let mut generic_message: Option<String> = None;
    for (name, email, password) in [
        (a.name.clone(), SHARED_EMAIL, PASSWORD_B),
        (b.name.clone(), SHARED_EMAIL, PASSWORD_A),
        (a.code.clone(), SHARED_EMAIL, PASSWORD_A),
        (a.id.to_string(), SHARED_EMAIL, PASSWORD_A),
        (a.name.to_lowercase(), SHARED_EMAIL, PASSWORD_A),
        (format!("{} subsidiary", a.name), SHARED_EMAIL, PASSWORD_A),
        (a.name.clone(), "unknown@example.test", PASSWORD_A),
        (a.name.clone(), "   ", PASSWORD_A),
        (a.name.clone(), SHARED_EMAIL, ""),
        (a.name.clone(), SHARED_EMAIL, "   "),
        (String::new(), SHARED_EMAIL, PASSWORD_A),
        (" \t\n ".to_string(), SHARED_EMAIL, PASSWORD_A),
    ] {
        let (status, body) = send(
            &app,
            Req::post("/api/v1/auth/login").body(json!({
                "company_name": name,
                "email": email,
                "password": password,
                "tenant_id": b.id
            })),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(error_code(&body), "INVALID_CREDENTIALS", "{body}");
        let message = body["message"].as_str().expect("generic message");
        if let Some(expected) = &generic_message {
            assert_eq!(message, expected.as_str());
        } else {
            generic_message = Some(message.to_string());
        }
    }

    // Caller-supplied tenant_id cannot replace the mandatory enterprise name.
    for payload in [
        json!({"email": SHARED_EMAIL, "password": PASSWORD_A, "tenant_id": a.id}),
        json!({"company_name": a.name, "password": PASSWORD_A}),
        json!({"company_name": a.name, "email": SHARED_EMAIL}),
        json!({"company_name": null, "email": SHARED_EMAIL, "password": PASSWORD_A}),
        json!({"company_name": 42, "email": SHARED_EMAIL, "password": PASSWORD_A}),
    ] {
        let (status, body) = send(&app, Req::post("/api/v1/auth/login").body(payload)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let (status, body) = send(
        &app,
        Req::post("/api/v1/auth/login").body(json!({
            "company_name": a.name,
            "email": SHARED_EMAIL,
            "password": PASSWORD_A,
            "tenant_id": b.id
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["tenant_id"], a.id.to_string());
    app.cleanup().await;
}

#[tokio::test]
async fn inactive_tenant_denies_new_login_existing_session_and_machine_tokens() {
    let mut app = create_app().await;
    let fixture = company(&app, PASSWORD_A).await;
    let (_, machine_token) = machine(&app, fixture.id, fixture.system).await;
    use_production(&mut app);
    let session = human_token(&app, &fixture, PASSWORD_A).await;

    for status in ["SUSPENDED", "CLOSED", "active"] {
        sqlx::query("UPDATE tenants SET status = $1 WHERE id = $2")
            .bind(status)
            .bind(fixture.id)
            .execute(&app.admin_pool)
            .await
            .expect("change isolated fixture status");
        let (status, body) = login_company(&app, &fixture.name, PASSWORD_A).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(error_code(&body), "TENANT_INACTIVE");
        assert_token_denied(&app, &session, "TENANT_INACTIVE").await;
        assert_token_denied(&app, &machine_token, "TENANT_INACTIVE").await;
    }
    app.cleanup().await;
}

#[tokio::test]
async fn fixed_tokens_also_require_an_active_tenant() {
    let app = create_app().await;
    sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
        .bind(TENANT_A)
        .execute(&app.admin_pool)
        .await
        .expect("suspend isolated demo tenant");
    for token in [AGENT_TOKEN, SOURCE_TOKEN, SOURCE_B_TOKEN] {
        assert_token_denied(&app, token, "TENANT_INACTIVE").await;
    }
    app.cleanup().await;
}

#[tokio::test]
async fn production_human_and_stored_machine_identities_preserve_scope_and_gates() {
    let mut app = create_app().await;
    let fixture = company(&app, PASSWORD_A).await;
    let (_, agent_token) = machine(&app, fixture.id, fixture.agent).await;
    let (_, system_token) = machine(&app, fixture.id, fixture.system).await;
    use_production(&mut app);
    let session = human_token(&app, &fixture, PASSWORD_A).await;
    let state = production_state(&app);
    let human = resolve_token(&state, &session)
        .await
        .expect("resolve human");
    assert_eq!(human.via, "SESSION");
    assert!(human.session_id.is_some());
    assert_eq!(human.actor.kind, IdentityKind::Human);
    assert_eq!(authorize(&human.actor, Action::Sign), Ok(Gate::G3));
    assert_eq!(human.site_scope, vec!["SITE-A"]);

    for (token, actor_id, kind, gate) in [
        (&agent_token, fixture.agent, IdentityKind::Agent, Gate::G1),
        (
            &system_token,
            fixture.system,
            IdentityKind::System,
            Gate::G2,
        ),
    ] {
        let context = resolve_token(&state, token).await.expect("resolve machine");
        assert_eq!(context.via, "MACHINE_TOKEN");
        assert!(context.session_id.is_none());
        assert_eq!(context.tenant_id, fixture.id);
        assert_eq!(context.actor.id, actor_id);
        assert_eq!(context.actor.kind, kind);
        assert_eq!(context.actor.max_gate, gate);
        assert_eq!(context.site_scope, vec!["SITE-A"]);
        assert!(authorize(&context.actor, Action::Sign).is_err());
        assert!(authorize(&context.actor, Action::CloseRecord).is_err());
        match kind {
            IdentityKind::Agent => {
                assert_eq!(
                    authorize(&context.actor, Action::CreateAiDraft),
                    Ok(Gate::G1)
                );
                assert!(authorize(&context.actor, Action::WriteRecord).is_err());
                assert!(authorize(&context.actor, Action::IssueContainmentCommand).is_err());
            }
            IdentityKind::System => {
                assert_eq!(
                    authorize(&context.actor, Action::RecordSourceFact),
                    Ok(Gate::G2)
                );
                assert_eq!(context.actor.allowed_source_systems, vec!["LIMS"]);
                assert!(authorize(&context.actor, Action::IssueContainmentCommand).is_err());
            }
            IdentityKind::Human => unreachable!(),
        }
        let (status, body) = send(&app, Req::get("/api/v1/auth/me").token(token)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["authenticated_via"], "MACHINE_TOKEN");
        assert_eq!(body["tenant_id"], fixture.id.to_string());
        assert!(body["session_id"].is_null());
        let (status, body) = send(
            &app,
            Req::get(&format!("/api/v1/documents/{DOC_TENANT_B_ID}")).token(token),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "foreign document: {body}");
        let (status, body) = send(
            &app,
            Req::get("/api/v1/auth/me")
                .token(token)
                .header("X-Tenant-Id", &TENANT_B.to_string()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(error_code(&body), "CALLER_CONTROLLED_IDENTITY_REJECTED");
    }
    app.cleanup().await;
}

#[tokio::test]
async fn expired_revoked_wrong_kind_inactive_and_foreign_machine_credentials_are_denied() {
    let mut app = create_app().await;
    let a = company(&app, PASSWORD_A).await;
    let b = company(&app, PASSWORD_B).await;
    let (expired_id, expired) = machine(&app, a.id, a.system).await;
    let (revoked_id, revoked) = machine(&app, a.id, a.system).await;
    let (_, wrong_kind) = machine(&app, a.id, a.human).await;
    let (_, inactive) = machine(&app, a.id, a.agent).await;
    sqlx::query(
        "UPDATE machine_credentials SET expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(expired_id)
    .execute(&app.admin_pool)
    .await
    .expect("expire isolated machine credential");
    sqlx::query("UPDATE machine_credentials SET revoked_at = now() WHERE id = $1")
        .bind(revoked_id)
        .execute(&app.admin_pool)
        .await
        .expect("revoke isolated machine credential");
    sqlx::query("UPDATE actors SET active = false WHERE id = $1")
        .bind(a.agent)
        .execute(&app.admin_pool)
        .await
        .expect("deactivate isolated actor");
    let foreign = qms_api::auth::generate_session_token();
    let result = sqlx::query(
        "INSERT INTO machine_credentials (id, tenant_id, actor_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '1 hour')",
    )
    .bind(Uuid::new_v4())
    .bind(a.id)
    .bind(b.system)
    .bind(hash_token(&foreign))
    .execute(&app.admin_pool)
    .await;
    let error = result.expect_err("foreign-tenant actor must violate composite foreign key");
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23503")
    );
    use_production(&mut app);
    for token in [&expired, &revoked, &wrong_kind, &foreign] {
        assert_token_denied(&app, token, "UNAUTHENTICATED").await;
    }
    assert_token_denied(&app, &inactive, "ACTOR_INACTIVE").await;
    app.cleanup().await;
}

#[tokio::test]
async fn production_rejects_demo_actor_or_demo_tenant_for_login_session_and_machine() {
    let mut app = create_app().await;
    let fixture = company(&app, PASSWORD_A).await;
    let (_, machine_token) = machine(&app, fixture.id, fixture.system).await;
    use_production(&mut app);
    let session = human_token(&app, &fixture, PASSWORD_A).await;

    for (tenant_demo, actor_demo) in [(true, false), (false, true), (true, true)] {
        sqlx::query("UPDATE tenants SET is_demo = $1 WHERE id = $2")
            .bind(tenant_demo)
            .bind(fixture.id)
            .execute(&app.admin_pool)
            .await
            .expect("set isolated tenant demo flag");
        sqlx::query("UPDATE actors SET is_demo = $1 WHERE tenant_id = $2")
            .bind(actor_demo)
            .bind(fixture.id)
            .execute(&app.admin_pool)
            .await
            .expect("set isolated actor demo flags");
        let (status, body) = login_company(&app, &fixture.name, PASSWORD_A).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(error_code(&body), "DEMO_CREDENTIAL_REJECTED");
        assert_token_denied(&app, &session, "DEMO_CREDENTIAL_REJECTED").await;
        assert_token_denied(&app, &machine_token, "DEMO_CREDENTIAL_REJECTED").await;
        let (status, body) = login_company(&app, &fixture.name, PASSWORD_B).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        assert_eq!(error_code(&body), "INVALID_CREDENTIALS");
    }
    app.cleanup().await;
}

#[tokio::test]
async fn configured_demo_fixed_token_cannot_fall_through_to_stored_machine_hash() {
    let mut app = create_app().await;
    let fixture = company(&app, PASSWORD_A).await;
    sqlx::query(
        "INSERT INTO machine_credentials (id, tenant_id, actor_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + interval '1 hour')",
    )
    .bind(Uuid::new_v4())
    .bind(fixture.id)
    .bind(fixture.agent)
    .bind(hash_token(AGENT_TOKEN))
    .execute(&app.admin_pool)
    .await
    .expect("insert hash colliding with synthetic fixed demo token");
    let mut config = AppConfig::production(&app.app_pool_connect_string());
    config.agent_token = Some(AGENT_TOKEN.to_string());
    config.agent_actor_id = Some(AGENT_ACTOR_ID);
    config.agent_tenant_id = Some(TENANT_A);
    app.router = qms_api::build_router(AppState::new(config.clone(), app.app_pool.clone()));
    assert_token_denied(&app, AGENT_TOKEN, "DEMO_CREDENTIAL_REJECTED").await;
    config.agent_actor_id = None;
    config.agent_tenant_id = None;
    app.router = qms_api::build_router(AppState::new(config, app.app_pool.clone()));
    assert_token_denied(&app, AGENT_TOKEN, "DEMO_CREDENTIAL_REJECTED").await;
    app.cleanup().await;
}

#[tokio::test]
async fn auth_schema_is_unambiguous_privilege_restricted_and_machine_rows_are_tenant_isolated() {
    let app = create_app().await;
    let fixture = company(&app, PASSWORD_A).await;
    let (credential_id, token) = machine(&app, fixture.id, fixture.system).await;
    let old_exists: bool =
        sqlx::query_scalar("SELECT to_regprocedure('public.qms_login_lookup(text)') IS NOT NULL")
            .fetch_one(&app.admin_pool)
            .await
            .expect("check removed global email lookup");
    assert!(!old_exists);
    for function in [
        "public.qms_login_lookup(text,text)",
        "public.qms_session_resolve(text)",
        "public.qms_machine_resolve(text)",
    ] {
        let row = sqlx::query(
            "SELECT p.prosecdef, p.proconfig,
                    has_function_privilege('qms_app', p.oid, 'EXECUTE') AS app_execute,
                    EXISTS (SELECT 1 FROM aclexplode(COALESCE(p.proacl, acldefault('f', p.proowner))) acl
                             WHERE acl.grantee = 0 AND acl.privilege_type = 'EXECUTE') AS public_execute
               FROM pg_proc p WHERE p.oid = to_regprocedure($1)",
        )
        .bind(function)
        .fetch_one(&app.admin_pool)
        .await
        .expect("auth resolver exists");
        assert!(row.get::<bool, _>("prosecdef"));
        assert!(row.get::<bool, _>("app_execute"));
        assert!(!row.get::<bool, _>("public_execute"));
        let settings: Vec<String> = row.get("proconfig");
        assert!(settings
            .iter()
            .any(|setting| setting == "search_path=pg_catalog, public, pg_temp"));
    }
    for (privilege, expected) in [
        ("SELECT", true),
        ("INSERT", false),
        ("UPDATE", false),
        ("DELETE", false),
    ] {
        let permitted: bool = sqlx::query_scalar(
            "SELECT has_table_privilege('qms_app', 'public.machine_credentials', $1)",
        )
        .bind(privilege)
        .fetch_one(&app.admin_pool)
        .await
        .expect("inspect machine credential grants");
        assert_eq!(permitted, expected);
    }
    let stored: String =
        sqlx::query_scalar("SELECT token_hash FROM machine_credentials WHERE id = $1")
            .bind(credential_id)
            .fetch_one(&app.admin_pool)
            .await
            .expect("read stored hash");
    assert_eq!(stored, hash_token(&token));

    let mut tx = app.app_pool.begin().await.expect("begin isolated RLS read");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM machine_credentials")
        .fetch_one(&mut *tx)
        .await
        .expect("read without tenant");
    assert_eq!(count, 0);
    for (tenant_id, expected) in [(fixture.id, 1_i64), (TENANT_B, 0_i64)] {
        sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
            .bind(tenant_id.to_string())
            .execute(&mut *tx)
            .await
            .expect("set isolated tenant context");
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM machine_credentials")
            .fetch_one(&mut *tx)
            .await
            .expect("read machine credentials through RLS");
        assert_eq!(count, expected);
    }
    tx.rollback().await.expect("rollback isolated RLS read");
    for (name, expected_code) in [
        (format!("  {}  ", fixture.name), "23505"),
        ("   ".to_string(), "23514"),
    ] {
        let result = sqlx::query("INSERT INTO tenants (id, code, name) VALUES ($1, $2, $3)")
            .bind(Uuid::new_v4())
            .bind(format!("AUTH-CONSTRAINT-{}", Uuid::new_v4()))
            .bind(name)
            .execute(&app.admin_pool)
            .await;
        let error = result.expect_err("ambiguous or blank company must be rejected");
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some(expected_code)
        );
    }
    app.cleanup().await;
}
