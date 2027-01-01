//! The off switch, customer side.
//!
//! One call withdraws an agent's access across the estates a customer has connected, in
//! a fixed order, idempotently, with a compensating action where a step fails, and with a
//! receipt issued for the revocation itself.
//!
//! Three things in this crate are deliberate and should stay that way.
//!
//! The executor runs where the customer runs it, and the estate credentials stay there.
//! The control plane compiles and signs a plan and never holds a credential that can
//! change a customer's cloud. That is a property of this code, not a promise in a
//! contract.
//!
//! A plan is signed and the executor refuses an unsigned one. Anything that reaches the
//! executor's queue without a good signature is noise.
//!
//! Nothing here says contained, secured or safe. A step result says what was done and a
//! probe says what was read back afterwards. The difference between those two and a
//! guarantee is the whole product.

pub mod awsquery;
pub mod clock;
pub mod connector;
pub mod connectors;
#[cfg(feature = "live")]
pub mod estates;
pub mod fixtures;
pub mod follow;
pub mod http;
#[cfg(feature = "live")]
pub mod jwt;
pub mod plan;
pub mod result;
pub mod runner;
pub mod sigv4;
pub mod step;

pub use connector::{Connector, Declaration, EstateClient, Status};
pub use follow::{handling, Handling, Waiting};
pub use http::{ControlPlane, HttpEstate};
pub use plan::{Plan, Refusal};
pub use result::{Reporter, StepResult};
pub use runner::{Clock, Outcome as RunOutcome, Runner};
pub use step::{ProbeState, Reason, StepRequest, StepState};
