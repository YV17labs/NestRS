//! `architecture.md`'s naming law, held where a path and a source show it: a
//! type's last word is its file, its edge is said where several edges may hold
//! it, and its first word is its module.
//!
//! What no role names is held in one shape: a stem that reaches **nothing** the
//! file declares, a file named for a slot rather than a subject.
//!
//! A path climbs one level at most, read in every source, those whose name the law
//! asks nothing of included.

mod climb;
mod evidence;
mod finding;
mod role;
mod scan;

pub(crate) use evidence::{is_cfg_test, is_test_only};
pub use finding::{Breach, Fact, Finding, Holder, Home, Second};
pub use scan::{Scan, scan};
