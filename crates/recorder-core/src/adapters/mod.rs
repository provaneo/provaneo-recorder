//! Protocol adapters.
//!
//! An adapter is a pure function from one protocol message pair to the four
//! protocol-specific members of a receipt. It holds no state and makes no network call,
//! so the same message pair always produces the same record and a fixture can prove it.
//!
//! Session facts that a pair does not carry, such as the protocol revision agreed at
//! initialisation or the tool definition as it was presented, arrive as context. The
//! component that owns the connection keeps that context; the adapter only reads it.

pub mod a2a;
pub mod mcp;
