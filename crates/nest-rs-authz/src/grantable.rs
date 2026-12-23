//! What a rule grants and a posture gates: an entity, or a capability no table holds.

use sea_orm::{EntityTrait, IdenStatic};

/// What a rule grants and a posture gates: a SeaORM entity, whose rows a rule
/// filters, or a capability no table holds, which `#[capability]` declares and a
/// rule grants whole. Either posture opens its unit's reads to the caller's
/// ability; a visitor's, only an entity's names.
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
pub trait Grantable: 'static {
    /// Whether a table holds its rows: `false` for a capability, whose posture
    /// licenses no visitor's read.
    #[doc(hidden)]
    const __ROWS: bool = true;

    /// The word a line names it by: an entity's table, or a capability's ident.
    #[doc(hidden)]
    fn __line_name() -> &'static str;
}

#[diagnostic::do_not_recommend]
impl<E: sea_orm::EntityTrait> Grantable for E {
    fn __line_name() -> &'static str {
        E::default().table_name()
    }
}

/// An entity whose rows a rule narrows: what `cannot`, `when`, `from` and `fields` take,
/// and never a capability.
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
    message = "`{Self}` has no rows to deny or narrow: `cannot`, `when`, `from` and `fields` take a SeaORM entity",
    label = "not a SeaORM entity",
    note = "a capability has no rows: a grant covers it whole, and a grant not written is its denial"
)]
pub trait Narrowable: Grantable + EntityTrait<Column: Send + Sync + 'static> {
    /// The entity's `Column`, named through this trait so a capability's
    /// `fields` is refused by its sentence rather than by `EntityTrait`.
    #[doc(hidden)]
    type __Column: IdenStatic;
}

#[diagnostic::do_not_recommend]
impl<E> Narrowable for E
where
    E: EntityTrait<Column: Send + Sync + 'static>,
{
    type __Column = E::Column;
}

/// What a line names: an entity by its table, or a capability by its ident.
#[derive(Clone, Copy, Default)]
pub(crate) struct Named {
    pub entity: Option<&'static str>,
    pub capability: Option<&'static str>,
}

impl Named {
    pub(crate) fn of<G: Grantable>() -> Self {
        let name = Some(G::__line_name());
        if G::__ROWS {
            Self {
                entity: name,
                capability: None,
            }
        } else {
            Self {
                entity: None,
                capability: name,
            }
        }
    }
}
