//! Final plan sections 3.2 and 7.2 against real PostgreSQL: unified lot
//! semantics and batch genealogy.
//!
//! A lot is identified by plant, owning source system and the primary key that
//! system uses for the lot. A finished lot traces back to every input and an
//! input traces forward to every affected finished lot. Colliding batch
//! numbers, material versions, split and mix quantities, unit conversion,
//! missing sources, expired raw materials and zone-less timestamps are all
//! reported, and a trace with any blocker may never be presented as
//! "everything is safe".

mod common;

use common::*;
use serde_json::{json, Value};

fn lot_body(
    site: &str,
    system: &str,
    lot_key: &str,
    lot_ref: &str,
    kind: &str,
    material: &str,
    version: &str,
    supplier: Option<&str>,
    expiry: Option<&str>,
) -> Value {
    json!({
        "site_id": site,
        "source_system": system,
        "lot_key": lot_key,
        "lot_ref": lot_ref,
        "lot_kind": kind,
        "material_ref": material,
        "material_version": version,
        "supplier_lot_ref": supplier,
        "expiry_at": expiry,
        "dry_run": false
    })
}

fn edge_body(
    from: (&str, &str, &str),
    to: (&str, &str, &str),
    kind: &str,
    quantity: f64,
    unit: &str,
    occurred_at: &str,
) -> Value {
    json!({
        "from_site_id": from.0,
        "from_source_system": from.1,
        "from_lot_key": from.2,
        "to_site_id": to.0,
        "to_source_system": to.1,
        "to_lot_key": to.2,
        "edge_kind": kind,
        "quantity": quantity,
        "unit": unit,
        "occurred_at": occurred_at,
        "source_system": "MES",
        "dry_run": false
    })
}

async fn post_lot(app: &TestApp, token: &str, body: Value) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/genealogy/lots")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn post_edge(app: &TestApp, token: &str, body: Value) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/genealogy/edges")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn trace(
    app: &TestApp,
    token: &str,
    direction: &str,
    site: &str,
    system: &str,
    lot_key: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::get(&format!(
            "/api/v1/genealogy/{direction}?site_id={site}&source_system={system}&lot_key={lot_key}"
        ))
        .token(token),
    )
    .await
}

