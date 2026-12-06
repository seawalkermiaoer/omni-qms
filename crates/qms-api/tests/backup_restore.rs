//! Final plan section 9, gate 4: security and continuity.
//!
//! A backup has to restore into an isolated environment with the evidence
//! intact: the audit chain still verifies, a superseded source version is
//! still readable, attachment bytes still match their recorded digests, tenant
//! isolation still holds and the tenant can still carry its data and its
//! evidence out. A restore may never overwrite a database that already holds
//! records, and a bundle whose contents no longer match its manifest is
//! refused before anything is created.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::*;
use serde_json::{json, Value};
use uuid::Uuid;

fn pg_bin() -> PathBuf {
    std::env::var("QMS_PG_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.tools/postgres/pgsql/bin")
        })
}

fn admin_cli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_qms-admin"));
    command.env("QMS_PG_BIN", pg_bin());
    command
}

fn run(command: &mut Command) -> Output {
    command.output().expect("run qms-admin")
}

fn describe(output: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn backup_dir(database: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("qms-backup-{database}"));
    let _ = std::fs::remove_dir_all(&path);
    path
}

fn backup(app: &TestApp, directory: &Path) {
    let source_admin_url = replace_database(&admin_url(), &app.database);
    let output = run(admin_cli().args([
        "backup",
        "--database-url",
        &source_admin_url,
        "--output",
        directory.to_str().expect("backup path"),
        "--object-store-root",
        app.object_store_root.to_str().expect("object store path"),
    ]));
    assert!(
        output.status.success(),
        "backup must succeed: {}",
        describe(&output)
    );
}

async fn upload_evidence(app: &TestApp, token: &str, object_id: &str, bytes: &[u8]) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/attachments")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "object_type": "SOURCE_RECORD",
                "object_id": object_id,
                "kind": "IMAGE",
                "file_name": "disposal-photo.png",
                "content_type": "image/png",
                "content_base64": STANDARD.encode(bytes),
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created
}

