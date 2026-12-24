//! The recorder: it watches an agent act and writes down what happened.
//!
//! Three properties hold everywhere in this crate, and each one is a promise made in
//! the specification rather than a preference:
//!
//! 1. No parameter content leaves this process. Parameters are hashed where they are
//!    seen and the hash is what travels. A build that carries parameters is not this
//!    product.
//! 2. Recording never stands in the way of the action. The adapter is a pure function,
//!    the chain and the spool run on their own thread, and a full spool or an unwritable
//!    disk is reported rather than imposed on the caller.
//! 3. Nothing is inferred. Where a protocol does not carry a human principal, the record
//!    says so. An honest absence beats a plausible guess in an incident report.

pub mod adapters;
pub mod capture;
pub mod chain;
pub mod config;
pub mod record;
pub mod selectors;
pub mod sign;
pub mod spool;
pub mod time;
pub mod ulid;

pub use config::Config;
pub use record::{Observed, Recorder};