fn blocker_codes(body: &Value) -> Vec<String> {
    body["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn reached(body: &Value) -> Vec<String> {
    body["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .map(|node| node["lot_key"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// RAW-1 and RAW-2 are charged into INTER-1, which is charged into FIN-1.
async fn seed_chain(app: &TestApp) {
    for (lot_key, lot_ref, kind, material, version, supplier, expiry) in [
        (
            "RAW-1",
            "RAW-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-LOT-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        (
            "RAW-2",
            "RAW-2",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-LOT-2"),
            Some("2027-01-01T00:00:00Z"),
        ),
        (
            "INTER-1",
            "INTER-1",
            "INTERMEDIATE",
            "BLEND",
            "V1",
            None,
            None,
        ),
        ("FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None),
    ] {
        let (status, body) = post_lot(
            app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A", "MES", lot_key, lot_ref, kind, material, version, supplier, expiry,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    for (from_key, to_key, quantity, unit, at) in [
        ("RAW-1", "INTER-1", 2.0, "kg", "2026-11-01T08:00:00Z"),
        ("RAW-2", "INTER-1", 500.0, "g", "2026-11-01T08:05:00Z"),
        ("INTER-1", "FIN-1", 2.5, "kg", "2026-11-02T08:00:00Z"),
    ] {
        let (status, body) = post_edge(
            app,
            SOURCE_TOKEN,
            edge_body(
                ("SITE-A", "MES", from_key),
                ("SITE-A", "MES", to_key),
                "CONSUMPTION",
                quantity,
                unit,
                at,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }
}

#[tokio::test]
async fn a_finished_lot_traces_back_and_an_input_traces_forward() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    seed_chain(&app).await;

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(true), "{back}");
    assert_eq!(back["coverage"], "COMPLETE");
    // A trace only establishes coverage; it never establishes safety.
    assert_eq!(back["all_safe_claim_permitted"], json!(false));
    for lot_key in ["FIN-1", "INTER-1", "RAW-1", "RAW-2"] {
        assert!(
            reached(&back).contains(&lot_key.to_string()),
            "{lot_key}: {back}"
        );
    }

    let inter = back["inputs"]
        .as_array()
        .expect("inputs")
        .iter()
        .find(|item| item["node"]["lot_key"] == "INTER-1")
        .expect("the intermediate lot must carry its normalized inputs");
    assert_eq!(inter["base_unit"], "g");
    assert_eq!(inter["quantity"], json!(2500.0));

    let out = back["outputs"]
        .as_array()
        .expect("outputs")
        .iter()
        .find(|item| item["node"]["lot_key"] == "INTER-1")
        .expect("the intermediate lot must carry its normalized outputs");
    assert_eq!(out["quantity"], json!(2500.0));

    let (status, forward) = trace(&app, &qa, "trace-forward", "SITE-A", "MES", "RAW-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{forward}");
    assert_eq!(forward["complete"], json!(true), "{forward}");
    assert!(reached(&forward).contains(&"FIN-1".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn a_missing_source_edge_never_concludes_that_everything_is_safe() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    for (lot_key, kind) in [("INTER-1", "INTERMEDIATE"), ("FIN-1", "FINISHED")] {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A", "MES", lot_key, lot_key, kind, "BLEND", "V1", None, None,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }
    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "INTER-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(false));
    assert_eq!(back["coverage"], "INCOMPLETE");
    assert_eq!(back["all_safe_claim_permitted"], json!(false));
    assert_eq!(blocker_codes(&back), vec!["GENEALOGY_SOURCE_MISSING"]);

    app.cleanup().await;
}

#[tokio::test]
async fn an_expired_raw_material_is_reported() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "RAW-1",
            "RAW-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-LOT-1"),
            Some("2026-10-01T00:00:00Z"),
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A", "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(blocker_codes(&back), vec!["GENEALOGY_EXPIRED_INPUT"]);

    app.cleanup().await;
}

#[tokio::test]
async fn the_same_lot_number_at_two_plants_never_leaks() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    for (site, supplier) in [("SITE-A", "SUP-A"), ("SITE-B", "SUP-B")] {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                site,
                "MES",
                "RAW-1",
                "RAW-1",
                "RAW",
                "MILK-POWDER",
                "V1",
                Some(supplier),
                Some("2027-01-01T00:00:00Z"),
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                site, "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
        let (status, body) = post_edge(
            &app,
            SOURCE_TOKEN,
            edge_body(
                (site, "MES", "RAW-1"),
                (site, "MES", "FIN-1"),
                "CONSUMPTION",
                1.0,
                "kg",
                "2026-11-02T08:00:00Z",
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(true), "{back}");
    for node in back["nodes"].as_array().expect("nodes") {
        assert_eq!(node["site_id"], "SITE-A", "plant B must never leak: {back}");
    }
    // Both batch numbers of this trace exist at two plants, so a report keyed
    // by batch number alone could never merge them silently.
    assert_eq!(back["ambiguous_lot_refs"], json!(["FIN-1", "RAW-1"]));

    app.cleanup().await;
}

#[tokio::test]
async fn the_same_lot_number_in_two_source_systems_stays_two_lots() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    for (system, lot_key, supplier) in
        [("MES", "LOT-KEY-1", "SUP-A"), ("WMS", "LOT-KEY-9", "SUP-B")]
    {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A",
                system,
                lot_key,
                "LOT-1",
                "RAW",
                "MILK-POWDER",
                "V1",
                Some(supplier),
                Some("2027-01-01T00:00:00Z"),
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A", system, "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
        let (status, body) = post_edge(
            &app,
            SOURCE_TOKEN,
            edge_body(
                ("SITE-A", system, lot_key),
                ("SITE-A", system, "FIN-1"),
                "CONSUMPTION",
                1.0,
                "kg",
                "2026-11-02T08:00:00Z",
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(true), "{back}");
    for node in back["nodes"].as_array().expect("nodes") {
        assert_eq!(
            node["source_system"], "MES",
            "the WMS lot must never leak: {back}"
        );
    }
    assert_eq!(back["ambiguous_lot_refs"], json!(["FIN-1", "LOT-1"]));

    // The same batch number under another primary key in the same source
    // system is still a different lot.
    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "LOT-KEY-2",
            "LOT-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-C"),
            None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_lot_must_declare_its_material_and_version() {
    let app = create_app().await;

    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        json!({
            "site_id": "SITE-A",
            "source_system": "MES",
            "lot_key": "RAW-1",
            "lot_ref": "RAW-1",
            "lot_kind": "RAW",
            "supplier_lot_ref": "SUP-1",
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "VALIDATION_FAILED");
    assert_error_shape(&body);

    app.cleanup().await;
}

#[tokio::test]
async fn a_timestamp_without_a_zone_is_refused() {
    let app = create_app().await;

    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "RAW-1",
            "RAW-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-1"),
            None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A", "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00",
        ),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "GENEALOGY_TIMEZONE_REQUIRED");
    assert_error_shape(&body);

    // The same instant with an explicit offset is accepted and normalized.
    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00+08:00",
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["occurred_at"], json!("2026-11-02T00:00:00Z"));

    app.cleanup().await;
}

#[tokio::test]
async fn a_split_must_conserve_what_was_charged_in() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "RAW-1",
            "RAW-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    for (lot_key, kind) in [
        ("INTER-1", "INTERMEDIATE"),
        ("FIN-1", "FINISHED"),
        ("FIN-2", "FINISHED"),
    ] {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A", "MES", lot_key, lot_key, kind, "BLEND", "V1", None, None,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    for (from_key, to_key, kind, quantity, unit, at) in [
        (
            "RAW-1",
            "INTER-1",
            "CONSUMPTION",
            2.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        (
            "INTER-1",
            "FIN-1",
            "SPLIT",
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        (
            "INTER-1",
            "FIN-2",
            "SPLIT",
            1.0,
            "kg",
            "2026-11-02T08:05:00Z",
        ),
    ] {
        let (status, body) = post_edge(
            &app,
            SOURCE_TOKEN,
            edge_body(
                ("SITE-A", "MES", from_key),
                ("SITE-A", "MES", to_key),
                kind,
                quantity,
                unit,
                at,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(true), "{back}");
    let split = back["outputs"]
        .as_array()
        .expect("outputs")
        .iter()
        .find(|item| item["node"]["lot_key"] == "INTER-1")
        .expect("a split lot must report what it gave out");
    assert_eq!(split["quantity"], json!(2000.0));
    assert_eq!(split["edge_count"], json!(2));

    // Charging out more than was charged in is refused by the trace.
    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "INTER-1"),
            ("SITE-A", "MES", "FIN-2"),
            "SPLIT",
            1.0,
            "kg",
            "2026-11-02T09:00:00Z",
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(false), "{back}");
    assert!(blocker_codes(&back).contains(&"GENEALOGY_QUANTITY_NOT_CONSERVED".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn one_lot_may_never_merge_two_versions_of_the_same_material() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    for (lot_key, version, supplier) in [("RAW-1", "V1", "SUP-1"), ("RAW-2", "V2", "SUP-2")] {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A",
                "MES",
                lot_key,
                lot_key,
                "RAW",
                "MILK-POWDER",
                version,
                Some(supplier),
                None,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }
    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "INTER-1",
            "INTER-1",
            "INTERMEDIATE",
            "MILK-POWDER",
            "V1",
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    for (from_key, at) in [
        ("RAW-1", "2026-11-01T08:00:00Z"),
        ("RAW-2", "2026-11-01T08:05:00Z"),
    ] {
        let (status, body) = post_edge(
            &app,
            SOURCE_TOKEN,
            edge_body(
                ("SITE-A", "MES", from_key),
                ("SITE-A", "MES", "INTER-1"),
                "MIX",
                1.0,
                "kg",
                at,
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "INTER-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(back["complete"], json!(false), "{back}");
    assert!(blocker_codes(&back).contains(&"GENEALOGY_MATERIAL_VERSION_MISMATCH".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn incompatible_units_fail_closed() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    for (lot_key, kind) in [("RAW-1", "RAW"), ("RAW-2", "RAW"), ("FIN-1", "FINISHED")] {
        let (status, body) = post_lot(
            &app,
            SOURCE_TOKEN,
            lot_body(
                "SITE-A",
                "MES",
                lot_key,
                lot_key,
                kind,
                "MILK-POWDER",
                "V1",
                Some("SUP-1"),
                Some("2027-01-01T00:00:00Z"),
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }
    for (from_key, unit) in [("RAW-1", "kg"), ("RAW-2", "L")] {
        let (status, body) = post_edge(
            &app,
            SOURCE_TOKEN,
            edge_body(
                ("SITE-A", "MES", from_key),
                ("SITE-A", "MES", "FIN-1"),
                "CONSUMPTION",
                1.0,
                unit,
                "2026-11-02T08:00:00Z",
            ),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    let (status, back) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{back}");
    assert_eq!(blocker_codes(&back), vec!["GENEALOGY_UNIT_INCOMPATIBLE"]);

    // An unknown unit is refused at write time rather than silently stored.
    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "bucket",
            "2026-11-03T08:00:00Z",
        ),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "GENEALOGY_UNIT_UNKNOWN");

    app.cleanup().await;
}

#[tokio::test]
async fn an_unregistered_lot_can_never_be_charged() {
    let app = create_app().await;

    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A", "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, body) = post_edge(
        &app,
        SOURCE_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-404"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "GENEALOGY_LOT_NOT_REGISTERED");
    assert_error_shape(&body);

    // A lot is registered once per plant, source system and lot key.
    let (status, body) = post_lot(
        &app,
        SOURCE_TOKEN,
        lot_body(
            "SITE-A", "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "GENEALOGY_LOT_EXISTS");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_may_never_record_genealogy() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = post_lot(
        &app,
        AGENT_TOKEN,
        lot_body(
            "SITE-A",
            "MES",
            "RAW-1",
            "RAW-1",
            "RAW",
            "MILK-POWDER",
            "V1",
            Some("SUP-1"),
            None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");
    assert_error_shape(&body);

    let (status, body) = post_edge(
        &app,
        AGENT_TOKEN,
        edge_body(
            ("SITE-A", "MES", "RAW-1"),
            ("SITE-A", "MES", "FIN-1"),
            "CONSUMPTION",
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    // The trace itself stays readable for a human.
    let (status, body) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "GENEALOGY_LOT_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn genealogy_is_isolated_between_tenants() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;
    seed_chain(&app).await;

    let (status, body) = trace(&app, &other, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "GENEALOGY_LOT_NOT_FOUND");
    assert_error_shape(&body);

    let (status, body) = post_lot(
        &app,
        &other,
        lot_body(
            "SITE-A", "MES", "FIN-1", "FIN-1", "FINISHED", "BLEND", "V1", None, None,
        ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    // The same lot key in another tenant is a different lot.
    let (status, mine) = trace(&app, &qa, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{mine}");
    assert!(reached(&mine).contains(&"INTER-1".to_string()));

    let (status, theirs) = trace(&app, &other, "trace-back", "SITE-A", "MES", "FIN-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{theirs}");
    assert_eq!(reached(&theirs), vec!["FIN-1".to_string()]);

    app.cleanup().await;
}
