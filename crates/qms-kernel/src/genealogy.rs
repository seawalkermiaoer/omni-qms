//! Final plan sections 3.2 and 7.2: unified lot semantics and batch genealogy.
//!
//! A lot is identified by its plant, the source system that owns it and the
//! primary key that system uses for the lot, so the same batch number can
//! never silently merge two physical lots. Material and material version are
//! explicit, what is charged out of a lot may never exceed what was charged
//! into it, units are converted before anything is compared, and every
//! timestamp carries an explicit zone and is compared in UTC. A trace with any
//! blocker is never presented as "everything is safe".

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// What kind of lot a node is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LotKind {
    Raw,
    Intermediate,
    Finished,
}

impl LotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LotKind::Raw => "RAW",
            LotKind::Intermediate => "INTERMEDIATE",
            LotKind::Finished => "FINISHED",
        }
    }

    pub fn parse(value: &str) -> Option<LotKind> {
        match value {
            "RAW" => Some(LotKind::Raw),
            "INTERMEDIATE" => Some(LotKind::Intermediate),
            "FINISHED" => Some(LotKind::Finished),
            _ => None,
        }
    }
}

/// How two lots are connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EdgeKind {
    /// One lot is charged into another.
    Consumption,
    /// One lot is split into several.
    Split,
    /// Several lots are mixed into one.
    Mix,
}

impl EdgeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EdgeKind::Consumption => "CONSUMPTION",
            EdgeKind::Split => "SPLIT",
            EdgeKind::Mix => "MIX",
        }
    }

    pub fn parse(value: &str) -> Option<EdgeKind> {
        match value {
            "CONSUMPTION" => Some(EdgeKind::Consumption),
            "SPLIT" => Some(EdgeKind::Split),
            "MIX" => Some(EdgeKind::Mix),
            _ => None,
        }
    }
}

/// The joint identity of a lot: plant, owning source system and the primary
/// key that source system uses for the lot. The batch number is deliberately
/// not part of the identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeKey {
    pub site_id: String,
    pub source_system: String,
    pub lot_key: String,
}

/// A node together with the batch number its record carries, when one exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeRef {
    pub key: NodeKey,
    pub lot_ref: Option<String>,
}

impl NodeRef {
    fn of(key: &NodeKey, lot: Option<&Lot>) -> NodeRef {
        NodeRef {
            key: key.clone(),
            lot_ref: lot.map(|lot| lot.lot_ref.clone()),
        }
    }

    fn label(&self) -> String {
        match &self.lot_ref {
            Some(lot_ref) => format!(
                "lot {lot_ref} (key {}) at {} in {}",
                self.key.lot_key, self.key.site_id, self.key.source_system
            ),
            None => format!(
                "unregistered lot key {} at {} in {}",
                self.key.lot_key, self.key.site_id, self.key.source_system
            ),
        }
    }
}

/// One registered lot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lot {
    pub key: NodeKey,
    /// The batch number as the plant prints it. It is a label, not an identity.
    pub lot_ref: String,
    pub kind: LotKind,
    pub material_ref: String,
    pub material_version: String,
    /// The supplier lot a purchased material came from; without it the source
    /// of the lot is unknown.
    pub supplier_lot_ref: Option<String>,
    pub expiry_at: Option<DateTime<Utc>>,
}

impl Lot {
    /// A lot only counts as a known source when it is a purchased material and
    /// the supplier lot was actually recorded.
    fn is_declared_source(&self) -> bool {
        self.kind == LotKind::Raw && self.supplier_lot_ref.is_some()
    }

    fn declares_material(&self) -> bool {
        !self.material_ref.trim().is_empty() && !self.material_version.trim().is_empty()
    }
}

/// One recorded charging, split or mix edge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub from: NodeKey,
    pub to: NodeKey,
    pub kind: EdgeKind,
    pub quantity: f64,
    pub unit: String,
    pub occurred_at: DateTime<Utc>,
}

