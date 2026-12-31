//! Ability-based authorization — transport-agnostic engine plus feature-gated
//! transport bindings.
//!
//! An [`AbilityFactory`] builds an [`Ability`] for the app's actor, which
//! answers three questions backed by one shared [`Predicate`]: `can` (gate an
//! action), `condition_for` (lower rules to a `sea_orm::Condition` for
//! row-level filtering), and which rows and columns of an entity a caller may
//! read, which `#[expose]`'s conversion asks where it builds a wire row.
//!
//! A rule names an entity, or a capability no table holds that
//! [`#[capability]`](macro@capability) declares, which a rule grants whole and a
//! posture gates. Either posture opens its unit's reads to the caller's ability.
//!
//! `AuthzGuard` is the one guard, answering all four edges; each binding's
//! feature turns it on.
//!
//! Bindings: `http`, `graphql`, `ws`, `mcp`. The data-coupled binding — the
//! row `#[authorize(A, bind = S)]` loads — lives in `nest-rs-seaorm`.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

mod ability;
mod action;
mod builder;
mod contained;
mod context;
mod error;
mod factory;
mod gate;
mod grantable;
#[cfg(any(feature = "http", feature = "graphql", feature = "ws", feature = "mcp"))]
mod guard;
mod judged;
#[cfg_attr(
    not(any(feature = "http", feature = "graphql", feature = "ws", feature = "mcp")),
    expect(
        dead_code,
        reason = "only an ability guard names a policy, and it takes an edge"
    )
)]
mod narrowing;
mod predicate;
#[cfg(feature = "orm")]
mod row_judge;
#[cfg(feature = "orm")]
mod row_rule;
#[cfg(feature = "orm")]
mod row_rules;
#[cfg(test)]
mod testing;

/// This crate's span target.
pub const TARGET: &str = "nest_rs::authz";

pub use ability::{Ability, FieldSet};
pub use action::{Action, ActionMarker, Create, Delete, Manage, Read, Update};
pub use builder::{AbilityBuilder, Can, Cannot, RuleSpec};
pub use context::{current_ability, with_ability};
pub use error::{ColumnsRefusedError, MalformedRuleError};
pub use factory::AbilityFactory;
pub use gate::class_gate;
pub use grantable::{Grantable, Narrowable};
#[cfg(any(feature = "http", feature = "graphql", feature = "ws", feature = "mcp"))]
pub use guard::AuthzGuard;
pub use predicate::{Predicate, PredicateBuilder};

/// Declares a unit struct a capability: what no table holds, which a rule
/// grants whole and `#[authorize(Action, Capability)]` gates on every edge,
/// opening its unit's reads to the caller's ability as an entity's posture does.
///
/// ```
/// use nest_rs_authz::{AbilityBuilder, Action, capability};
/// use nest_rs_guards::Scope;
///
/// /// May export the org's reports.
/// #[capability]
/// pub struct Exporting;
///
/// const REPORTS_EXPORT: Scope = Scope::new("reports:export");
///
/// let mut ab = AbilityBuilder::new();
/// ab.can(Action::Manage, Exporting).requires_scope(REPORTS_EXPORT);
/// # ab.build()?;
/// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
/// ```
///
/// A rule on it takes no `when`, no `from` and no `fields`, which narrow an entity's
/// rows and columns, and no `cannot`: the class gate is a capability's one layer, so
/// a grant not written is the denial.
///
/// # Expands to
///
/// The struct unchanged, plus the impl that tells every edge's posture it has no
/// rows.
pub use nest_rs_authz_macros::capability;

#[cfg(feature = "graphql")]
pub mod graphql;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "mcp")]
mod mcp;
#[cfg(feature = "ws")]
mod ws;

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::ability::{WrittenRow, found_row, is_outside, written_row};
    pub use crate::contained::{Uncontained, contained_text, contained_value};
    pub use crate::context::{AmbientAbility, install_ability, visitors_read_unnamed};
    pub use crate::judged::{
        Judged, JudgedRow, Judgement, PushedItem, PushedItemFallback, PushedRows, Refused,
        WireColumns, ability_id, asked_row, is_undecided, judge, key_of,
    };
    #[cfg(feature = "graphql")]
    pub use crate::judged::{judged_at, judged_field};
    #[cfg(feature = "orm")]
    pub use crate::{
        action::Actions,
        judged::ExposedColumns,
        row_judge::{RowJudge, RowJudgement},
        row_rule::{
            pinned_columns, read_by_each, reader, row_condition, withheld_columns, written_rows,
        },
        row_rules::{Everyone, OfTenant, Opening, RowRuleSpec, RowRules, Subjects},
    };
    pub use inventory;
    pub use nest_rs_core::__private::{RefusedAnswer, WireRow};
}
