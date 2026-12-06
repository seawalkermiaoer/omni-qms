//! OMNI-QMS deterministic kernel.
//!
//! This crate contains no I/O. Every rule that decides whether an action is
//! authorized, whether a state may change, whether evidence is fresh, whether a
//! recall balances or whether an audit chain is intact is implemented here as
//! a pure function so that it can be unit tested exhaustively and reused by
//! the API and by the Auto-OQ evidence run.

pub mod acceptance;
pub mod ai_evidence;
pub mod attachment;
pub mod audit;
pub mod canonical;
pub mod capa;
pub mod change_identification;
pub mod citation;
pub mod closure;
pub mod command;
pub mod containment;
pub mod contract;
pub mod contract_manufacturing;
pub mod delivery;
pub mod evidence;
pub mod fsm;
pub mod gate;
pub mod genealogy;
pub mod idempotency;
pub mod interception;
pub mod objects;
pub mod outbox;
pub mod outbox_worker;
pub mod qualification;
pub mod recall;
pub mod recall_clocks;
pub mod responsibility;
pub mod retention;
pub mod rules;
pub mod schema;
pub mod signature;
pub mod source;
pub mod sync;
pub mod traits;
pub mod workflow;

pub use canonical::{canonicalize, digest_value, sm3_hex, CanonicalError};