/// Why a trace may not be presented as complete.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum GenealogyBlocker {
    RootUnknown {
        node: NodeRef,
    },
    LotUnknown {
        node: NodeRef,
    },
    SourceMissing {
        node: NodeRef,
    },
    ExpiredInput {
        node: NodeRef,
        expiry_at: DateTime<Utc>,
        consumed_at: DateTime<Utc>,
    },
    UnitUnknown {
        node: NodeRef,
        unit: String,
    },
    UnitIncompatible {
        node: NodeRef,
        unit: String,
        other_unit: String,
    },
    MaterialVersionMissing {
        node: NodeRef,
    },
    MaterialVersionMismatch {
        node: NodeRef,
        other: NodeRef,
        material_ref: String,
        material_version: String,
        other_material_version: String,
    },
    QuantityNotConserved {
        node: NodeRef,
        base_unit: String,
        charged_in: f64,
        charged_out: f64,
    },
    DownstreamUnknown {
        node: NodeRef,
    },
}

impl GenealogyBlocker {
    pub fn code(&self) -> &'static str {
        match self {
            GenealogyBlocker::RootUnknown { .. } => "GENEALOGY_ROOT_UNKNOWN",
            GenealogyBlocker::LotUnknown { .. } => "GENEALOGY_LOT_UNKNOWN",
            GenealogyBlocker::SourceMissing { .. } => "GENEALOGY_SOURCE_MISSING",
            GenealogyBlocker::ExpiredInput { .. } => "GENEALOGY_EXPIRED_INPUT",
            GenealogyBlocker::UnitUnknown { .. } => "GENEALOGY_UNIT_UNKNOWN",
            GenealogyBlocker::UnitIncompatible { .. } => "GENEALOGY_UNIT_INCOMPATIBLE",
            GenealogyBlocker::MaterialVersionMissing { .. } => "GENEALOGY_MATERIAL_VERSION_MISSING",
            GenealogyBlocker::MaterialVersionMismatch { .. } => {
                "GENEALOGY_MATERIAL_VERSION_MISMATCH"
            }
            GenealogyBlocker::QuantityNotConserved { .. } => "GENEALOGY_QUANTITY_NOT_CONSERVED",
            GenealogyBlocker::DownstreamUnknown { .. } => "GENEALOGY_DOWNSTREAM_UNKNOWN",
        }
    }

    pub fn message(&self) -> String {
        match self {
            GenealogyBlocker::RootUnknown { node } => {
                format!("{} is not registered", node.label())
            }
            GenealogyBlocker::LotUnknown { node } => format!(
                "{} is referenced by an edge but not registered",
                node.label()
            ),
            GenealogyBlocker::SourceMissing { node } => format!(
                "{} has no recorded source; the trace cannot conclude that everything is safe",
                node.label()
            ),
            GenealogyBlocker::ExpiredInput {
                node,
                expiry_at,
                consumed_at,
            } => format!(
                "{} expired at {expiry_at} but was consumed at {consumed_at}",
                node.label()
            ),
            GenealogyBlocker::UnitUnknown { node, unit } => {
                format!("{} uses unit {unit}, which is not a known mass or volume unit", node.label())
            }
            GenealogyBlocker::UnitIncompatible {
                node,
                unit,
                other_unit,
            } => format!(
                "{} mixes {unit} and {other_unit}, which cannot be reconciled",
                node.label()
            ),
            GenealogyBlocker::MaterialVersionMissing { node } => format!(
                "{} does not declare both a material and a material version",
                node.label()
            ),
            GenealogyBlocker::MaterialVersionMismatch {
                node,
                other,
                material_ref,
                material_version,
                other_material_version,
            } => format!(
                "{} carries material {material_ref} version {material_version} while {} carries version {other_material_version}; one lot may never merge two versions of the same material",
                node.label(),
                other.label()
            ),
            GenealogyBlocker::QuantityNotConserved {
                node,
                base_unit,
                charged_in,
                charged_out,
            } => format!(
                "{} was charged in {charged_in} {base_unit} but {charged_out} {base_unit} was charged out of it",
                node.label()
            ),
            GenealogyBlocker::DownstreamUnknown { node } => format!(
                "{} is not a finished lot and has no recorded downstream",
                node.label()
            ),
        }
    }
}

