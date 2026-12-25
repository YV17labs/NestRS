//! The framework's own ORM.
//!
//! Nothing of it is public yet: what stands here is reached by the framework's
//! own crates alone, until the ORM is handed to apps.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod error;
mod migrations;
mod repo;
mod repo_scope;
mod repo_select;
#[cfg(feature = "test-support")]
mod testing;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::error::{Diagnostics, RepoError};
    pub use crate::migrations::{Down, Migration, Part, Waits, migrate, run};
    pub use crate::repo::Repo;
    pub use crate::repo_select::RepoSelect;
    #[cfg(feature = "test-support")]
    pub use crate::testing::{TestAppBuilderExt, TestDatabase};
    pub use nest_rs_orm_macros::migrations;
}
