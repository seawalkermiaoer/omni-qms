//! Final plan sections 3.2 and 7.2: unified lot semantics and batch genealogy.
//!
//! A lot is identified by plant, owning source system and the primary key that
//! system uses for the lot. The same batch number at two plants, in two source
//! systems or under two primary keys stays two lots, material versions are
//! explicit, split and mix quantities must conserve what was charged in, units
//! are converted before anything is compared, timestamps must carry a zone,
//! and a trace with any blocker may never be presented as "everything is safe".

use chrono::{DateTime, Utc};
use qms_kernel::genealogy::{
    convert_units, parse_utc, trace_back, trace_forward, Edge, EdgeKind, GenealogyBlocker, Lot,
    LotKind, NodeKey,
};

fn at(text: &str) -> DateTime<Utc> {
    parse_utc(text).expect("a timestamp with an explicit zone")
}

fn key(site: &str, system: &str, lot_key: &str) -> NodeKey {
    NodeKey {
        site_id: site.to_string(),
        source_system: system.to_string(),
        lot_key: lot_key.to_string(),
    }
}

fn lot(
    node: NodeKey,
    lot_ref: &str,
    kind: LotKind,
    material: &str,
    version: &str,
    supplier: Option<&str>,
    expiry: Option<&str>,
) -> Lot {
    Lot {
        key: node,
        lot_ref: lot_ref.to_string(),
        kind,
        material_ref: material.to_string(),
        material_version: version.to_string(),
        supplier_lot_ref: supplier.map(str::to_string),
        expiry_at: expiry.map(at),
    }
}

fn raw(node: NodeKey, lot_ref: &str, supplier: Option<&str>, expiry: Option<&str>) -> Lot {
    lot(
        node,
        lot_ref,
        LotKind::Raw,
        "MILK-POWDER",
        "V1",
        supplier,
        expiry,
    )
}

fn intermediate(node: NodeKey, lot_ref: &str) -> Lot {
    lot(
        node,
        lot_ref,
        LotKind::Intermediate,
        "BLEND",
        "V1",
        None,
        None,
    )
}

fn finished(node: NodeKey, lot_ref: &str) -> Lot {
    lot(node, lot_ref, LotKind::Finished, "BLEND", "V1", None, None)
}

fn edge(
    from: NodeKey,
    to: NodeKey,
    kind: EdgeKind,
    quantity: f64,
    unit: &str,
    occurred_at: &str,
) -> Edge {
    Edge {
        from,
        to,
        kind,
        quantity,
        unit: unit.to_string(),
        occurred_at: at(occurred_at),
    }
}

fn charging(from: NodeKey, to: NodeKey, quantity: f64, unit: &str, occurred_at: &str) -> Edge {
    edge(from, to, EdgeKind::Consumption, quantity, unit, occurred_at)
}

fn codes(blockers: &[GenealogyBlocker]) -> Vec<&'static str> {
    blockers.iter().map(GenealogyBlocker::code).collect()
}

fn reached(result: &qms_kernel::genealogy::TraceResult) -> Vec<String> {
    result
        .nodes
        .iter()
        .map(|node| node.lot_key.clone())
        .collect()
}

/// RAW-1 and RAW-2 are charged into INTER-1, which is charged into FIN-1.
fn chain() -> (Vec<Lot>, Vec<Edge>) {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-LOT-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        raw(
            key("SITE-A", "MES", "RAW-2"),
            "RAW-2",
            Some("SUP-LOT-2"),
            Some("2027-01-01T00:00:00Z"),
        ),
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "INTER-1"),
            2.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        charging(
            key("SITE-A", "MES", "RAW-2"),
            key("SITE-A", "MES", "INTER-1"),
            500.0,
            "g",
            "2026-11-01T08:05:00Z",
        ),
        charging(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-1"),
            2.5,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    ];
    (lots, edges)
}

#[test]
fn a_finished_lot_traces_back_to_every_input() {
    let (lots, edges) = chain();
    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));

    assert!(result.complete, "{:?}", result.blockers);
    assert!(result.blockers.is_empty());
    for lot_key in ["FIN-1", "INTER-1", "RAW-1", "RAW-2"] {
        assert!(
            reached(&result).contains(&lot_key.to_string()),
            "{lot_key} must be reached"
        );
    }
    assert_eq!(result.edges.len(), 3);
}