/// The converted quantity on one side of a reached lot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizedFlow {
    pub node: NodeRef,
    pub base_unit: String,
    pub quantity: f64,
    pub edge_count: usize,
}

/// The result of one trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TraceResult {
    pub root: NodeKey,
    pub nodes: Vec<NodeKey>,
    pub edges: Vec<Edge>,
    pub inputs: Vec<NormalizedFlow>,
    pub outputs: Vec<NormalizedFlow>,
    pub blockers: Vec<GenealogyBlocker>,
    pub ambiguous_lot_refs: Vec<String>,
    pub complete: bool,
}

const MASS: [(&str, f64); 4] = [
    ("mg", 0.001),
    ("g", 1.0),
    ("kg", 1_000.0),
    ("t", 1_000_000.0),
];

const VOLUME: [(&str, f64); 3] = [("mL", 1.0), ("L", 1_000.0), ("m3", 1_000_000.0)];

fn factor(unit: &str) -> Option<(f64, &'static str)> {
    if let Some((_, value)) = MASS.iter().find(|(name, _)| *name == unit) {
        return Some((*value, "g"));
    }
    if let Some((_, value)) = VOLUME.iter().find(|(name, _)| *name == unit) {
        return Some((*value, "mL"));
    }
    None
}

/// Converts a quantity between units of the same dimension.
///
/// Mass and volume are never reconciled with each other, so an unconvertible
/// pair returns `None` and the caller has to fail closed.
pub fn convert_units(value: f64, from: &str, to: &str) -> Option<f64> {
    let (from_factor, from_base) = factor(from)?;
    let (to_factor, to_base) = factor(to)?;
    if from_base != to_base {
        return None;
    }
    Some(value * from_factor / to_factor)
}

/// Parses a genealogy timestamp.
///
/// Every genealogy timestamp must carry an explicit zone; a naive local time is
/// refused, and whatever zone it carries is normalized to UTC before anything
/// is compared.
pub fn parse_utc(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

fn find_lot<'a>(lots: &'a [Lot], key: &NodeKey) -> Option<&'a Lot> {
    lots.iter().find(|lot| &lot.key == key)
}

/// Batch numbers that belong to more than one lot, so a report keyed by batch
/// number alone would silently merge different physical lots.
fn ambiguous_refs(lots: &[Lot], reached: &BTreeSet<NodeKey>) -> Vec<String> {
    let mut owners: BTreeMap<&str, BTreeSet<&NodeKey>> = BTreeMap::new();
    for lot in lots {
        owners
            .entry(lot.lot_ref.as_str())
            .or_default()
            .insert(&lot.key);
    }
    owners
        .into_iter()
        .filter(|(_, keys)| keys.len() > 1 && keys.iter().any(|key| reached.contains(*key)))
        .map(|(lot_ref, _)| lot_ref.to_string())
        .collect()
}

fn incoming<'a>(edges: &'a [Edge], key: &NodeKey) -> Vec<&'a Edge> {
    edges.iter().filter(|edge| &edge.to == key).collect()
}

fn outgoing<'a>(edges: &'a [Edge], key: &NodeKey) -> Vec<&'a Edge> {
    edges.iter().filter(|edge| &edge.from == key).collect()
}

/// The converted quantity of one side of a node.
///
/// An unconvertible pair is reported and a side that carries one is never
/// presented as a converted quantity. An unknown unit belongs to the edge and
/// is reported by `check_edge`.
fn normalized_flow(
    node: &NodeRef,
    edges: &[&Edge],
    blockers: &mut Vec<GenealogyBlocker>,
) -> Option<NormalizedFlow> {
    let mut base_unit: Option<&'static str> = None;
    let mut first_unit = String::new();
    let mut quantity = 0.0;
    let mut reportable = true;

    for edge in edges {
        let Some((multiplier, base)) = factor(&edge.unit) else {
            reportable = false;
            continue;
        };
        match base_unit {
            None => {
                base_unit = Some(base);
                first_unit = edge.unit.clone();
                quantity += edge.quantity * multiplier;
            }
            Some(current) if current == base => quantity += edge.quantity * multiplier,
            Some(_) => {
                blockers.push(GenealogyBlocker::UnitIncompatible {
                    node: node.clone(),
                    unit: first_unit.clone(),
                    other_unit: edge.unit.clone(),
                });
                reportable = false;
            }
        }
    }

    if !reportable {
        return None;
    }
    let base_unit = base_unit?;
    Some(NormalizedFlow {
        node: node.clone(),
        base_unit: base_unit.to_string(),
        quantity,
        edge_count: edges.len(),
    })
}

