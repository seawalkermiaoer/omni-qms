mod common;

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use common::*;
use qms_api::{
    config::AppConfig,
    crypto::{sso_secret_aad, SecretCipher},
    error::ApiResult,
    sso::client::{HttpResponse, SsoHttpClient},
    state::AppState,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

struct MockSso {
    email: String,
    corporate_email: bool,
}

#[async_trait]
impl SsoHttpClient for MockSso {
    async fn get(&self, url: &str, _: &[(&str, &str)]) -> ApiResult<HttpResponse> {
        let body = if url.contains("/gettoken") {
            json!({"errcode":0,"access_token":"mock-corp-token","expires_in":7200})
        } else if url.contains("/getuserinfo") {
            json!({"errcode":0,"userid":"mock-subject"})
        } else if url.contains("/user/get") {
            if self.corporate_email {
                json!({"errcode":0,"biz_mail":self.email,"name":"Mock user"})
            } else {
                json!({"errcode":0,"email":self.email,"name":"Mock user"})
            }
        } else if url.contains("/user_info") {
            if self.corporate_email {
                json!({"code":0,"data":{"open_id":"mock-subject","enterprise_email":self.email,"name":"Mock user"}})
            } else {
                json!({"code":0,"data":{"open_id":"mock-subject","email":self.email,"name":"Mock user"}})
            }
        } else {
            json!({"openId":"mock-subject","email":self.email,"nick":"Mock user"})
        };
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
        })
    }
    async fn post_json(&self, url: &str, _: &[(&str, &str)], _: &Value) -> ApiResult<HttpResponse> {
        let body = if url.contains("/app_access_token/") {
            json!({"code":0,"app_access_token":"mock-app-token"})
        } else if url.contains("/oidc/") {
            json!({"code":0,"data":{"access_token":"mock-user-token"}})
        } else {
            json!({"accessToken":"mock-user-token"})
        };
        Ok(HttpResponse {
            status: 200,
            body: body.to_string(),
        })
    }
}

fn configure_router(app: &mut TestApp, email: &str) {
    configure_router_with_profile(app, email, true);
}

fn configure_router_with_profile(app: &mut TestApp, email: &str, corporate_email: bool) {
    let mut config = AppConfig::from_env_for_tests(&app.app_url);
    config.default_tenant_id = Some(TENANT_A);
    config.public_base_url = "http://localhost:5173".into();
    config.object_store = qms_api::config::ObjectStoreConfig::Filesystem {
        root: app.object_store_root.clone(),
    };
    let state = AppState::new(config, app.app_pool.clone())
        .with_secret_cipher(SecretCipher::from_raw_key([7; 32]))
        .with_sso_http(Arc::new(MockSso {
            email: email.into(),
            corporate_email,
        }));
    app.router = qms_api::build_router(state);
}

async fn location(app: &TestApp, path: &str) -> String {
    let response = app
        .router
        .clone()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    response.headers()["location"].to_str().unwrap().to_string()
}

