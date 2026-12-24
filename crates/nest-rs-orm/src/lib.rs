//! The framework's own ORM.
//!
//! Nothing of it is public yet: what stands here is reached by the framework's
//! own crates alone, until the ORM is handed to apps.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod migrations;
#[cfg(feature = "test-support")]
mod testing;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::migrations::{Down, Migration, Part, Waits, migrate, run};
    #[cfg(feature = "test-support")]
    pub use crate::testing::{TestAppBuilderExt, TestDatabase};
    pub use nest_rs_orm_macros::migrations;
}