/// A lot may never give out more than was charged into it.
fn check_conservation(
    node: &NodeRef,
    inputs: Option<&NormalizedFlow>,
    outputs: Option<&NormalizedFlow>,
    blockers: &mut Vec<GenealogyBlocker>,
) {
    let (Some(inputs), Some(outputs)) = (inputs, outputs) else {
        return;
    };
    if inputs.base_unit != outputs.base_unit {
        blockers.push(GenealogyBlocker::UnitIncompatible {
            node: node.clone(),
            unit: inputs.base_unit.clone(),
            other_unit: outputs.base_unit.clone(),
        });
        return;
    }
    let tolerance = 1e-9 * inputs.quantity.abs().max(1.0);
    if outputs.quantity - inputs.quantity > tolerance {
        blockers.push(GenealogyBlocker::QuantityNotConserved {
            node: node.clone(),
            base_unit: inputs.base_unit.clone(),
            charged_in: inputs.quantity,
            charged_out: outputs.quantity,
        });
    }
}

/// The rules that hold for one edge regardless of the direction of the trace.
fn check_edge(lots: &[Lot], edge: &Edge, blockers: &mut Vec<GenealogyBlocker>) {
    let source = find_lot(lots, &edge.from);
    let target = find_lot(lots, &edge.to);
    let source_node = NodeRef::of(&edge.from, source);
    let target_node = NodeRef::of(&edge.to, target);

    if source.is_none() {
        blockers.push(GenealogyBlocker::LotUnknown {
            node: source_node.clone(),
        });
    }
    if target.is_none() {
        blockers.push(GenealogyBlocker::LotUnknown {
            node: target_node.clone(),
        });
    }

    // An unknown unit is never dropped from a comparison.
    if factor(&edge.unit).is_none() {
        blockers.push(GenealogyBlocker::UnitUnknown {
            node: source_node.clone(),
            unit: edge.unit.clone(),
        });
    }

    if let Some(expiry_at) = source.and_then(|lot| lot.expiry_at) {
        if expiry_at < edge.occurred_at {
            blockers.push(GenealogyBlocker::ExpiredInput {
                node: source_node.clone(),
                expiry_at,
                consumed_at: edge.occurred_at,
            });
        }
    }

    // Two versions of the same material may never be merged into one lot, so a
    // split or a mix that changes the version is refused.
    if let (Some(source), Some(target)) = (source, target) {
        if source.material_ref == target.material_ref
            && source.material_version != target.material_version
        {
            blockers.push(GenealogyBlocker::MaterialVersionMismatch {
                node: target_node,
                other: source_node,
                material_ref: target.material_ref.clone(),
                material_version: target.material_version.clone(),
                other_material_version: source.material_version.clone(),
            });
        }
    }
}