#[test]
fn an_input_traces_forward_to_every_affected_finished_lot() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-LOT-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
        finished(key("SITE-A", "MES", "FIN-2"), "FIN-2"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "INTER-1"),
            2.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        charging(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-1"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        charging(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-2"),
            1.0,
            "kg",
            "2026-11-02T09:00:00Z",
        ),
    ];

    let result = trace_forward(&lots, &edges, &key("SITE-A", "MES", "RAW-1"));
    assert!(result.complete, "{:?}", result.blockers);
    assert!(reached(&result).contains(&"FIN-1".to_string()));
    assert!(reached(&result).contains(&"FIN-2".to_string()));
}

#[test]
fn a_missing_source_edge_never_concludes_that_everything_is_safe() {
    // INTER-1 has no incoming edge and is not a declared purchased source.
    let lots = vec![
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "INTER-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        "2026-11-02T08:00:00Z",
    )];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert_eq!(codes(&result.blockers), vec!["GENEALOGY_SOURCE_MISSING"]);
}

#[test]
fn a_purchased_lot_without_a_supplier_lot_is_a_missing_source() {
    let lots = vec![
        raw(key("SITE-A", "MES", "RAW-9"), "RAW-9", None, None),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "RAW-9"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        "2026-11-02T08:00:00Z",
    )];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert_eq!(codes(&result.blockers), vec!["GENEALOGY_SOURCE_MISSING"]);
}

#[test]
fn an_expired_raw_material_is_reported() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-LOT-1"),
            Some("2026-10-01T00:00:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        "2026-11-02T08:00:00Z",
    )];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert_eq!(codes(&result.blockers), vec!["GENEALOGY_EXPIRED_INPUT"]);
}

