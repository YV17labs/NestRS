//! Authorization subjects: an entity, or a class no table holds.

use sea_orm::{EntityTrait, IdenStatic};

/// What a rule names and a posture gates: a SeaORM entity, whose rows a rule
/// filters, or a subject `#[capability]` declares — a capability no table holds,
/// which a rule grants whole. Either posture opens its unit's reads to the
/// caller's ability; a visitor's, only an entity's names.
///
/// ```
/// use std::any::TypeId;
///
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
/// let ability = ab.build()?;
///
/// assert!(ability.can_class(Action::Manage, TypeId::of::<Exporting>()));
/// # Ok::<(), nest_rs_authz::MalformedRuleError>(())
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is neither an entity nor a capability",
    label = "no rule grants it and no posture gates it",
    note = "a posture names a SeaORM entity, whose rows its unit reads, or a capability no table holds, declared with `#[capability]` on a unit struct: `#[capability] pub struct Exporting;`"
)]
pub trait Subject: 'static {
    /// Whether a table holds the subject's rows: `false` for a `#[capability]`, whose
    /// posture licenses no visitor's read and arms no route's `capture`.
    #[doc(hidden)]
    const __ROWS: bool = true;

    /// The word a line names the subject by: an entity's table, or the ident
    /// `#[capability]` declares.
    #[doc(hidden)]
    fn __line_name() -> &'static str;
}

#[diagnostic::do_not_recommend]
impl<E: sea_orm::EntityTrait> Subject for E {
    fn __line_name() -> &'static str {
        E::default().table_name()
    }
}

/// A subject whose rows a rule narrows: a SeaORM entity, which `cannot`,
/// `when` and `fields` take, and never a capability `#[capability]` declares.
///
/// ```compile_fail,E0277
/// use nest_rs_authz::{AbilityBuilder, Action, capability};
///
/// #[capability]
/// pub struct Exporting;
///
/// let mut ab = AbilityBuilder::new();
/// ab.cannot(Action::Manage, Exporting);
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` has no rows to deny or narrow: `cannot`, `when` and `fields` take a SeaORM entity",
    label = "not a SeaORM entity",
    note = "a capability has no rows: a grant covers it whole, and a grant not written is its denial"
)]
pub trait RowSubject: Subject + EntityTrait<Column: Send + Sync + 'static> {
    /// The entity's `Column`, named through this trait so a capability's
    /// `fields` is refused by its sentence rather than by `EntityTrait`.
    #[doc(hidden)]
    type __Column: IdenStatic;
}

#[diagnostic::do_not_recommend]
impl<E> RowSubject for E
where
    E: EntityTrait<Column: Send + Sync + 'static>,
{
    type __Column = E::Column;
}