#[tokio::test]
async fn a_backup_restores_into_an_isolated_database_with_the_evidence_intact() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let created = create_source_record(
        &app,
        "SRC-BAK-1",
        json!({
            "record_category": "LIMS_RESULT",
            "product_ref": "PROD-BAK-1",
            "result": "FAIL",
        }),
    )
    .await;
    let record_id = created["id"].as_str().expect("record id").to_string();

    // A correction appends version 2; version 1 must survive the restore.
    let (status, correction) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/corrections"))
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": "2026-12-02T08:00:00Z",
                "unit": "cfu_per_25g",
                "sync_run_id": "SYNC-TEST-002",
                "reason": "the laboratory re-issued the result",
                "payload": {
                    "record_category": "LIMS_RESULT",
                    "product_ref": "PROD-BAK-1",
                    "result": "PASS",
                },
                "impact_assessment": {
                    "summary": "no signed decision depends on version 1 yet",
                    "affected_objects": [],
                    "requires_re_review": false,
                    "requires_resign": false,
                },
                "dry_run": false,
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{correction}");

    let bytes = b"\x89PNG\r\n\x1a\nrecall disposal photo".to_vec();
    let attachment = upload_evidence(&app, &qa, &record_id, &bytes).await;
    let attachment_id = attachment["id"]
        .as_str()
        .expect("attachment id")
        .to_string();

    let (status, before) = send(&app, Req::get("/api/v1/audit/verify").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(before["valid"], json!(true), "{before}");

    let (status, source_chain) = send(&app, Req::get("/api/v1/audit?limit=5000").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{source_chain}");
    let source_entries = source_chain["items"].as_array().expect("items").clone();
    assert!(!source_entries.is_empty(), "{source_chain}");

    let directory = backup_dir(&app.database);
    backup(&app, &directory);

    let restored_database = format!("qms_restored_{}", Uuid::new_v4().simple());
    let restored_objects = std::env::temp_dir().join(format!("qms-objects-{restored_database}"));
    let output = run(admin_cli().args([
        "restore",
        "--database-url",
        &admin_url(),
        "--create-database",
        &restored_database,
        "--backup",
        directory.to_str().expect("backup path"),
        "--object-store-root",
        restored_objects.to_str().expect("object store path"),
    ]));
    assert!(
        output.status.success(),
        "restore into an isolated database must succeed: {}",
        describe(&output)
    );

    let restored = app_for_database(&restored_database, restored_objects).await;
    let restored_qa = qa_token(&restored).await;

    // The audit chain of the restored tenant still verifies, entry for entry.
    let (status, after) = send(
        &restored,
        Req::get("/api/v1/audit/verify").token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after["valid"], json!(true), "{after}");
    assert!(
        after["checked"].as_i64().expect("checked") >= before["checked"].as_i64().expect("checked"),
        "the restored chain must hold every recorded entry: {after}"
    );

    let (status, restored_chain) = send(
        &restored,
        Req::get("/api/v1/audit?limit=5000").token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{restored_chain}");
    let restored_entries = restored_chain["items"].as_array().expect("items");
    for entry in &source_entries {
        let carried = restored_entries
            .iter()
            .find(|candidate| candidate["id"] == entry["id"])
            .unwrap_or_else(|| panic!("audit entry {} must survive the restore", entry["id"]));
        assert_eq!(
            carried["record_hash"], entry["record_hash"],
            "a restored audit entry must keep its recorded hash: {carried}"
        );
        assert_eq!(carried["seq"], entry["seq"], "{carried}");
        assert_eq!(carried["prev_hash"], entry["prev_hash"], "{carried}");
    }

    // The superseded version is still readable next to the correction.
    let (status, detail) = send(
        &restored,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let versions = detail["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 2, "{detail}");
    let first = versions
        .iter()
        .find(|version| version["version"] == json!(1))
        .expect("version 1 must still be readable");
    assert_eq!(first["payload"]["result"], json!("FAIL"), "{first}");
    let second = versions
        .iter()
        .find(|version| version["version"] == json!(2))
        .expect("version 2");
    assert_eq!(second["payload"]["result"], json!("PASS"), "{second}");

    // The restored attachment bytes still match the recorded digest.
    let (status, content) = send(
        &restored,
        Req::get(&format!("/api/v1/attachments/{attachment_id}/content")).token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{content}");
    assert_eq!(content["verified"], json!(true), "{content}");
    assert_eq!(content["content_base64"], STANDARD.encode(&bytes));
    assert_eq!(content["content_hash"], attachment["content_hash"]);

    // Tenant isolation survives the restore.
    let other = tenant_b_token(&restored).await;
    let (status, hidden) = send(
        &restored,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{hidden}");

    // Data and evidence can still be carried out of the restored environment.
    let (status, export) = send(
        &restored,
        Req::get("/api/v1/exports?object_type=ATTACHMENT").token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{export}");
    let items = export["items"].as_array().expect("items");
    let carried = items
        .iter()
        .find(|item| item["id"] == attachment["id"])
        .expect("the export must carry the restored evidence");
    assert_eq!(carried["content_base64"], STANDARD.encode(&bytes));
    assert_eq!(carried["verified"], json!(true), "{carried}");

    let (status, records) = send(
        &restored,
        Req::get("/api/v1/exports?object_type=SOURCE_RECORD").token(&restored_qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{records}");
    assert!(records["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["id"] == record_id));

    restored.cleanup().await;
    app.cleanup().await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_restore_never_overwrites_a_database_that_already_holds_records() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let created = create_source_record(
        &app,
        "SRC-BAK-2",
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-BAK-2"}),
    )
    .await;
    let record_id = created["id"].as_str().expect("record id").to_string();

    let directory = backup_dir(&app.database);
    backup(&app, &directory);

    let source_admin_url = replace_database(&admin_url(), &app.database);
    let output = run(admin_cli().args([
        "restore",
        "--database-url",
        &source_admin_url,
        "--backup",
        directory.to_str().expect("backup path"),
        "--object-store-root",
        app.object_store_root.to_str().expect("object store path"),
    ]));
    assert!(
        !output.status.success(),
        "restoring into a populated database must be refused: {}",
        describe(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("already contains"),
        "the refusal must name the reason: {stderr}"
    );

    // The live database is untouched.
    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let (status, verify) = send(&app, Req::get("/api/v1/audit/verify").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{verify}");
    assert_eq!(verify["valid"], json!(true), "{verify}");

    app.cleanup().await;
    let _ = std::fs::remove_dir_all(&directory);
}

#[tokio::test]
async fn a_restore_refuses_a_bundle_that_no_longer_matches_its_manifest() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let created = create_source_record(
        &app,
        "SRC-BAK-3",
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-BAK-3"}),
    )
    .await;
    let record_id = created["id"].as_str().expect("record id").to_string();
    let bytes = b"\x89PNG\r\n\x1a\ntamper probe".to_vec();
    let attachment = upload_evidence(&app, &qa, &record_id, &bytes).await;

    let directory = backup_dir(&app.database);
    backup(&app, &directory);

    let dump = directory.join("database.sql");
    let original = std::fs::read(&dump).expect("read dump");
    let mut tampered = original.clone();
    tampered.extend_from_slice(b"\n-- appended after the backup was taken\n");
    std::fs::write(&dump, &tampered).expect("write tampered dump");

    let restored_database = format!("qms_restored_{}", Uuid::new_v4().simple());
    let restored_objects = std::env::temp_dir().join(format!("qms-objects-{restored_database}"));
    let output = run(admin_cli().args([
        "restore",
        "--database-url",
        &admin_url(),
        "--create-database",
        &restored_database,
        "--backup",
        directory.to_str().expect("backup path"),
        "--object-store-root",
        restored_objects.to_str().expect("object store path"),
    ]));
    assert!(
        !output.status.success(),
        "a tampered dump must be refused: {}",
        describe(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("digest"),
        "the refusal must name the digest mismatch: {stderr}"
    );

    // A refused restore leaves no database behind.
    let admin = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&admin_url())
        .await
        .expect("connect admin");
    let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM pg_database WHERE datname = $1")
        .bind(&restored_database)
        .fetch_optional(&admin)
        .await
        .expect("lookup database");
    assert!(
        exists.is_none(),
        "a refused restore must not create a database"
    );
    admin.close().await;

    // The same bundle with an intact dump but a missing evidence object is
    // refused as well.
    std::fs::write(&dump, &original).expect("restore dump");
    let object = directory
        .join("objects")
        .join(TENANT_A.to_string())
        .join(attachment["content_hash"].as_str().expect("content hash"));
    std::fs::remove_file(&object).expect("remove evidence object");

    let output = run(admin_cli().args([
        "restore",
        "--database-url",
        &admin_url(),
        "--create-database",
        &restored_database,
        "--backup",
        directory.to_str().expect("backup path"),
        "--object-store-root",
        restored_objects.to_str().expect("object store path"),
    ]));
    assert!(
        !output.status.success(),
        "a bundle with missing evidence must be refused: {}",
        describe(&output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("missing"),
        "the refusal must name the missing evidence: {stderr}"
    );

    app.cleanup().await;
    let _ = std::fs::remove_dir_all(&directory);
}
