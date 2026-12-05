//! OMNI-QMS deterministic kernel.
//!
//! This crate contains no I/O. Every rule that decides whether an action is
//! authorized, whether a state may change, whether evidence is fresh, whether a
//! recall balances or whether an audit chain is intact is implemented here as
//! a pure function so that it can be unit tested exhaustively and reused by
//! the API and by the Auto-OQ evidence run.

pub mod audit;
pub mod canonical;
pub mod capa;
pub mod citation;
pub mod closure;
pub mod containment;
pub mod evidence;
pub mod fsm;
pub mod gate;
pub mod idempotency;
pub mod objects;
pub mod recall;
pub mod rules;
pub mod schema;
pub mod signature;
pub mod source;
pub mod traits;
pub mod workflow;

pub use canonical::{canonicalize, digest_value, sm3_hex, CanonicalError};