fn walk(
    lots: &[Lot],
    edges: &[Edge],
    root: &NodeKey,
    forward: bool,
) -> (
    Vec<NodeKey>,
    Vec<Edge>,
    Vec<GenealogyBlocker>,
    Vec<NormalizedFlow>,
    Vec<NormalizedFlow>,
) {
    let mut nodes: Vec<NodeKey> = Vec::new();
    let mut traversed: Vec<Edge> = Vec::new();
    let mut blockers: Vec<GenealogyBlocker> = Vec::new();
    let mut inputs: Vec<NormalizedFlow> = Vec::new();
    let mut outputs: Vec<NormalizedFlow> = Vec::new();
    let mut seen: BTreeSet<NodeKey> = BTreeSet::new();
    let mut queue: VecDeque<NodeKey> = VecDeque::new();

    seen.insert(root.clone());
    queue.push_back(root.clone());

    while let Some(key) = queue.pop_front() {
        nodes.push(key.clone());
        let lot = find_lot(lots, &key);
        let node = NodeRef::of(&key, lot);

        if lot.is_none() {
            blockers.push(GenealogyBlocker::LotUnknown { node: node.clone() });
        } else if !lot.expect("a registered lot").declares_material() {
            blockers.push(GenealogyBlocker::MaterialVersionMissing { node: node.clone() });
        }

        let into = incoming(edges, &key);
        let out = outgoing(edges, &key);

        if !forward && into.is_empty() {
            // Without a recorded source the trace can never claim that
            // everything is safe.
            let declared = lot.map(Lot::is_declared_source).unwrap_or(false);
            if !declared {
                blockers.push(GenealogyBlocker::SourceMissing { node: node.clone() });
            }
        }
        if forward && out.is_empty() {
            let is_finished = lot
                .map(|lot| lot.kind == LotKind::Finished)
                .unwrap_or(false);
            if !is_finished {
                blockers.push(GenealogyBlocker::DownstreamUnknown { node: node.clone() });
            }
        }

        for edge in into.iter().chain(out.iter()) {
            check_edge(lots, edge, &mut blockers);
        }

        let into_flow = normalized_flow(&node, &into, &mut blockers);
        let out_flow = normalized_flow(&node, &out, &mut blockers);
        check_conservation(&node, into_flow.as_ref(), out_flow.as_ref(), &mut blockers);
        if let Some(flow) = into_flow {
            inputs.push(flow);
        }
        if let Some(flow) = out_flow {
            outputs.push(flow);
        }

        let next: Vec<&Edge> = if forward { out } else { into };
        for edge in next {
            traversed.push(edge.clone());
            let target = if forward { &edge.to } else { &edge.from };
            if seen.insert(target.clone()) {
                queue.push_back(target.clone());
            }
        }
    }

    let mut unique: Vec<GenealogyBlocker> = Vec::new();
    for blocker in blockers {
        if !unique.contains(&blocker) {
            unique.push(blocker);
        }
    }

    (nodes, traversed, unique, inputs, outputs)
}

fn unknown_root(lots: &[Lot], root: &NodeKey) -> TraceResult {
    TraceResult {
        root: root.clone(),
        nodes: Vec::new(),
        edges: Vec::new(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        blockers: vec![GenealogyBlocker::RootUnknown {
            node: NodeRef::of(root, None),
        }],
        ambiguous_lot_refs: ambiguous_refs(lots, &BTreeSet::new()),
        complete: false,
    }
}

/// Traces a lot back to every input that went into it.
pub fn trace_back(lots: &[Lot], edges: &[Edge], root: &NodeKey) -> TraceResult {
    if find_lot(lots, root).is_none() {
        return unknown_root(lots, root);
    }

    let (nodes, traversed, blockers, inputs, outputs) = walk(lots, edges, root, false);
    let reached: BTreeSet<NodeKey> = nodes.iter().cloned().collect();
    TraceResult {
        root: root.clone(),
        complete: blockers.is_empty(),
        ambiguous_lot_refs: ambiguous_refs(lots, &reached),
        nodes,
        edges: traversed,
        inputs,
        outputs,
        blockers,
    }
}

/// Traces a lot forward to every finished lot it may have affected.
pub fn trace_forward(lots: &[Lot], edges: &[Edge], root: &NodeKey) -> TraceResult {
    if find_lot(lots, root).is_none() {
        return unknown_root(lots, root);
    }

    let (nodes, traversed, blockers, inputs, outputs) = walk(lots, edges, root, true);
    let reached: BTreeSet<NodeKey> = nodes.iter().cloned().collect();
    TraceResult {
        root: root.clone(),
        complete: blockers.is_empty(),
        ambiguous_lot_refs: ambiguous_refs(lots, &reached),
        nodes,
        edges: traversed,
        inputs,
        outputs,
        blockers,
    }
}
