//! `#[capability]` — the impl it emits, which every edge's posture reads, resolves
//! through the umbrella alone; each edge's witness gates an operation on it under
//! `authz`.

use nest_rs::authz::capability;

/// May export the hygiene reports: a capability no table holds.
#[capability]
pub struct HygieneExports;