#[test]
fn the_same_lot_number_at_two_plants_stays_two_nodes() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-A"),
            Some("2027-01-01T00:00:00Z"),
        ),
        raw(
            key("SITE-B", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-B"),
            Some("2027-01-01T00:00:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-A"), "FIN-A"),
        finished(key("SITE-B", "MES", "FIN-B"), "FIN-B"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "FIN-A"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        charging(
            key("SITE-B", "MES", "RAW-1"),
            key("SITE-B", "MES", "FIN-B"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    ];

    // The plant B lot must never leak into the plant A trace.
    let backward = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-A"));
    assert!(backward.complete, "{:?}", backward.blockers);
    assert!(backward.nodes.iter().all(|item| item.site_id == "SITE-A"));

    // The same lot number at two plants is reported so it cannot be missed.
    let forward = trace_forward(&lots, &edges, &key("SITE-A", "MES", "RAW-1"));
    assert!(forward.complete, "{:?}", forward.blockers);
    assert!(forward.nodes.iter().all(|item| item.site_id == "SITE-A"));
    assert_eq!(forward.ambiguous_lot_refs, vec!["RAW-1".to_string()]);
}

#[test]
fn the_same_lot_number_in_two_source_systems_stays_two_nodes() {
    // The same plant prints the same batch number for a MES lot and a WMS lot.
    let lots = vec![
        raw(
            key("SITE-A", "MES", "LOT-KEY-1"),
            "LOT-1",
            Some("SUP-A"),
            Some("2027-01-01T00:00:00Z"),
        ),
        raw(
            key("SITE-A", "WMS", "LOT-KEY-9"),
            "LOT-1",
            Some("SUP-B"),
            Some("2027-01-01T00:00:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-A"), "FIN-A"),
        finished(key("SITE-A", "WMS", "FIN-B"), "FIN-B"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "LOT-KEY-1"),
            key("SITE-A", "MES", "FIN-A"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        charging(
            key("SITE-A", "WMS", "LOT-KEY-9"),
            key("SITE-A", "WMS", "FIN-B"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    ];

    let backward = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-A"));
    assert!(backward.complete, "{:?}", backward.blockers);
    assert!(backward
        .nodes
        .iter()
        .all(|item| item.source_system == "MES"));
    // A report keyed by batch number alone would merge the two physical lots.
    assert_eq!(backward.ambiguous_lot_refs, vec!["LOT-1".to_string()]);
}

#[test]
fn units_are_converted_and_incompatible_units_fail_closed() {
    assert_eq!(convert_units(2.0, "kg", "g"), Some(2000.0));
    assert_eq!(convert_units(500.0, "g", "kg"), Some(0.5));
    assert_eq!(convert_units(1.0, "L", "mL"), Some(1000.0));
    assert_eq!(convert_units(1.0, "kg", "L"), None);

    // Mass and volume in the same node can never be reconciled.
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        raw(
            key("SITE-A", "MES", "RAW-2"),
            "RAW-2",
            Some("SUP-2"),
            Some("2027-01-01T00:00:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "FIN-1"),
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        charging(
            key("SITE-A", "MES", "RAW-2"),
            key("SITE-A", "MES", "FIN-1"),
            1.0,
            "L",
            "2026-11-02T08:05:00Z",
        ),
    ];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert_eq!(codes(&result.blockers), vec!["GENEALOGY_UNIT_INCOMPATIBLE"]);
}

#[test]
fn an_unknown_unit_is_never_silently_dropped() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "bucket",
        "2026-11-02T08:00:00Z",
    )];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert_eq!(codes(&result.blockers), vec!["GENEALOGY_UNIT_UNKNOWN"]);
    // No converted quantity may be presented for a side that carries an
    // unknown unit.
    assert!(result.inputs.is_empty());
}

#[test]
fn compatible_units_are_normalized_for_the_reached_node() {
    let (lots, edges) = chain();
    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));

    let inter = result
        .inputs
        .iter()
        .find(|item| item.node.key.lot_key == "INTER-1")
        .expect("the intermediate lot must carry its normalized inputs");
    assert_eq!(inter.base_unit, "g");
    assert_eq!(inter.quantity, 2500.0);

    let out = result
        .outputs
        .iter()
        .find(|item| item.node.key.lot_key == "INTER-1")
        .expect("the intermediate lot must carry its normalized outputs");
    assert_eq!(out.base_unit, "g");
    assert_eq!(out.quantity, 2500.0);
}

#[test]
fn a_split_must_conserve_what_was_charged_in() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
        finished(key("SITE-A", "MES", "FIN-2"), "FIN-2"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "INTER-1"),
            2.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        edge(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-1"),
            EdgeKind::Split,
            1.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
        edge(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-2"),
            EdgeKind::Split,
            1.0,
            "kg",
            "2026-11-02T08:05:00Z",
        ),
    ];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(result.complete, "{:?}", result.blockers);
    let split = result
        .outputs
        .iter()
        .find(|item| item.node.key.lot_key == "INTER-1")
        .expect("a split lot must report what it gave out");
    assert_eq!(split.quantity, 2000.0);
    assert_eq!(split.edge_count, 2);
}

#[test]
fn charging_out_more_than_was_charged_in_is_reported() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![
        charging(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "INTER-1"),
            1.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        charging(
            key("SITE-A", "MES", "INTER-1"),
            key("SITE-A", "MES", "FIN-1"),
            3.0,
            "kg",
            "2026-11-02T08:00:00Z",
        ),
    ];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert!(codes(&result.blockers).contains(&"GENEALOGY_QUANTITY_NOT_CONSERVED"));
}

#[test]
fn a_lot_without_a_material_version_is_reported() {
    let lots = vec![Lot {
        key: key("SITE-A", "MES", "RAW-1"),
        lot_ref: "RAW-1".to_string(),
        kind: LotKind::Raw,
        material_ref: "MILK-POWDER".to_string(),
        material_version: String::new(),
        supplier_lot_ref: Some("SUP-1".to_string()),
        expiry_at: None,
    }];
    let result = trace_back(&lots, &[], &key("SITE-A", "MES", "RAW-1"));

    assert!(!result.complete);
    assert_eq!(
        codes(&result.blockers),
        vec!["GENEALOGY_MATERIAL_VERSION_MISSING"]
    );
}

