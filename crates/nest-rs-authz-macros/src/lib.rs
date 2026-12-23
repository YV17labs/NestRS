//! `#[capability]`, re-exported by `nest-rs-authz`.
#![warn(missing_docs)]

use proc_macro::TokenStream;

mod capability;

/// Declares a unit struct a capability: what no table holds, which a rule
/// grants whole and `#[authorize(Action, Capability)]` gates on every edge,
/// opening the unit's reads to the caller's ability as an entity's posture
/// does.
///
/// Takes no argument; refuses a struct with fields or generics, and any other
/// item. Emits the struct unchanged and the impl that tells each edge's posture
/// it has no rows.
#[proc_macro_attribute]
pub fn capability(args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(capability::capability(args.into(), item.into())).into()
}
