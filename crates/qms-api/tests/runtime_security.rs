mod common;

use common::*;
use qms_api::db::{begin_tenant, validate_runtime_role};
use sqlx::{postgres::PgPoolOptions, Executor, Row};

#[tokio::test]
async fn runtime_guard_accepts_restricted_role_and_rejects_superuser() {
    let app = create_app().await;
    validate_runtime_role(&app.app_pool)
        .await
        .expect("restricted role");
    let error = validate_runtime_role(&app.admin_pool).await.unwrap_err();
    assert_eq!(error.code, "UNSAFE_DATABASE_ROLE");
    app.cleanup().await;
}

#[tokio::test]
async fn runtime_guard_rejects_privileged_session_after_set_role() {
    let app = create_app().await;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|connection, _| {
            Box::pin(async move {
                connection.execute("SET ROLE qms_app").await?;
                Ok(())
            })
        })
        .connect(&replace_database(&admin_url(), &app.database))
        .await
        .unwrap();
    let result = validate_runtime_role(&pool).await;
    pool.close().await;
    app.cleanup().await;
    assert_eq!(result.unwrap_err().code, "UNSAFE_DATABASE_ROLE");
}

#[tokio::test]
async fn runtime_guard_rejects_table_ownership_and_disabled_rls() {
    let app = create_app().await;
    app.admin_pool
        .execute("ALTER TABLE controlled_documents OWNER TO qms_app")
        .await
        .expect("change test table owner");
    assert_eq!(
        validate_runtime_role(&app.app_pool).await.unwrap_err().code,
        "UNSAFE_DATABASE_ROLE"
    );
    app.admin_pool.execute("ALTER TABLE controlled_documents OWNER TO qms; ALTER TABLE controlled_documents NO FORCE ROW LEVEL SECURITY")
        .await.expect("disable test force RLS");
    assert_eq!(
        validate_runtime_role(&app.app_pool).await.unwrap_err().code,
        "UNSAFE_DATABASE_SCHEMA"
    );
    app.cleanup().await;
}

#[tokio::test]
async fn tenant_tables_force_rls_and_platform_registry_is_read_only() {
    let app = create_app().await;
    let rows = sqlx::query("SELECT c.relname, c.relrowsecurity, c.relforcerowsecurity FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'public' AND c.relkind = 'r' AND c.relname NOT IN ('_sqlx_migrations', 'object_contracts')")
        .fetch_all(&app.admin_pool).await.expect("tables");
    for row in rows {
        let name: String = row.get("relname");
        assert!(row.get::<bool, _>("relrowsecurity"), "{name}");
        assert!(row.get::<bool, _>("relforcerowsecurity"), "{name}");
    }
    let mut tx = begin_tenant(&app.app_pool, TENANT_A).await.unwrap();
    let result = sqlx::query(
        "UPDATE object_contracts SET description = 'tampered' WHERE name = 'QualityEvent'",
    )
    .execute(&mut *tx)
    .await;
    assert!(result.is_err());
    tx.rollback().await.unwrap();
    let mut tx = begin_tenant(&app.app_pool, TENANT_A).await.unwrap();
    assert!(
        sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
            .bind(TENANT_A)
            .execute(&mut *tx)
            .await
            .is_err()
    );
    tx.rollback().await.unwrap();
    app.cleanup().await;
}

#[tokio::test]
async fn reused_connection_clears_tenant_context_on_commit_rollback_and_drop() {
    let app = create_app().await;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&app.app_url)
        .await
        .unwrap();
    for ending in 0..3 {
        let mut tx = begin_tenant(&pool, TENANT_A).await.unwrap();
        let own: i64 = sqlx::query_scalar("SELECT count(*) FROM controlled_documents")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert!(own > 0);
        match ending {
            0 => tx.commit().await.unwrap(),
            1 => tx.rollback().await.unwrap(),
            _ => drop(tx),
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM controlled_documents")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0);
        let tenant: Option<String> =
            sqlx::query_scalar("SELECT nullif(current_setting('app.tenant_id', true), '')")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(tenant, None);
        let mut tx = begin_tenant(&pool, TENANT_B).await.unwrap();
        let foreign: i64 =
            sqlx::query_scalar("SELECT count(*) FROM controlled_documents WHERE tenant_id = $1")
                .bind(TENANT_A)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(foreign, 0);
        tx.commit().await.unwrap();
    }
    pool.close().await;
    app.cleanup().await;
}

#[tokio::test]
async fn paused_tenant_cannot_open_business_transaction() {
    let app = create_app().await;
    sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
        .bind(TENANT_A)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let error = match begin_tenant(&app.app_pool, TENANT_A).await {
        Ok(_) => panic!("paused tenant was admitted"),
        Err(error) => error,
    };
    assert_eq!(error.code, "TENANT_INACTIVE");
    app.cleanup().await;
}
