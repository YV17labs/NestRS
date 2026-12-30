//! File scaffolding: the transactional commit engine ([`transaction`]),
//! templated rendering ([`render`]), idempotent source edits ([`wiring`]) and
//! manifest edits ([`manifest`]).

mod manifest;
mod render;
mod transaction;
mod wiring;

pub(crate) use manifest::ManifestEdit;
pub(crate) use render::Renderer;
pub(crate) use transaction::{Report, Scaffold, rel, rustfmt, rustfmt_source, standing};
pub(crate) use wiring::{
    Transform, above_every_item, ensure_decl, ensure_lines, ensure_module_imports, in_its_own_file,
};
