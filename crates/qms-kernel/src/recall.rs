//! Recall quantity balance and mutually exclusive lot categories.
//!
//! Final plan section 7: recall quantities must be mutually exclusive and must
//! balance:
//!
//! ```text
//! affected = inventory_held + recovered_pending_disposal + disposed
//!          + in_transit_controlled + unrecovered
//! ```
//!
//! Every difference needs a named explanation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The five mutually exclusive recall quantity categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuantityCategory {
    InventoryHeld,
    RecoveredPendingDisposal,
    Disposed,
    InTransitControlled,
    Unrecovered,
}

impl QuantityCategory {
    pub const ALL: [QuantityCategory; 5] = [
        QuantityCategory::InventoryHeld,
        QuantityCategory::RecoveredPendingDisposal,
        QuantityCategory::Disposed,
        QuantityCategory::InTransitControlled,
        QuantityCategory::Unrecovered,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            QuantityCategory::InventoryHeld => "INVENTORY_HELD",
            QuantityCategory::RecoveredPendingDisposal => "RECOVERED_PENDING_DISPOSAL",
            QuantityCategory::Disposed => "DISPOSED",
            QuantityCategory::InTransitControlled => "IN_TRANSIT_CONTROLLED",
            QuantityCategory::Unrecovered => "UNRECOVERED",
        }
    }

    pub fn parse(value: &str) -> Option<QuantityCategory> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

/// One lot allocation in exactly one category.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotAllocation {
    pub lot_ref: String,
    pub quantity: i64,
    pub unit: String,
    pub category: QuantityCategory,
}

/// A named explanation for a difference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    pub difference: i64,
    pub reason: String,
    pub named_owner: String,
}

/// The result of a balance check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuantityBalance {
    pub affected: i64,
    pub unit: String,
    pub categories: BTreeMap<QuantityCategory, i64>,
    pub difference: i64,
}

/// A validated lot state migration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotTransition {
    pub from: QuantityCategory,
    pub to: QuantityCategory,
    pub quantity: i64,
}

/// Why a recall quantity submission was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecallError {
    EmptyAllocations,
    DuplicateLot {
        lot_ref: String,
    },
    UnitMismatch {
        expected: String,
        found: String,
    },
    NegativeQuantity {
        lot_ref: String,
        quantity: i64,
    },
    BalanceNotMet {
        difference: i64,
        affected: i64,
        allocated: i64,
    },
    ExplanationMismatch {
        explained: i64,
        difference: i64,
    },
    EmptyExplanationReason,
    EmptyExplanationOwner,
    LotQuantityMismatch {
        lot_ref: String,
        existing: i64,
        proposed: i64,
    },
    IllegalCategoryTransition {
        lot_ref: String,
        from: QuantityCategory,
        to: QuantityCategory,
    },
    UnknownLot {
        lot_ref: String,
    },
}

impl RecallError {
    pub fn code(&self) -> &'static str {
        match self {
            RecallError::EmptyAllocations => "RECALL_NO_ALLOCATIONS",
            RecallError::DuplicateLot { .. } => "RECALL_DUPLICATE_LOT",
            RecallError::UnitMismatch { .. } => "RECALL_UNIT_MISMATCH",
            RecallError::NegativeQuantity { .. } => "RECALL_NEGATIVE_QUANTITY",
            RecallError::BalanceNotMet { .. } => "RECALL_BALANCE_NOT_MET",
            RecallError::ExplanationMismatch { .. } => "RECALL_EXPLANATION_MISMATCH",
            RecallError::EmptyExplanationReason => "RECALL_EXPLANATION_REASON_REQUIRED",
            RecallError::EmptyExplanationOwner => "RECALL_EXPLANATION_OWNER_REQUIRED",
            RecallError::LotQuantityMismatch { .. } => "RECALL_LOT_QUANTITY_MISMATCH",
            RecallError::IllegalCategoryTransition { .. } => "RECALL_ILLEGAL_CATEGORY_TRANSITION",
            RecallError::UnknownLot { .. } => "RECALL_UNKNOWN_LOT",
        }
    }

    pub fn message(&self) -> String {
        match self {
            RecallError::EmptyAllocations => "at least one lot allocation is required".to_string(),
            RecallError::DuplicateLot { lot_ref } => format!(
                "lot {lot_ref} appears in more than one category; categories must be mutually \
exclusive"
            ),
            RecallError::UnitMismatch { expected, found } => {
                format!("allocation unit {found} does not match the recall unit {expected}")
            }
            RecallError::NegativeQuantity { lot_ref, quantity } => {
                format!("lot {lot_ref} has a negative quantity {quantity}")
            }
            RecallError::BalanceNotMet {
                difference,
                affected,
                allocated,
            } => format!(
                "affected {affected} does not equal the allocated {allocated}; the unexplained \
difference is {difference}"
            ),
            RecallError::ExplanationMismatch {
                explained,
                difference,
            } => format!("explanations account for {explained} but the difference is {difference}"),
            RecallError::EmptyExplanationReason => {
                "every explanation must state a reason".to_string()
            }
            RecallError::EmptyExplanationOwner => {
                "every explanation must name an owner".to_string()
            }
            RecallError::LotQuantityMismatch {
                lot_ref,
                existing,
                proposed,
            } => format!(
                "lot {lot_ref} may not change quantity from {existing} to {proposed} while its \
state migrates"
            ),
            RecallError::IllegalCategoryTransition { lot_ref, from, to } => format!(
                "lot {lot_ref} may not move from {} to {}",
                from.as_str(),
                to.as_str()
            ),
            RecallError::UnknownLot { lot_ref } => {
                format!("lot {lot_ref} is not part of this recall")
            }
        }
    }
}