#[test]
fn one_lot_may_never_merge_two_versions_of_the_same_material() {
    let lots = vec![
        lot(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            LotKind::Raw,
            "MILK-POWDER",
            "V1",
            Some("SUP-1"),
            None,
        ),
        lot(
            key("SITE-A", "MES", "RAW-2"),
            "RAW-2",
            LotKind::Raw,
            "MILK-POWDER",
            "V2",
            Some("SUP-2"),
            None,
        ),
        lot(
            key("SITE-A", "MES", "INTER-1"),
            "INTER-1",
            LotKind::Intermediate,
            "MILK-POWDER",
            "V1",
            None,
            None,
        ),
    ];
    let edges = vec![
        edge(
            key("SITE-A", "MES", "RAW-1"),
            key("SITE-A", "MES", "INTER-1"),
            EdgeKind::Mix,
            1.0,
            "kg",
            "2026-11-01T08:00:00Z",
        ),
        edge(
            key("SITE-A", "MES", "RAW-2"),
            key("SITE-A", "MES", "INTER-1"),
            EdgeKind::Mix,
            1.0,
            "kg",
            "2026-11-01T08:05:00Z",
        ),
    ];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "INTER-1"));
    assert!(!result.complete);
    assert!(codes(&result.blockers).contains(&"GENEALOGY_MATERIAL_VERSION_MISMATCH"));
}

#[test]
fn a_timestamp_without_a_zone_is_refused_and_offsets_are_compared_in_utc() {
    assert!(parse_utc("2026-11-02T08:00:00").is_none());
    assert!(parse_utc("not a timestamp").is_none());
    assert_eq!(
        parse_utc("2026-11-02T08:00:00+08:00"),
        Some(at("2026-11-02T00:00:00Z"))
    );

    // The same instant written in two zones must compare equal, and an offset
    // must never be read as a naive local time.
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2026-11-02T00:30:00Z"),
        ),
        finished(key("SITE-A", "MES", "FIN-1"), "FIN-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        // 2026-11-01T23:00:00Z, which is before the expiry.
        "2026-11-02T07:00:00+08:00",
    )];

    let result = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-1"));
    assert!(result.complete, "{:?}", result.blockers);

    // The same edge read as a naive 07:00 would be after the expiry, so the
    // zone must have been honoured.
    let late = vec![charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        "2026-11-02T07:00:00Z",
    )];
    let expired = trace_back(&lots, &late, &key("SITE-A", "MES", "FIN-1"));
    assert_eq!(codes(&expired.blockers), vec!["GENEALOGY_EXPIRED_INPUT"]);
}

#[test]
fn an_unknown_lot_fails_closed() {
    let (lots, edges) = chain();

    let missing_root = trace_back(&lots, &edges, &key("SITE-A", "MES", "FIN-404"));
    assert!(!missing_root.complete);
    assert_eq!(
        codes(&missing_root.blockers),
        vec!["GENEALOGY_ROOT_UNKNOWN"]
    );

    // An edge that points at a lot nobody registered can never be trusted.
    let mut dangling = edges.clone();
    dangling.push(charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "FIN-1"),
        1.0,
        "kg",
        "2026-11-02T08:00:00Z",
    ));
    let lots_without_fin = lots
        .iter()
        .filter(|lot| lot.key.lot_key != "FIN-1")
        .cloned()
        .collect::<Vec<_>>();
    let result = trace_back(&lots_without_fin, &dangling, &key("SITE-A", "MES", "FIN-1"));
    assert!(!result.complete);
    assert!(codes(&result.blockers).contains(&"GENEALOGY_ROOT_UNKNOWN"));
}

#[test]
fn a_forward_trace_reports_an_unknown_downstream() {
    let lots = vec![
        raw(
            key("SITE-A", "MES", "RAW-1"),
            "RAW-1",
            Some("SUP-1"),
            Some("2027-01-01T00:00:00Z"),
        ),
        intermediate(key("SITE-A", "MES", "INTER-1"), "INTER-1"),
    ];
    let edges = vec![charging(
        key("SITE-A", "MES", "RAW-1"),
        key("SITE-A", "MES", "INTER-1"),
        1.0,
        "kg",
        "2026-11-02T08:00:00Z",
    )];

    let result = trace_forward(&lots, &edges, &key("SITE-A", "MES", "RAW-1"));
    assert!(!result.complete);
    assert_eq!(
        codes(&result.blockers),
        vec!["GENEALOGY_DOWNSTREAM_UNKNOWN"]
    );
}