async fn configure_provider(app: &TestApp, admin: &str, provider: &str) {
    let (status, body) = send(app, Req::put(&format!("/api/v1/admin/sso/providers/{provider}"))
        .token(admin).idem(&idem_key()).body(json!({"enabled":true,"client_id":"mock-app","client_secret":"mock-test-secret","corp_id":"mock-corp","agent_id":"1001"}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("mock-test-secret"));
}

async fn authorize_browser(app: &TestApp, provider: &str) -> (String, Option<String>) {
    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/auth/sso/{provider}/authorize?redirect_path=%2Fevents"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    let cookie = response
        .headers()
        .get("set-cookie")
        .map(|v| v.to_str().unwrap().to_string());
    (
        response.headers()["location"].to_str().unwrap().to_string(),
        cookie,
    )
}

async fn callback_browser(app: &TestApp, path: &str, cookie: &str) -> String {
    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri(path)
                .header("cookie", cookie.split(';').next().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FOUND);
    response.headers()["location"].to_str().unwrap().to_string()
}

async fn sso_callback(app: &TestApp, provider: &str) -> (String, String) {
    let (auth_url, cookie) = authorize_browser(app, provider).await;
    let url = url::Url::parse(&auth_url).unwrap();
    let state = url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .to_string();
    let callback = format!("/api/v1/auth/sso/{provider}/callback?state={state}&code=mock-code");
    (
        callback_browser(app, &callback, &cookie.unwrap()).await,
        callback,
    )
}

#[tokio::test]
async fn sso_state_requires_the_initiating_browser_before_consumption() {
    let mut app = create_app().await;
    configure_router(&mut app, QA_EMAIL);
    let admin = director_token(&app).await;
    configure_provider(&app, &admin, "feishu").await;
    let (auth_url, cookie) = authorize_browser(&app, "feishu").await;
    let url = url::Url::parse(&auth_url).unwrap();
    let state = url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .to_string();
    let callback = format!("/api/v1/auth/sso/feishu/callback?state={state}&code=mock-code");
    assert!(location(&app, &callback)
        .await
        .contains("SSO_STATE_INVALID"));
    assert!(
        callback_browser(&app, &callback, "qms_sso_feishu=wrong-browser")
            .await
            .contains("SSO_STATE_INVALID")
    );
    let cookie = cookie.expect("authorization must bind the browser");
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(callback_browser(&app, &callback, &cookie)
        .await
        .contains("ticket="));
    assert!(callback_browser(&app, &callback, &cookie)
        .await
        .contains("SSO_STATE_INVALID"));
    app.cleanup().await;
}

#[tokio::test]
async fn standalone_initialization_refuses_a_populated_instance() {
    let app = create_app().await;
    let result = qms_api::tenant_admin::init_standalone(
        &app.admin_pool,
        qms_api::tenant_admin::InitStandalone {
            company_name: "Isolated Group",
            tenant_code: "ISOLATED",
            admin_email: "isolated@example.test",
            admin_name: "Initial admin",
            password: "IsolatedAdmin123!",
            display_name: None,
            short_name: None,
            subtitle: None,
            logo_badge: None,
            default_site_code: "MAIN",
            default_site_name: "Main factory",
        },
    )
    .await;
    assert_eq!(result.unwrap_err().code, "STANDALONE_ALREADY_INITIALIZED");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM tenants WHERE code='ISOLATED'")
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
    app.cleanup().await;
}

#[tokio::test]
async fn object_sites_are_enforced_for_lists_details_revisions_and_writes() {
    let app = create_app().await;
    let admin = director_token(&app).await;
    let qa = qa_token(&app).await;
    let mut records = Vec::new();
    for site in [Some("PLANT-A"), Some("PLANT-B"), None] {
        let (status, record) = send(
            &app,
            Req::post("/api/v1/objects/ChangeControl/records")
                .token(&admin)
                .idem(&idem_key())
                .body(json!({"title":"Synthetic change","change_type":"PROCESS","site_id":site})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{record}");
        records.push(record["id"].as_str().unwrap().to_string());
    }
    sqlx::query("UPDATE actors SET site_scope=ARRAY['PLANT-A'] WHERE id=$1")
        .bind(QA_ACTOR_ID)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let (_, list) = send(
        &app,
        Req::get("/api/v1/objects/ChangeControl/records").token(&qa),
    )
    .await;
    let visible = list["items"].as_array().unwrap();
    assert!(visible.iter().any(|r| r["id"] == records[0]));
    assert!(visible.iter().any(|r| r["id"] == records[2]));
    assert!(!visible.iter().any(|r| r["id"] == records[1]));
    let (status, _) = send(
        &app,
        Req::get(&format!(
            "/api/v1/objects/ChangeControl/records/{}",
            records[1]
        ))
        .token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, detail) = send(
        &app,
        Req::get(&format!(
            "/api/v1/objects/ChangeControl/records/{}",
            records[2]
        ))
        .token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["revisions"].as_array().unwrap().len(), 1);
    let (status, _) = send(
        &app,
        Req::post("/api/v1/objects/ChangeControl/records")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"title":"Denied","change_type":"PROCESS","site_id":"PLANT-B"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, list) = send(
        &app,
        Req::get("/api/v1/objects/ChangeControl/records?site_id=PLANT-A").token(&admin),
    )
    .await;
    assert!(list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == records[0]));
    assert!(!list["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == records[1]));
    app.cleanup().await;
}

#[tokio::test]
async fn manual_identity_bindings_are_admin_only_and_audited() {
    let app = create_app().await;
    let admin = director_token(&app).await;
    let qa = qa_token(&app).await;
    let path = format!("/api/v1/admin/actors/{QA_ACTOR_ID}/external-identities");
    let identity =
        json!({"provider":"FEISHU","external_subject":"manual-subject","external_email":QA_EMAIL});
    let (status, _) = send(
        &app,
        Req::post(&path)
            .token(&qa)
            .idem(&idem_key())
            .body(identity.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = send(
        &app,
        Req::post(&path)
            .token(&admin)
            .idem(&idem_key())
            .body(identity),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = send(
        &app,
        Req::new(axum::http::Method::DELETE, &format!("{path}/FEISHU"))
            .token(&admin)
            .idem(&idem_key()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM actor_external_identities WHERE actor_id=$1")
            .bind(QA_ACTOR_ID)
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM audit_records WHERE object_id=$1 AND action IN ('EXTERNAL_IDENTITY_BOUND','EXTERNAL_IDENTITY_UNBOUND') ORDER BY occurred_at")
        .bind(QA_ACTOR_ID).fetch_all(&app.admin_pool).await.unwrap();
    assert_eq!(
        actions,
        vec!["EXTERNAL_IDENTITY_BOUND", "EXTERNAL_IDENTITY_UNBOUND"]
    );
    app.cleanup().await;
}

#[tokio::test]
async fn sso_only_signers_require_fresh_setup_before_real_g3_signatures() {
    let mut app = create_app().await;
    configure_router(&mut app, "sso-signer@example.test");
    let admin = director_token(&app).await;
    configure_provider(&app, &admin, "feishu").await;
    let (status, signer) = send(&app, Req::post("/api/v1/admin/actors").token(&admin).idem(&idem_key())
        .body(json!({"display_name":"SSO signer","email":"sso-signer@example.test","max_gate":"G3","roles":["QUALITY_DIRECTOR"]}))).await;
    assert_eq!(status, StatusCode::CREATED, "{signer}");
    let signer_id = uuid::Uuid::parse_str(signer["id"].as_str().unwrap()).unwrap();
    let (target, _) = sso_callback(&app, "feishu").await;
    let url = url::Url::parse(&target).unwrap();
    let query = url.fragment().unwrap().split_once('?').unwrap().1;
    let ticket = url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == "ticket")
        .unwrap()
        .1
        .to_string();
    let (status, session) = send(
        &app,
        Req::post("/api/v1/auth/sso/exchange").body(json!({"ticket":ticket})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let token = session["token"].as_str().unwrap();
    let (_, record) = send(
        &app,
        Req::post("/api/v1/objects/ChangeControl/records")
            .token(token)
            .idem(&idem_key())
            .body(json!({"title":"Synthetic approval","change_type":"PROCESS"})),
    )
    .await;
    let path = format!(
        "/api/v1/objects/ChangeControl/records/{}/esign",
        record["id"].as_str().unwrap()
    );
    let signature = json!({"password":"IndependentSign123!","signing_meaning":"APPROVAL"});
    let (status, error) = send(
        &app,
        Req::post(&path)
            .token(token)
            .idem(&idem_key())
            .body(signature.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::PRECONDITION_REQUIRED, "{error}");
    assert_eq!(error["code"], "SIGNING_PASSWORD_NOT_SET");
    sqlx::query("UPDATE sessions SET issued_at=now()-interval '16 minutes' WHERE actor_id=$1")
        .bind(signer_id)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let setup = json!({"new_signing_password":"IndependentSign123!"});
    let (status, error) = send(
        &app,
        Req::put("/api/v1/auth/signing-password")
            .token(token)
            .idem(&idem_key())
            .body(setup.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{error}");
    assert_eq!(error["code"], "RECENT_AUTH_REQUIRED");
    sqlx::query("UPDATE sessions SET issued_at=now() WHERE actor_id=$1")
        .bind(signer_id)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let (status, body) = send(
        &app,
        Req::put("/api/v1/auth/signing-password")
            .token(token)
            .idem(&idem_key())
            .body(setup),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(
        &app,
        Req::post(&path)
            .token(token)
            .idem(&idem_key())
            .body(signature),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    app.cleanup().await;
}

#[tokio::test]
async fn bootstrap_branding_single_tenant_login_and_server_logout() {
    let mut app = create_app().await;
    sqlx::query("UPDATE auth_credentials SET signing_password_hash=NULL WHERE actor_id=$1")
        .bind(DIRECTOR_ACTOR_ID)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let (_, bootstrap) = send(&app, Req::get("/api/v1/platform/bootstrap")).await;
    assert_eq!(bootstrap["single_tenant"], false);
    configure_router(&mut app, QA_EMAIL);
    let (status, login) = send(
        &app,
        Req::post("/api/v1/auth/login")
            .body(json!({"email":DIRECTOR_EMAIL,"password":DIRECTOR_PASSWORD})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let token = login["token"].as_str().unwrap();
    let (status, branding) = send(&app,Req::put("/api/v1/admin/branding").token(token).idem(&idem_key()).body(json!({"display_name":"Synthetic Group","short_name":"SG","subtitle":"Quality evidence","logo_badge":"SG"}))).await;
    assert_eq!(status, StatusCode::OK, "{branding}");
    let (_, bootstrap) = send(&app, Req::get("/api/v1/platform/bootstrap")).await;
    assert_eq!(bootstrap["single_tenant"], true);
    assert_eq!(bootstrap["branding"]["display_name"], "Synthetic Group");
    let (_, me) = send(&app, Req::get("/api/v1/auth/me").token(token)).await;
    assert_eq!(me["is_tenant_admin"], true);
    assert_eq!(me["branding"]["short_name"], "SG");
    assert_eq!(me["has_login_password"], true);
    assert_eq!(me["has_signing_password"], false);
    let (status, body) = send(
        &app,
        Req::post("/api/v1/auth/logout")
            .token(token)
            .idem(&idem_key()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = send(&app, Req::get("/api/v1/auth/me").token(token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    app.cleanup().await;
}

#[tokio::test]
async fn all_providers_auto_bind_preprovisioned_accounts_and_reject_replays() {
    let mut app = create_app().await;
    configure_router(&mut app, QA_EMAIL);
    let admin = director_token(&app).await;
    for provider in ["dingtalk", "feishu", "wecom"] {
        configure_provider(&app, &admin, provider).await;
        let (target, callback) = sso_callback(&app, provider).await;
        assert!(target.contains("ticket="), "{target}");
        assert!(location(&app, &callback)
            .await
            .contains("SSO_STATE_INVALID"));
        let fragment = url::Url::parse(&target)
            .unwrap()
            .fragment()
            .unwrap()
            .to_string();
        let ticket = url::form_urlencoded::parse(fragment.split_once('?').unwrap().1.as_bytes())
            .find(|(k, _)| k == "ticket")
            .unwrap()
            .1
            .to_string();
        let (status, body) = send(
            &app,
            Req::post("/api/v1/auth/sso/exchange").body(json!({"ticket":ticket})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["actor"]["id"], QA_ACTOR_ID.to_string());
        assert_eq!(body["auth_method"], "SSO");
        let (status, _) = send(
            &app,
            Req::post("/api/v1/auth/sso/exchange").body(json!({"ticket":ticket})),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    let bindings: i64 = sqlx::query_scalar("SELECT count(*) FROM actor_external_identities WHERE actor_id=$1 AND bound_by='AUTO_EMAIL'").bind(QA_ACTOR_ID).fetch_one(&app.admin_pool).await.unwrap();
    assert_eq!(bindings, 3);
    let (_, body) = send(&app, Req::get("/api/v1/admin/sso/providers").token(&admin)).await;
    assert!(!body.to_string().contains("mock-test-secret"));
    let (enc,nonce): (Vec<u8>,Vec<u8>) = sqlx::query_as("SELECT client_secret_enc,client_secret_nonce FROM sso_providers WHERE tenant_id=$1 AND provider='FEISHU'").bind(TENANT_A).fetch_one(&app.admin_pool).await.unwrap();
    assert_ne!(enc, b"mock-test-secret");
    assert_eq!(
        SecretCipher::from_raw_key([7; 32])
            .decrypt(&sso_secret_aad(TENANT_A, "FEISHU"), &enc, &nonce)
            .unwrap(),
        b"mock-test-secret"
    );
    app.cleanup().await;
}

#[tokio::test]
async fn unknown_sso_users_are_denied_and_audited_without_registration() {
    let mut app = create_app().await;
    configure_router(&mut app, "unprovisioned@example.test");
    let admin = director_token(&app).await;
    for provider in ["dingtalk", "feishu", "wecom"] {
        configure_provider(&app, &admin, provider).await;
        let (target, _) = sso_callback(&app, provider).await;
        assert!(target.contains("SSO_ACCOUNT_NOT_PROVISIONED"), "{target}");
    }
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM actors WHERE email='unprovisioned@example.test'")
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_records WHERE action='SSO_LOGIN_DENIED'")
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert_eq!(count, 3);
    app.cleanup().await;
}

#[tokio::test]
async fn personal_emails_cannot_auto_bind_but_manual_identities_can_sign_in() {
    let mut app = create_app().await;
    configure_router_with_profile(&mut app, QA_EMAIL, false);
    let admin = director_token(&app).await;
    for provider in ["feishu", "wecom"] {
        configure_provider(&app, &admin, provider).await;
        let (target, _) = sso_callback(&app, provider).await;
        assert!(target.contains("SSO_ACCOUNT_NOT_PROVISIONED"), "{target}");
        let (status, body) = send(
            &app,
            Req::post(&format!(
                "/api/v1/admin/actors/{QA_ACTOR_ID}/external-identities"
            ))
            .token(&admin)
            .idem(&idem_key())
            .body(json!({"provider":provider.to_uppercase(),"external_subject":"mock-subject"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let (target, _) = sso_callback(&app, provider).await;
        assert!(target.contains("ticket="), "{target}");
    }
    let automatic: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM actor_external_identities WHERE bound_by='AUTO_EMAIL'",
    )
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(automatic, 0);
    let denied: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_records WHERE action='SSO_LOGIN_DENIED'")
            .fetch_one(&app.admin_pool)
            .await
            .unwrap();
    assert_eq!(denied, 2);
    app.cleanup().await;
}

#[tokio::test]
async fn local_signers_cannot_use_login_password_before_independent_setup() {
    let app = create_app().await;
    let admin = director_token(&app).await;
    let (status, actor) = send(&app, Req::post("/api/v1/admin/actors").token(&admin).idem(&idem_key())
        .body(json!({"display_name":"Local signer","email":"local-signer@example.test","password":"LocalLogin123!","max_gate":"G3","roles":["QUALITY_DIRECTOR"]}))).await;
    assert_eq!(status, StatusCode::CREATED, "{actor}");
    let actor_id = uuid::Uuid::parse_str(actor["id"].as_str().unwrap()).unwrap();
    let error = qms_api::auth::verify_actor_password(
        &app_state(&app),
        TENANT_A,
        actor_id,
        "LocalLogin123!",
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "SIGNING_PASSWORD_NOT_SET");
    let (_, session) = send(&app, Req::post("/api/v1/auth/login").body(json!({"company_name":COMPANY_A,"email":"local-signer@example.test","password":"LocalLogin123!"}))).await;
    let (_, me) = send(
        &app,
        Req::get("/api/v1/auth/me").token(session["token"].as_str().unwrap()),
    )
    .await;
    assert_eq!(me["has_login_password"], true);
    assert_eq!(me["has_signing_password"], false);
    app.cleanup().await;
}

#[tokio::test]
async fn signing_password_is_independent_and_requires_current_credential_to_rotate() {
    let app = create_app().await;
    let token = director_token(&app).await;
    let (status, body) = send(
        &app,
        Req::put("/api/v1/auth/signing-password")
            .token(&token)
            .idem(&idem_key())
            .body(
                json!({"new_signing_password":"SignOnly123!","current_signing_password":DIRECTOR_PASSWORD}),
            ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(qms_api::auth::verify_actor_password(
        &app_state(&app),
        TENANT_A,
        DIRECTOR_ACTOR_ID,
        "SignOnly123!"
    )
    .await
    .is_ok());
    assert!(qms_api::auth::verify_actor_password(
        &app_state(&app),
        TENANT_A,
        DIRECTOR_ACTOR_ID,
        DIRECTOR_PASSWORD
    )
    .await
    .is_err());
    let (status, _) = send(
        &app,
        Req::put("/api/v1/auth/signing-password")
            .token(&token)
            .idem(&idem_key())
            .body(json!({"new_signing_password":"NewSignOnly123!"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status,_) = send(&app,Req::put("/api/v1/auth/signing-password").token(&token).idem(&idem_key()).body(json!({"new_signing_password":"NewSignOnly123!","current_signing_password":"SignOnly123!"}))).await;
    assert_eq!(status, StatusCode::OK);
    app.cleanup().await;
}

fn app_state(app: &TestApp) -> AppState {
    AppState::new(
        AppConfig::from_env_for_tests(&app.app_url),
        app.app_pool.clone(),
    )
}

#[tokio::test]
async fn factory_master_is_admin_only_and_visible_scope_is_live() {
    let app = create_app().await;
    let admin = director_token(&app).await;
    let qa = qa_token(&app).await;
    for code in ["PLANT-A", "PLANT-B"] {
        let (status, body) = send(
            &app,
            Req::post("/api/v1/admin/sites")
                .token(&admin)
                .idem(&idem_key())
                .body(json!({"code":code,"name":code})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let (status, _) = send(
        &app,
        Req::post("/api/v1/admin/sites")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"code":"DENIED","name":"Denied"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        &app,
        Req::post("/api/v1/admin/sites")
            .token(&admin)
            .idem(&idem_key())
            .body(json!({"code":"A,B","name":"Invalid"})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    sqlx::query("UPDATE actors SET site_scope=ARRAY['PLANT-A'] WHERE id=$1")
        .bind(QA_ACTOR_ID)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let (_, body) = send(&app, Req::get("/api/v1/sites").token(&qa)).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(body["items"][0]["code"], "PLANT-A");
    let (_, body) = send(&app, Req::get("/api/v1/sites").token(&admin)).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 2);
    app.cleanup().await;
}