/// Physically meaningful category migrations.
pub fn allowed_transition(from: QuantityCategory, to: QuantityCategory) -> bool {
    use QuantityCategory::*;
    if from == to {
        return true;
    }
    match from {
        InventoryHeld => matches!(to, RecoveredPendingDisposal | Disposed),
        InTransitControlled => matches!(to, InventoryHeld | RecoveredPendingDisposal),
        Unrecovered => matches!(
            to,
            InventoryHeld | RecoveredPendingDisposal | InTransitControlled
        ),
        RecoveredPendingDisposal => matches!(to, Disposed),
        // Disposal is terminal.
        Disposed => false,
    }
}

/// Totals per category. Every category is present, including zero totals.
pub fn category_totals(
    allocations: &[LotAllocation],
) -> Result<BTreeMap<QuantityCategory, i64>, RecallError> {
    let mut totals: BTreeMap<QuantityCategory, i64> = QuantityCategory::ALL
        .into_iter()
        .map(|category| (category, 0i64))
        .collect();
    let mut seen: Vec<&str> = Vec::with_capacity(allocations.len());

    for allocation in allocations {
        if seen.contains(&allocation.lot_ref.as_str()) {
            return Err(RecallError::DuplicateLot {
                lot_ref: allocation.lot_ref.clone(),
            });
        }
        seen.push(allocation.lot_ref.as_str());
        if allocation.quantity < 0 {
            return Err(RecallError::NegativeQuantity {
                lot_ref: allocation.lot_ref.clone(),
                quantity: allocation.quantity,
            });
        }
        *totals.entry(allocation.category).or_insert(0) += allocation.quantity;
    }

    Ok(totals)
}

/// Checks that the affected quantity balances against the allocations.
pub fn check_balance(
    affected: i64,
    unit: &str,
    allocations: &[LotAllocation],
    explanations: &[Explanation],
) -> Result<QuantityBalance, RecallError> {
    if allocations.is_empty() {
        return Err(RecallError::EmptyAllocations);
    }
    if affected < 0 {
        return Err(RecallError::NegativeQuantity {
            lot_ref: "<affected>".to_string(),
            quantity: affected,
        });
    }
    for allocation in allocations {
        if allocation.unit != unit {
            return Err(RecallError::UnitMismatch {
                expected: unit.to_string(),
                found: allocation.unit.clone(),
            });
        }
    }

    let categories = category_totals(allocations)?;
    let allocated: i64 = categories.values().sum();
    let difference = affected - allocated;

    if difference == 0 {
        return Ok(QuantityBalance {
            affected,
            unit: unit.to_string(),
            categories,
            difference,
        });
    }

    if explanations.is_empty() {
        return Err(RecallError::BalanceNotMet {
            difference,
            affected,
            allocated,
        });
    }

    let mut explained = 0i64;
    for explanation in explanations {
        if explanation.reason.trim().is_empty() {
            return Err(RecallError::EmptyExplanationReason);
        }
        if explanation.named_owner.trim().is_empty() {
            return Err(RecallError::EmptyExplanationOwner);
        }
        explained += explanation.difference;
    }
    if explained != difference {
        return Err(RecallError::ExplanationMismatch {
            explained,
            difference,
        });
    }

    Ok(QuantityBalance {
        affected,
        unit: unit.to_string(),
        categories,
        difference,
    })
}

/// Validates that a lot may move between categories without double counting.
pub fn validate_lot_transition(
    existing: &LotAllocation,
    proposed: &LotAllocation,
) -> Result<LotTransition, RecallError> {
    if existing.lot_ref != proposed.lot_ref {
        return Err(RecallError::UnknownLot {
            lot_ref: proposed.lot_ref.clone(),
        });
    }
    if existing.category != proposed.category
        && !allowed_transition(existing.category, proposed.category)
    {
        return Err(RecallError::IllegalCategoryTransition {
            lot_ref: existing.lot_ref.clone(),
            from: existing.category,
            to: proposed.category,
        });
    }
    if existing.quantity != proposed.quantity {
        return Err(RecallError::LotQuantityMismatch {
            lot_ref: existing.lot_ref.clone(),
            existing: existing.quantity,
            proposed: proposed.quantity,
        });
    }
    Ok(LotTransition {
        from: existing.category,
        to: proposed.category,
        quantity: proposed.quantity,
    })
}
