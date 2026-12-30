//! Single condition AST shared by the query pre-filter
//! ([`Predicate::to_condition`] → SQL `WHERE`) and the response check
//! ([`Predicate::matches`] → in-memory).
//!
//! The in-memory side answers only what the row in hand shows, as the SQL
//! `to_condition` renders would: an `eq` or `ne` against `NULL` is `IS NULL` or
//! `IS NOT NULL`, as sea-orm renders it, and any other comparison with `NULL`
//! is `UNKNOWN`, SQL's third truth value. What the row cannot show at all — a
//! relation, a column the wire never carried, two value types only the
//! database compares — is left undecided, and the row's judgement says what
//! that means for it.

use std::any::Any;
use std::cmp::Ordering;
use std::marker::PhantomData;

use sea_orm::sea_query::{Alias, Condition, DynIden, Expr, ExprTrait, IntoIden, OptionEnum, Query};
use sea_orm::{
    ColumnTrait, ColumnType, EntityTrait, IdenStatic, Identity, ModelTrait, RelationDef,
    RelationTrait, RelationType, Value,
};

use crate::contained::{Uncontained, contained_text, contained_value};

/// Scalar comparison operator for [`Predicate::Cmp`]; equality is [`Predicate::Eq`].
#[derive(Clone, Copy, Debug)]
pub enum CmpOp {
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
}

/// A condition over entity `E`, interpreted as SQL or in memory.
#[derive(Default)]
#[non_exhaustive]
pub enum Predicate<E: EntityTrait> {
    /// Unconditional match — an unrestricted grant/denial over every row.
    #[default]
    Always,
    /// Malformation sentinel: renders `1 = 0` and matches no row in memory.
    /// Produced when [`PredicateBuilder::related`] rejects a relation; a rule
    /// carrying it, at any depth, fails [`AbilityBuilder::build`](crate::AbilityBuilder::build).
    Deny,
    /// Column equals a bound value — `col = value`.
    Eq(E::Column, Value),
    /// Column is one of a set — `col IN (values)`.
    In(E::Column, Vec<Value>),
    /// Scalar comparison (`Ne`/`Lt`/`Lte`/`Gt`/`Gte`) on one of `E`'s own
    /// columns. Pure and symmetric: SQL renders the matching operator, the
    /// in-memory check orders the model's value against the bound value.
    Cmp(E::Column, CmpOp, Value),
    /// Nullness test on one of `E`'s own columns. `true` → `IS NULL`,
    /// `false` → `IS NOT NULL`.
    IsNull(E::Column, bool),
    /// Conjunction — every sub-predicate must match.
    And(Vec<Predicate<E>>),
    /// Disjunction — at least one sub-predicate must match.
    Or(Vec<Predicate<E>>),
    /// Negation of the inner predicate.
    Not(Box<Predicate<E>>),
    /// Scope `E` by a condition on a *related* entity reached through a typed
    /// SeaORM relation. Type-erased over the related entity (see
    /// `RelatedPredicate`).
    Related(Box<RelatedPredicate>),
}

/// A condition that scopes `E` by a sub-condition on a *related* entity `R`,
/// reached through a typed SeaORM relation. Type-erased over `R`: the
/// sub-condition is pre-lowered to SQL (over `R`'s columns) at rule-definition
/// time, and the join metadata comes from the [`RelationDef`].
///
/// The in-memory check cannot traverse the relation without loading the
/// parent, so it leaves the rule to SQL.
#[derive(Clone)]
pub struct RelatedPredicate {
    /// `E -> R` relation: yields the from-column (on `E`), the to-column (on
    /// `R`), both tables, and the relation type.
    relation: RelationDef,
    /// `R`'s filter, already lowered to SQL over `R`'s own columns.
    sub_condition: Condition,
    /// The relation's custom `on_condition`, lowered once and checked alone, as the
    /// one parenthesized operand the subquery's `WHERE` folds in.
    on: Option<Expr>,
    /// Whether `R`'s filter holds a rejected relation of its own.
    malformed: bool,
    /// Why the `on_condition`'s text or a value of `R`'s filter would not stay where
    /// the scope writes it, if either would not.
    uncontained: Option<Uncontained>,
}

impl RelatedPredicate {
    /// Lower to a semi-join against the related table. `belongs_to`/`has_one`
    /// ([`RelationType::HasOne`]) becomes an uncorrelated `IN (subquery)`;
    /// `has_many` becomes a correlated `EXISTS`. A relation's custom
    /// `on_condition` is folded into the subquery's `WHERE`, so the scope is not
    /// widened past the join, as one operand, so an `OR` it holds widens nothing
    /// beside it.
    ///
    /// `of_one_row`, the one a write finds or stored, `IN` would read every
    /// parent the filter admits: `EXISTS` looks the row's own key up. A `NULL` key keeps `IN`'s
    /// answer, unknown where the filter admits a parent, so a denial bars the row and a grant
    /// does not admit it.
    fn lowered(&self, of_one_row: bool) -> Condition {
        let def = &self.relation;
        // Unreachable: `PredicateBuilder::related` rejects a composite key. Fail
        // closed rather than panic the request.
        let (Some(from_col), Some(to_col)) = (unary_iden(&def.from_col), unary_iden(&def.to_col))
        else {
            tracing::error!(
                target: crate::TARGET,
                reason = "composite_key",
                "invalid ability relation predicate — denying all rows",
            );
            return no_row();
        };
        let from_tbl = def.from_tbl.sea_orm_table().clone();
        let to_tbl = def.to_tbl.sea_orm_table().clone();
        let own_table = from_tbl == to_tbl;
        let key = Expr::col((from_tbl, from_col));
        let id = Expr::col((to_tbl, to_col));

        // The filter as one operand: added to an `any`, the `on` would be one more way into it.
        let filter = Condition::all()
            .add(self.sub_condition.clone())
            .add_option(self.on.clone());
        let related = Query::select()
            .from(def.to_tbl.clone())
            .cond_where(filter)
            .take();
        let ids = related.clone().expr(id.clone()).take();
        let is_parent = def.rel_type == RelationType::HasOne;
        if is_parent && !of_one_row {
            return Condition::all().add(key.in_subquery(ids));
        }
        let found = if own_table {
            // Within the subquery the table's name would hide the row's: its key is read first.
            let (own, name) = (Alias::new("own"), Alias::new("key"));
            let row = Query::select().expr_as(key.clone(), name.clone()).take();
            Query::select()
                .expr(Expr::val(1))
                .from_subquery(row, own.clone())
                .and_where(Expr::col((own, name)).in_subquery(ids.clone()))
                .take()
        } else {
            let mut found = related;
            found
                .expr(Expr::val(1))
                .and_where(id.eq(key.clone()))
                .take()
        };
        // Postgres asks a write's condition again of a row it waited for, but a subquery planned as
        // a join answers for the row as it was: `IS TRUE`, which an empty condition writes, keeps
        // it from one (`.claude/decisions/field-grant-limits-a-write.md`, 2026-12-30).
        let found = Condition::any().add(if of_one_row {
            Expr::exists(found).is(Condition::all())
        } else {
            Expr::exists(found)
        });
        if !is_parent {
            return found;
        }
        found.add(key.clone().ne(key).and(Expr::exists(ids)))
    }
}

/// The always-false clause a denial renders.
#[expect(
    clippy::disallowed_methods,
    reason = "a constant holding no value: the always-false clause every denial renders"
)]
pub(crate) fn no_row() -> Condition {
    Condition::all().add(Expr::cust("1 = 0"))
}

/// The single column of an [`Identity`], or `None` for a composite key.
fn unary_iden(id: &Identity) -> Option<DynIden> {
    match id {
        Identity::Unary(col) => Some(col.clone()),
        _ => None,
    }
}

impl<E: EntityTrait> Predicate<E> {
    /// Lower to a [`sea_orm::Condition`]. `Condition::all()` is SQL `TRUE`, so
    /// [`Predicate::Always`] imposes no constraint.
    pub fn to_condition(&self) -> Condition {
        self.lowered(false)
    }

    /// [`to_condition`](Self::to_condition) of the one row a write finds or stored.
    pub(crate) fn condition_of_written(&self) -> Condition {
        self.lowered(true)
    }

    fn lowered(&self, of_one_row: bool) -> Condition {
        // One spelling for every row, so a rule committed with no `when` and
        // one whose `when` reads no column render alike.
        if self.holds_for_every_row() {
            return Condition::all();
        }
        match self {
            Predicate::Always => Condition::all(),
            Predicate::Deny => no_row(),
            Predicate::Eq(col, value) => Condition::all().add(col.eq(value.clone())),
            Predicate::In(col, values) => Condition::all().add(col.is_in(values.clone())),
            Predicate::Cmp(col, op, value) => {
                let v = value.clone();
                let expr = match op {
                    CmpOp::Ne => col.ne(v),
                    CmpOp::Lt => col.lt(v),
                    CmpOp::Lte => col.lte(v),
                    CmpOp::Gt => col.gt(v),
                    CmpOp::Gte => col.gte(v),
                };
                Condition::all().add(expr)
            }
            Predicate::IsNull(col, is_null) => {
                let expr = if *is_null {
                    col.is_null()
                } else {
                    col.is_not_null()
                };
                Condition::all().add(expr)
            }
            Predicate::And(parts) => parts
                .iter()
                .fold(Condition::all(), |acc, p| acc.add(p.lowered(of_one_row))),
            Predicate::Or(parts) => parts
                .iter()
                .fold(Condition::any(), |acc, p| acc.add(p.lowered(of_one_row))),
            Predicate::Not(inner) => inner.lowered(of_one_row).not(),
            Predicate::Related(rp) => rp.lowered(of_one_row),
        }
    }

    /// Whether SQL's filter certainly admits this row, read off its own columns.
    ///
    /// Each column is read with [`ModelTrait::get`], which returns the same
    /// [`Value`] the SQL side compares against. A relation, or a comparison
    /// between two value types only the database can compare, is not decided
    /// here and reads `false`.
    pub fn matches(&self, model: &E::Model) -> bool {
        self.decide(model, &nothing_invented) == Truth::True
    }

    /// Split this predicate, read as one rule's condition, into the columns its
    /// top-level conjunction pins by equality and the columns it constrains any
    /// other way.
    pub(crate) fn pins(&self, pinned: &mut Vec<(E::Column, Value)>, other: &mut Vec<E::Column>) {
        match self {
            Predicate::Eq(col, value) => pinned.push((*col, value.clone())),
            Predicate::And(parts) => parts.iter().for_each(|part| part.pins(pinned, other)),
            constrained => constrained.columns(other),
        }
    }

    /// Whether it is `TRUE` for every row by its shape alone, whatever a
    /// column holds: a rule narrowed by one is narrowed by nothing. Sound, not
    /// complete — a shape it cannot read off answers `false`.
    pub(crate) fn holds_for_every_row(&self) -> bool {
        match self {
            Predicate::Always => true,
            Predicate::And(parts) => parts.iter().all(Self::holds_for_every_row),
            Predicate::Or(parts) => parts.iter().any(Self::holds_for_every_row),
            Predicate::Not(inner) => inner.holds_for_no_row(),
            _ => false,
        }
    }

    /// Whether it is `FALSE` for every row by its shape alone — never
    /// `UNKNOWN`, so its negation holds for every row.
    fn holds_for_no_row(&self) -> bool {
        match self {
            Predicate::Deny => true,
            Predicate::And(parts) => parts.iter().any(Self::holds_for_no_row),
            Predicate::Or(parts) => parts.iter().all(Self::holds_for_no_row),
            Predicate::Not(inner) => inner.holds_for_every_row(),
            _ => false,
        }
    }

    /// Whether it holds, at any depth, the `Deny` a rejected relation leaves: negated, that
    /// one holds for every row.
    pub(crate) fn malformed(&self) -> bool {
        match self {
            Predicate::Deny => true,
            Predicate::Always
            | Predicate::Eq(..)
            | Predicate::In(..)
            | Predicate::Cmp(..)
            | Predicate::IsNull(..) => false,
            Predicate::And(parts) | Predicate::Or(parts) => parts.iter().any(Self::malformed),
            Predicate::Not(inner) => inner.malformed(),
            Predicate::Related(rp) => rp.malformed,
        }
    }

    /// Why a text it writes into the scope would not stay where the scope writes it:
    /// a value's enum type name, or a relation's `on_condition`, each read alone.
    pub(crate) fn uncontained(&self) -> Option<Uncontained> {
        match self {
            Predicate::Always | Predicate::Deny | Predicate::IsNull(..) => None,
            Predicate::Eq(_, value) | Predicate::Cmp(_, _, value) => contained_value(value).err(),
            Predicate::In(_, values) => values.iter().find_map(|v| contained_value(v).err()),
            Predicate::And(parts) | Predicate::Or(parts) => {
                parts.iter().find_map(Self::uncontained)
            }
            Predicate::Not(inner) => inner.uncontained(),
            Predicate::Related(rp) => rp.uncontained,
        }
    }

    /// Every column of `E` this predicate reads; a relation reads the related
    /// entity's.
    fn columns(&self, out: &mut Vec<E::Column>) {
        match self {
            Predicate::Always | Predicate::Deny | Predicate::Related(_) => {}
            Predicate::Eq(col, _)
            | Predicate::In(col, _)
            | Predicate::Cmp(col, _, _)
            | Predicate::IsNull(col, _) => out.push(*col),
            Predicate::And(parts) | Predicate::Or(parts) => {
                parts.iter().for_each(|part| part.columns(out));
            }
            Predicate::Not(inner) => inner.columns(out),
        }
    }

    /// Whether `column` is read: compared, or the key a relation joins on.
    pub(crate) fn reads(&self, column: E::Column) -> bool {
        match self {
            Predicate::Always | Predicate::Deny => false,
            Predicate::Eq(col, _)
            | Predicate::In(col, _)
            | Predicate::Cmp(col, _, _)
            | Predicate::IsNull(col, _) => col.as_str() == column.as_str(),
            Predicate::And(parts) | Predicate::Or(parts) => {
                parts.iter().any(|part| part.reads(column))
            }
            Predicate::Not(inner) => inner.reads(column),
            Predicate::Related(related) => related.relation.from_col.contains(&column.into_iden()),
        }
    }

    /// Whether the values `set` gives say alone that it is not `TRUE` of a row holding them: a
    /// column it holds to a value, or to a list of them, is set to another. What it asks
    /// otherwise is the database's to say.
    pub(crate) fn excludes(&self, set: &dyn Fn(E::Column) -> Option<Value>) -> bool {
        let another = |column: E::Column, held: &[Value]| {
            set(column).is_some_and(|set| {
                !held.iter().any(|held| may_equal(column, &set, held)) && !is_cast(column, set)
            })
        };
        match self {
            Predicate::Eq(col, value) => another(*col, std::slice::from_ref(value)),
            Predicate::In(col, values) => another(*col, values),
            Predicate::And(parts) => parts.iter().any(|part| part.excludes(set)),
            Predicate::Or(parts) => parts.iter().all(|part| part.excludes(set)),
            _ => false,
        }
    }

    /// What this predicate is on `model`, as SQL would compute it from the row's
    /// columns. `invented` names the columns whose value the row was given
    /// rather than read, so a rule on one is undecided.
    pub(crate) fn decide(&self, model: &E::Model, invented: &dyn Fn(E::Column) -> bool) -> Truth {
        match self {
            Predicate::Always => Truth::True,
            // Fail-closed: a denied predicate accepts no row.
            Predicate::Deny => Truth::False,
            Predicate::Related(_) => Truth::Undecidable,
            Predicate::Eq(col, _)
            | Predicate::In(col, _)
            | Predicate::Cmp(col, _, _)
            | Predicate::IsNull(col, _)
                if invented(*col) =>
            {
                Truth::Undecidable
            }
            // sea-orm renders `eq` and `ne` against a `NULL` value as `IS NULL`
            // and `IS NOT NULL` (`ColumnTrait::eq`), never as `= NULL`.
            Predicate::Eq(col, value) if !value.is_some() => Truth::of(!model.get(*col).is_some()),
            Predicate::Cmp(col, CmpOp::Ne, value) if !value.is_some() => {
                Truth::of(model.get(*col).is_some())
            }
            Predicate::Eq(col, value) => compare(&model.get(*col), value, |a, b| Some(a == b)),
            Predicate::In(col, values) => one_of(&model.get(*col), values),
            Predicate::Cmp(col, op, value) => compare(&model.get(*col), value, |a, b| match op {
                // `Value: PartialEq`, so inequality needs no ordering.
                CmpOp::Ne => Some(a != b),
                CmpOp::Lt => value_ordering(a, b).map(Ordering::is_lt),
                CmpOp::Lte => value_ordering(a, b).map(Ordering::is_le),
                CmpOp::Gt => value_ordering(a, b).map(Ordering::is_gt),
                CmpOp::Gte => value_ordering(a, b).map(Ordering::is_ge),
            }),
            Predicate::IsNull(col, want_null) => Truth::of(model.get(*col).is_some() != *want_null),
            Predicate::And(parts) => Truth::all(parts.iter().map(|p| p.decide(model, invented))),
            Predicate::Or(parts) => Truth::any(parts.iter().map(|p| p.decide(model, invented))),
            Predicate::Not(inner) => inner.decide(model, invented).not(),
        }
    }
}

/// A [`when`](crate::RuleSpec::when) predicate with its entity erased, so a rule on
/// any [`Subject`](crate::Subject) carries one; lowered to SQL only when its rule materializes.
pub(crate) trait ErasedPredicate: Any + Send + Sync {
    /// Whether it holds the `Deny` a rejected relation leaves, at any depth.
    fn malformed(&self) -> bool;

    /// Whether it holds for every row by its shape, so it narrows nothing.
    fn is_always(&self) -> bool;

    /// Why a text it writes would not stay where the scope writes it, if one would not.
    fn uncontained(&self) -> Option<Uncontained>;

    fn condition(&self) -> Condition;

    /// Whether `other`, of the same condition, is on the same entity and pins the same columns:
    /// `is_null` renders as `eq` of a `NULL` does, and pins none.
    fn pins_as(&self, other: &dyn ErasedPredicate) -> bool;
}

impl<E> ErasedPredicate for Predicate<E>
where
    E: EntityTrait,
    E::Column: Send + Sync + 'static,
{
    fn malformed(&self) -> bool {
        Predicate::malformed(self)
    }

    fn is_always(&self) -> bool {
        self.holds_for_every_row()
    }

    fn uncontained(&self) -> Option<Uncontained> {
        Predicate::uncontained(self)
    }

    fn condition(&self) -> Condition {
        self.to_condition()
    }

    fn pins_as(&self, other: &dyn ErasedPredicate) -> bool {
        let read = |predicate: &Self| {
            let (mut pinned, mut constrained) = (Vec::new(), Vec::new());
            predicate.pins(&mut pinned, &mut constrained);
            let pinned = pinned
                .into_iter()
                .map(|(column, value)| (column.as_str(), value));
            let constrained = constrained.iter().map(IdenStatic::as_str);
            (pinned.collect::<Vec<_>>(), constrained.collect::<Vec<_>>())
        };
        let other: &dyn Any = other;
        other
            .downcast_ref::<Self>()
            .is_some_and(|other| read(self) == read(other))
    }
}

/// What a predicate is on one row, as far as the row shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Truth {
    /// SQL's `TRUE`: the filter admits the row.
    True,
    /// SQL's `FALSE`.
    False,
    /// SQL's `UNKNOWN`, from a comparison with `NULL`: the filter admits the
    /// row neither under it nor under its negation.
    Unknown,
    /// The row cannot show it: a relation, an invented column, or two value
    /// types only the database compares.
    Undecidable,
}

impl Truth {
    fn of(holds: bool) -> Self {
        if holds { Truth::True } else { Truth::False }
    }

    fn not(self) -> Self {
        match self {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
            other => other,
        }
    }

    /// SQL's `AND`: one `FALSE` decides it whatever the others are.
    pub(crate) fn all(parts: impl Iterator<Item = Truth>) -> Self {
        let mut out = Truth::True;
        for part in parts {
            match part {
                Truth::False => return Truth::False,
                Truth::Undecidable => out = Truth::Undecidable,
                Truth::Unknown if out == Truth::True => out = Truth::Unknown,
                _ => {}
            }
        }
        out
    }

    /// SQL's `OR`: one `TRUE` decides it whatever the others are.
    fn any(parts: impl Iterator<Item = Truth>) -> Self {
        let mut out = Truth::False;
        for part in parts {
            match part {
                Truth::True => return Truth::True,
                Truth::Undecidable => out = Truth::Undecidable,
                Truth::Unknown if out == Truth::False => out = Truth::Unknown,
                _ => {}
            }
        }
        out
    }
}

/// The `invented` of a row read whole: every column holds what was read.
pub(crate) fn nothing_invented<C>(_column: C) -> bool {
    false
}

/// SQL's verdict on `actual <op> bound` for a bound the SQL side binds as a
/// value: `UNKNOWN` with a `NULL` operand, and undecided across two value
/// types, or where `test` cannot order the two.
fn compare(
    actual: &Value,
    bound: &Value,
    test: impl FnOnce(&Value, &Value) -> Option<bool>,
) -> Truth {
    if !actual.is_some() || !bound.is_some() {
        return Truth::Unknown;
    }
    if std::mem::discriminant(actual) != std::mem::discriminant(bound) {
        return Truth::Undecidable;
    }
    test(actual, bound).map_or(Truth::Undecidable, Truth::of)
}

/// SQL's `actual IN (values)`: an empty list matches nothing, and a list that
/// misses the value but holds a `NULL` is `UNKNOWN`.
fn one_of(actual: &Value, values: &[Value]) -> Truth {
    Truth::any(
        values
            .iter()
            .map(|value| compare(actual, value, |a, b| Some(a == b))),
    )
}

/// Whether `column` casts what it is written, so its type compares what Rust does not see.
fn is_cast<C: ColumnTrait>(column: C, value: Value) -> bool {
    let value = Expr::val(value);
    column.save_as(value.clone()) != column.save_enum_as(value)
}

/// Whether the database may hold `column`, set to `set`, equal to `held`: whatever an integer's
/// width, and whatever a text's collation but for those the decision names
/// (`.claude/decisions/field-grant-limits-a-write.md`). An enum's labels have no collation.
fn may_equal<C: ColumnTrait>(column: C, set: &Value, held: &Value) -> bool {
    if !set.is_some() || !held.is_some() {
        return set.is_some() == held.is_some();
    }
    match (set, held) {
        (Value::Bool(set), Value::Bool(held)) => set == held,
        (Value::Uuid(set), Value::Uuid(held)) => set == held,
        (Value::Bytes(set), Value::Bytes(held)) => set == held,
        _ => match (integer(set), integer(held), text(set), text(held)) {
            (Some(set), Some(held), ..) => set == held,
            (.., Some(set), Some(held)) if is_enum(column) => set == held,
            (.., Some(set), Some(held)) => may_collate(set, held),
            _ => true,
        },
    }
}

/// Whether `column` is an enum of the database's own, whose value its entity may send as a text.
fn is_enum<C: ColumnTrait>(column: C) -> bool {
    matches!(column.def().get_column_type(), ColumnType::Enum { .. })
}

fn integer(value: &Value) -> Option<i128> {
    match value {
        Value::TinyInt(value) => value.map(i128::from),
        Value::SmallInt(value) => value.map(i128::from),
        Value::Int(value) => value.map(i128::from),
        Value::BigInt(value) => value.map(i128::from),
        Value::TinyUnsigned(value) => value.map(i128::from),
        Value::SmallUnsigned(value) => value.map(i128::from),
        Value::Unsigned(value) => value.map(i128::from),
        Value::BigUnsigned(value) => value.map(i128::from),
        _ => None,
    }
}

fn text(value: &Value) -> Option<&str> {
    match value {
        Value::String(value) => value.as_deref(),
        Value::Enum(OptionEnum::Some(label)) => Some(&label.value),
        _ => None,
    }
}

/// Whether a collation may hold two texts equal. A nondeterministic one ignores case, accents
/// or punctuation, and a `char(n)` its trailing spaces: ASCII letters and digits tell two apart,
/// but for what [`told_apart_by`] folds.
fn may_collate(set: &str, held: &str) -> bool {
    let alike = |numeric| told_apart_by(set, numeric).eq(told_apart_by(held, numeric));
    !set.is_ascii() || !held.is_ascii() || alike(false) || alike(true)
}

/// The letters and digits of an ASCII `text`, `y` as the `i` a Lithuanian collation reads and `w`
/// as the `v` a traditional Swedish one does. A `numeric` one reads each run of digits as a
/// number, so its leading zeros are dropped.
fn told_apart_by(text: &str, numeric: bool) -> impl Iterator<Item = u8> {
    let next = text.bytes().skip(1).chain(std::iter::once(b' '));
    let mut leads = true;
    text.bytes().zip(next).filter_map(move |(byte, next)| {
        let leading = leads && byte == b'0' && next.is_ascii_digit();
        leads = leading || !byte.is_ascii_digit();
        let told = byte.is_ascii_alphanumeric() && !(numeric && leading);
        told.then(|| match byte.to_ascii_lowercase() {
            b'y' => b'i',
            b'w' => b'v',
            byte => byte,
        })
    })
}

/// Order two [`Value`]s of the same variant (`Value` is not `PartialOrd`);
/// `None` for a variant it cannot order, which leaves the comparison undecided.
fn value_ordering(a: &Value, b: &Value) -> Option<Ordering> {
    use Value::*;
    match (a, b) {
        (Bool(Some(x)), Bool(Some(y))) => x.partial_cmp(y),
        (TinyInt(Some(x)), TinyInt(Some(y))) => x.partial_cmp(y),
        (SmallInt(Some(x)), SmallInt(Some(y))) => x.partial_cmp(y),
        (Int(Some(x)), Int(Some(y))) => x.partial_cmp(y),
        (BigInt(Some(x)), BigInt(Some(y))) => x.partial_cmp(y),
        (TinyUnsigned(Some(x)), TinyUnsigned(Some(y))) => x.partial_cmp(y),
        (SmallUnsigned(Some(x)), SmallUnsigned(Some(y))) => x.partial_cmp(y),
        (Unsigned(Some(x)), Unsigned(Some(y))) => x.partial_cmp(y),
        (BigUnsigned(Some(x)), BigUnsigned(Some(y))) => x.partial_cmp(y),
        (Float(Some(x)), Float(Some(y))) => x.partial_cmp(y),
        (Double(Some(x)), Double(Some(y))) => x.partial_cmp(y),
        (String(Some(x)), String(Some(y))) => x.partial_cmp(y),
        (Char(Some(x)), Char(Some(y))) => x.partial_cmp(y),
        (Uuid(Some(x)), Uuid(Some(y))) => x.partial_cmp(y),
        (ChronoDate(Some(x)), ChronoDate(Some(y))) => x.partial_cmp(y),
        (ChronoTime(Some(x)), ChronoTime(Some(y))) => x.partial_cmp(y),
        (ChronoDateTime(Some(x)), ChronoDateTime(Some(y))) => x.partial_cmp(y),
        (ChronoDateTimeUtc(Some(x)), ChronoDateTimeUtc(Some(y))) => x.partial_cmp(y),
        (ChronoDateTimeLocal(Some(x)), ChronoDateTimeLocal(Some(y))) => x.partial_cmp(y),
        (ChronoDateTimeWithTimeZone(Some(x)), ChronoDateTimeWithTimeZone(Some(y))) => {
            x.partial_cmp(y)
        }
        _ => None,
    }
}

/// Handed to a rule's `when(|p| …)` closure so the condition reads
/// `p.eq(Column::OrgId, actor.org_id)`.
pub struct PredicateBuilder<E>(PhantomData<fn() -> E>);

impl<E: EntityTrait> PredicateBuilder<E> {
    pub(crate) fn new() -> Self {
        PredicateBuilder(PhantomData)
    }

    /// `column = value`.
    pub fn eq(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Eq(column, value.into())
    }

    /// `column IN (values)`.
    pub fn is_in<V: Into<Value>>(
        &self,
        column: E::Column,
        values: impl IntoIterator<Item = V>,
    ) -> Predicate<E> {
        Predicate::In(column, values.into_iter().map(Into::into).collect())
    }

    /// `column <> value`.
    pub fn ne(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Cmp(column, CmpOp::Ne, value.into())
    }

    /// `column < value`.
    pub fn lt(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Cmp(column, CmpOp::Lt, value.into())
    }

    /// `column <= value`.
    pub fn lte(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Cmp(column, CmpOp::Lte, value.into())
    }

    /// `column > value`.
    pub fn gt(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Cmp(column, CmpOp::Gt, value.into())
    }

    /// `column >= value`.
    pub fn gte(&self, column: E::Column, value: impl Into<Value>) -> Predicate<E> {
        Predicate::Cmp(column, CmpOp::Gte, value.into())
    }

    /// `col IS NULL`.
    pub fn is_null(&self, column: E::Column) -> Predicate<E> {
        Predicate::IsNull(column, true)
    }

    /// `col IS NOT NULL`.
    pub fn is_not_null(&self, column: E::Column) -> Predicate<E> {
        Predicate::IsNull(column, false)
    }

    /// Conjunction — matches when every `part` matches.
    pub fn all(&self, parts: impl IntoIterator<Item = Predicate<E>>) -> Predicate<E> {
        Predicate::And(parts.into_iter().collect())
    }

    /// Disjunction — matches when any `part` matches.
    pub fn any(&self, parts: impl IntoIterator<Item = Predicate<E>>) -> Predicate<E> {
        Predicate::Or(parts.into_iter().collect())
    }

    /// Negate `inner`.
    pub fn not(&self, inner: Predicate<E>) -> Predicate<E> {
        Predicate::Not(Box::new(inner))
    }

    /// Scope `E` by a condition on a related entity `R`, reached via `relation`
    /// (a variant of `E`'s SeaORM `Relation` enum). The closure builds the
    /// sub-condition using `R`'s own typed columns.
    ///
    /// ```
    /// # use nest_rs_authz::{AbilityBuilder, Action};
    /// # use sea_orm::{DatabaseBackend, EntityTrait, QueryFilter, QueryTrait};
    /// # mod conversation {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "conversations")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #         pub org_id: i32,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {}
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # mod message {
    /// #     use sea_orm::entity::prelude::*;
    /// #     #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    /// #     #[sea_orm(table_name = "messages")]
    /// #     pub struct Model {
    /// #         #[sea_orm(primary_key)]
    /// #         pub id: i32,
    /// #         pub conversation_id: i32,
    /// #     }
    /// #     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    /// #     pub enum Relation {
    /// #         #[sea_orm(
    /// #             belongs_to = "super::conversation::Entity",
    /// #             from = "Column::ConversationId",
    /// #             to = "super::conversation::Column::Id"
    /// #         )]
    /// #         Conversation,
    /// #     }
    /// #     impl ActiveModelBehavior for ActiveModel {}
    /// # }
    /// # fn main() -> Result<(), nest_rs_authz::MalformedRuleError> {
    /// # let org_id = 7;
    /// # let mut ab = AbilityBuilder::new();
    /// // `message` has no `org_id`; its tenant is the parent conversation's.
    /// ab.can(Action::Read, message::Entity).when(|p| {
    ///     p.related::<conversation::Entity, _>(
    ///         message::Relation::Conversation,
    ///         |c| c.eq(conversation::Column::OrgId, org_id),
    ///     )
    /// });
    /// # let ability = ab.build()?;
    ///
    /// let sql = message::Entity::find()
    ///     .filter(ability.condition_for::<message::Entity>(Action::Read))
    ///     .build(DatabaseBackend::Postgres)
    ///     .to_string();
    /// assert!(sql.ends_with(
    ///     r#"WHERE "messages"."conversation_id" IN (SELECT "conversations"."id" FROM "conversations" WHERE "conversations"."org_id" = 7)"#
    /// ));
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// A relation not pointing at `R`, or a composite key, logs an `error!` and
    /// returns [`Predicate::Deny`], which fails
    /// [`AbilityBuilder::build`](crate::AbilityBuilder::build). A relation's
    /// `on_condition` whose text, read alone, would not stay one operand — closing a
    /// parenthesis, a string or an identifier it did not open, leaving one open, or
    /// holding a comment — fails it too, as the rule holding it commits.
    pub fn related<R, F>(&self, relation: E::Relation, build: F) -> Predicate<E>
    where
        R: EntityTrait,
        F: FnOnce(PredicateBuilder<R>) -> Predicate<R>,
    {
        let def = relation.def();
        let expected = R::default().table_ref();
        if def.to_tbl.sea_orm_table() != expected.sea_orm_table() {
            tracing::error!(
                target: crate::TARGET,
                related = R::default().table_name(),
                reason = "relation_table_mismatch",
                "invalid ability relation predicate — denying all rows",
            );
            return Predicate::Deny;
        }
        if def.from_col.arity() != 1 || def.to_col.arity() != 1 {
            tracing::error!(
                target: crate::TARGET,
                related = R::default().table_name(),
                reason = "composite_key",
                "invalid ability relation predicate — denying all rows",
            );
            return Predicate::Deny;
        }
        let sub = build(PredicateBuilder::<R>::new());
        let on = def.on_condition.as_ref().map(|on| {
            Expr::from(on(
                def.from_tbl.sea_orm_table().clone(),
                def.to_tbl.sea_orm_table().clone(),
            ))
        });
        let uncontained = sub
            .uncontained()
            .or_else(|| on.as_ref().and_then(|on| contained_text(on).err()));
        Predicate::Related(Box::new(RelatedPredicate {
            relation: def,
            sub_condition: sub.to_condition(),
            on: on.map(|on| Expr::tuple([on])),
            malformed: sub.malformed(),
            uncontained,
        }))
    }
}

#[cfg(test)]
mod tests {
    use sea_orm::{DatabaseBackend, EntityTrait, QueryFilter, QueryTrait};

    use super::*;

    mod widget {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "widgets")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
            pub name: String,
            // Nullable column so `IsNull` and `Cmp`-on-NULL have something to bite on.
            pub tag: Option<String>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    fn model(id: i32, org: i32, name: &str) -> widget::Model {
        widget::Model {
            id,
            org_id: org,
            name: name.into(),
            tag: None,
        }
    }

    fn tagged(id: i32, org: i32, name: &str, tag: Option<&str>) -> widget::Model {
        widget::Model {
            id,
            org_id: org,
            name: name.into(),
            tag: tag.map(Into::into),
        }
    }

    // `child` belongs_to `parent`; the tenant key lives only on the parent.
    mod parent {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "parents")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub org_id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    mod child {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "children")]
        pub(super) struct Model {
            #[sea_orm(primary_key)]
            pub id: i32,
            pub parent_id: i32,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {
            #[sea_orm(
                belongs_to = "super::parent::Entity",
                from = "Column::ParentId",
                to = "super::parent::Column::Id"
            )]
            Parent,
        }

        impl ActiveModelBehavior for ActiveModel {}
    }

    fn child_sql(p: &Predicate<child::Entity>) -> String {
        child::Entity::find()
            .filter(p.to_condition())
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    fn sql(p: &Predicate<widget::Entity>) -> String {
        widget::Entity::find()
            .filter(p.to_condition())
            .build(DatabaseBackend::Postgres)
            .to_string()
    }

    fn b() -> PredicateBuilder<widget::Entity> {
        PredicateBuilder::new()
    }

    #[test]
    fn always_matches_every_row_in_memory_and_renders_unconstrained_sql() {
        let p: Predicate<widget::Entity> = Predicate::Always;
        assert!(p.matches(&model(1, 7, "a")));
        assert!(p.matches(&model(99, 0, "")));
        let s = sql(&p);
        assert!(!s.contains("1 = 0"), "Always must not constrain: {s}");
    }

    #[test]
    fn eq_filters_by_column_value_in_memory_and_sql() {
        let p = b().eq(widget::Column::OrgId, 7);
        assert!(p.matches(&model(1, 7, "a")));
        assert!(!p.matches(&model(1, 8, "a")));
        let s = sql(&p);
        assert!(s.contains("org_id"), "Eq must mention column: {s}");
    }

    #[test]
    fn is_in_admits_any_listed_value() {
        let p = b().is_in(widget::Column::Id, [1i32, 2, 3]);
        assert!(p.matches(&model(1, 7, "a")));
        assert!(p.matches(&model(3, 7, "a")));
        assert!(!p.matches(&model(4, 7, "a")));
        let s = sql(&p);
        assert!(s.contains(" IN "), "is_in must compile to SQL IN: {s}");
    }

    #[test]
    fn is_in_with_empty_list_matches_nothing_in_memory() {
        // SeaORM's empty `IS IN ()` renders to a falsy condition; the in-memory
        // check returns false to match.
        let p: Predicate<widget::Entity> = b().is_in(widget::Column::Id, Vec::<i32>::new());
        assert!(!p.matches(&model(1, 7, "a")));
    }

    #[test]
    fn and_requires_every_part_to_match() {
        let p = b().all([
            b().eq(widget::Column::OrgId, 7),
            b().eq(widget::Column::Name, "ada"),
        ]);
        assert!(p.matches(&model(1, 7, "ada")));
        assert!(!p.matches(&model(1, 7, "bob")));
        assert!(!p.matches(&model(1, 8, "ada")));
    }

    #[test]
    fn empty_and_is_vacuously_true() {
        // `all([])` mirrors `Always` — folds to `Condition::all()`.
        let p: Predicate<widget::Entity> = b().all(Vec::new());
        assert!(p.matches(&model(1, 7, "a")));
    }

    /// What every row satisfies whatever its columns hold, read off the shape:
    /// each such predicate matches in memory too, and any shape reading a
    /// column, or `NULL`'s third value, is not one.
    #[test]
    fn a_shape_holds_for_every_row_only_when_no_column_can_decide_it() {
        let every_row = [
            Predicate::Always,
            b().all([]),
            b().all([b().all([]), Predicate::Always]),
            b().any([b().eq(widget::Column::OrgId, 7), b().all([])]),
            b().not(b().any([])),
            b().not(b().all([b().eq(widget::Column::OrgId, 7), b().any([])])),
        ];
        for p in &every_row {
            assert!(p.holds_for_every_row(), "{}", sql(p));
            assert!(p.matches(&model(1, 7, "a")) && p.matches(&model(2, 9, "b")));
        }

        let some_rows = [
            b().eq(widget::Column::OrgId, 7),
            b().is_null(widget::Column::Tag),
            b().is_in(widget::Column::OrgId, Vec::<i32>::new()),
            b().any([]),
            b().not(Predicate::Always),
            b().not(b().eq(widget::Column::OrgId, 7)),
            b().all([b().all([]), b().eq(widget::Column::OrgId, 7)]),
            b().not(b().not(b().eq(widget::Column::Tag, "x"))),
        ];
        for p in &some_rows {
            assert!(!p.holds_for_every_row(), "{}", sql(p));
        }
    }

    #[test]
    fn or_requires_one_part_to_match() {
        let p = b().any([
            b().eq(widget::Column::OrgId, 7),
            b().eq(widget::Column::Name, "ada"),
        ]);
        assert!(p.matches(&model(1, 7, "bob")));
        assert!(p.matches(&model(1, 9, "ada")));
        assert!(!p.matches(&model(1, 9, "bob")));
    }

    #[test]
    fn empty_or_matches_nothing() {
        // `any([])` folds to `Condition::any()` — SQL FALSE.
        let p: Predicate<widget::Entity> = b().any(Vec::new());
        assert!(!p.matches(&model(1, 7, "a")));
    }

    #[test]
    fn not_inverts_membership() {
        let inner = b().eq(widget::Column::OrgId, 7);
        let p = b().not(inner);
        assert!(!p.matches(&model(1, 7, "a")));
        assert!(p.matches(&model(1, 8, "a")));
        let s = sql(&p);
        assert!(s.to_uppercase().contains("NOT"), "NOT must appear: {s}");
    }

    #[test]
    fn double_negation_is_idempotent_in_memory() {
        let inner = b().eq(widget::Column::Id, 42);
        let p = b().not(b().not(inner));
        assert!(p.matches(&model(42, 7, "a")));
        assert!(!p.matches(&model(43, 7, "a")));
    }

    #[test]
    fn nested_and_or_compose_as_expected() {
        // (org = 7 AND name = "ada") OR id = 999
        let p = b().any([
            b().all([
                b().eq(widget::Column::OrgId, 7),
                b().eq(widget::Column::Name, "ada"),
            ]),
            b().eq(widget::Column::Id, 999),
        ]);
        assert!(p.matches(&model(1, 7, "ada")));
        assert!(p.matches(&model(999, 0, "anyone")));
        assert!(!p.matches(&model(1, 7, "bob")));
        assert!(!p.matches(&model(998, 8, "ada")));
    }

    #[test]
    fn ne_excludes_the_bound_value_in_memory_and_sql() {
        let p = b().ne(widget::Column::OrgId, 7);
        assert!(!p.matches(&model(1, 7, "a")));
        assert!(p.matches(&model(1, 8, "a")));
        let s = sql(&p);
        assert!(s.contains("org_id"), "Ne must mention column: {s}");
        assert!(s.contains("<>"), "Ne must compile to SQL <>: {s}");
    }

    #[test]
    fn lt_and_lte_order_by_column_value() {
        let lt = b().lt(widget::Column::OrgId, 5);
        assert!(lt.matches(&model(1, 4, "a")));
        assert!(!lt.matches(&model(1, 5, "a")));
        assert!(!lt.matches(&model(1, 6, "a")));
        assert!(sql(&lt).contains('<'), "Lt renders <: {}", sql(&lt));

        let lte = b().lte(widget::Column::OrgId, 5);
        assert!(lte.matches(&model(1, 4, "a")));
        assert!(lte.matches(&model(1, 5, "a")));
        assert!(!lte.matches(&model(1, 6, "a")));
        assert!(sql(&lte).contains("<="), "Lte renders <=: {}", sql(&lte));
    }

    #[test]
    fn gt_and_gte_order_by_column_value() {
        let gt = b().gt(widget::Column::OrgId, 5);
        assert!(!gt.matches(&model(1, 5, "a")));
        assert!(gt.matches(&model(1, 6, "a")));
        assert!(sql(&gt).contains('>'), "Gt renders >: {}", sql(&gt));

        let gte = b().gte(widget::Column::OrgId, 5);
        assert!(gte.matches(&model(1, 5, "a")));
        assert!(!gte.matches(&model(1, 4, "a")));
        assert!(sql(&gte).contains(">="), "Gte renders >=: {}", sql(&gte));
    }

    #[test]
    fn ordered_cmp_on_a_null_column_fails_closed() {
        let p = b().lt(widget::Column::Tag, "m");
        assert!(!p.matches(&tagged(1, 7, "a", None)));
        assert!(p.matches(&tagged(1, 7, "a", Some("abc"))));
        assert!(!p.matches(&tagged(1, 7, "a", Some("zzz"))));
    }

    #[test]
    fn is_null_matches_absent_values_in_memory_and_sql() {
        let p = b().is_null(widget::Column::Tag);
        assert!(p.matches(&tagged(1, 7, "a", None)));
        assert!(!p.matches(&tagged(1, 7, "a", Some("x"))));
        let s = sql(&p);
        assert!(s.contains("tag"), "IsNull must mention column: {s}");
        assert!(
            s.to_uppercase().contains("IS NULL"),
            "IsNull must render IS NULL: {s}"
        );
    }

    #[test]
    fn is_not_null_matches_present_values_in_memory_and_sql() {
        let p = b().is_not_null(widget::Column::Tag);
        assert!(p.matches(&tagged(1, 7, "a", Some("x"))));
        assert!(!p.matches(&tagged(1, 7, "a", None)));
        let s = sql(&p);
        assert!(
            s.to_uppercase().contains("IS NOT NULL"),
            "IsNull(false) must render IS NOT NULL: {s}"
        );
    }

    #[test]
    fn related_belongs_to_lowers_to_in_subquery() {
        // `child` scoped by `parent.org_id` (child has no org_id column).
        let p = PredicateBuilder::<child::Entity>::new()
            .related::<parent::Entity, _>(child::Relation::Parent, |c| {
                c.eq(parent::Column::OrgId, 7)
            });
        let s = child_sql(&p);
        assert!(
            s.contains("IN (SELECT"),
            "belongs_to must lower to an IN subquery: {s}"
        );
        assert!(
            s.contains("parents"),
            "subquery must select from the parent table: {s}"
        );
        assert!(
            s.contains("org_id"),
            "subquery must filter the parent's column: {s}"
        );
        assert!(
            s.contains("parent_id"),
            "outer query must constrain the child FK: {s}"
        );
    }

    #[test]
    fn a_relation_is_left_to_sql() {
        let p = PredicateBuilder::<child::Entity>::new()
            .related::<parent::Entity, _>(child::Relation::Parent, |c| {
                c.eq(parent::Column::OrgId, 7)
            });
        let row = child::Model {
            id: 1,
            parent_id: 99,
        };
        assert_eq!(p.decide(&row, &nothing_invented), Truth::Undecidable);
        assert!(!p.matches(&row), "a row shows nothing of its parent");
    }

    #[test]
    fn a_rule_on_an_invented_column_is_undecided() {
        let invented = |col: widget::Column| matches!(col, widget::Column::Tag);
        let row = tagged(1, 7, "a", Some("x"));
        for p in [
            b().eq(widget::Column::Tag, "x"),
            b().is_in(widget::Column::Tag, ["x"]),
            b().ne(widget::Column::Tag, "y"),
            b().gte(widget::Column::Tag, "a"),
            b().is_not_null(widget::Column::Tag),
        ] {
            assert_eq!(p.decide(&row, &invented), Truth::Undecidable);
            assert_eq!(
                p.decide(&row, &nothing_invented),
                Truth::True,
                "read, it is decided"
            );
        }
        assert_eq!(
            b().eq(widget::Column::OrgId, 7).decide(&row, &invented),
            Truth::True,
            "a column the row was not given stays decided",
        );
    }

    #[test]
    fn an_undecided_part_decides_only_what_the_others_leave_open() {
        let undecided = || PredicateBuilder::<widget::Entity>::new().is_null(widget::Column::Tag);
        let invented = |col: widget::Column| matches!(col, widget::Column::Tag);
        let row = model(1, 7, "a");
        let decide = |p: Predicate<widget::Entity>| p.decide(&row, &invented);

        assert_eq!(decide(undecided()), Truth::Undecidable);
        assert_eq!(
            decide(b().all([b().eq(widget::Column::OrgId, 8), undecided()])),
            Truth::False,
        );
        assert_eq!(
            decide(b().all([b().eq(widget::Column::OrgId, 7), undecided()])),
            Truth::Undecidable,
        );
        assert_eq!(
            decide(b().any([b().eq(widget::Column::OrgId, 7), undecided()])),
            Truth::True,
        );
        assert_eq!(
            decide(b().any([b().eq(widget::Column::OrgId, 8), undecided()])),
            Truth::Undecidable,
        );
        assert_eq!(decide(b().not(undecided())), Truth::Undecidable);
    }

    /// SQL's `tag <> 'x'` and `NOT (tag < 'm')` are `UNKNOWN` on a `NULL` tag,
    /// and its filter admits neither row.
    #[test]
    fn a_comparison_with_null_is_unknown_and_so_is_its_negation() {
        let row = tagged(1, 7, "a", None);
        for p in [
            b().ne(widget::Column::Tag, "x"),
            b().not(b().lt(widget::Column::Tag, "m")),
            b().not(b().eq(widget::Column::Tag, "x")),
        ] {
            assert_eq!(p.decide(&row, &nothing_invented), Truth::Unknown);
            assert!(!p.matches(&row));
        }
        assert_eq!(
            b().any([
                b().ne(widget::Column::Tag, "x"),
                b().eq(widget::Column::OrgId, 7)
            ])
            .decide(&row, &nothing_invented),
            Truth::True,
        );
    }

    /// sea-orm renders `eq(col, None)` as `IS NULL` and `ne(col, None)` as
    /// `IS NOT NULL`, which the row decides, negated or not.
    #[test]
    fn an_eq_or_ne_against_null_is_a_nullness_test() {
        let eq = || b().eq(widget::Column::Tag, None::<String>);
        let ne = || b().ne(widget::Column::Tag, None::<String>);
        assert!(sql(&eq()).contains(r#""tag" IS NULL"#), "{}", sql(&eq()));
        assert!(
            sql(&ne()).contains(r#""tag" IS NOT NULL"#),
            "{}",
            sql(&ne())
        );

        let untagged = tagged(1, 7, "a", None);
        let labelled = tagged(2, 7, "a", Some("x"));
        let decide =
            |p: Predicate<widget::Entity>, row: &widget::Model| p.decide(row, &nothing_invented);
        assert_eq!(decide(eq(), &untagged), Truth::True);
        assert_eq!(decide(eq(), &labelled), Truth::False);
        assert_eq!(decide(ne(), &untagged), Truth::False);
        assert_eq!(decide(ne(), &labelled), Truth::True);
        assert_eq!(decide(b().not(eq()), &labelled), Truth::True);
        assert_eq!(decide(b().not(ne()), &untagged), Truth::True);
        assert!(eq().matches(&untagged) && ne().matches(&labelled));
    }

    /// Only `eq` and `ne` turn a `NULL` value into a nullness test; an ordering
    /// against one compares with `NULL`.
    #[test]
    fn an_ordering_against_null_stays_unknown() {
        let row = tagged(1, 7, "a", Some("x"));
        assert!(sql(&b().lt(widget::Column::Tag, None::<String>)).contains(r#""tag" < NULL"#));
        for p in [
            b().lt(widget::Column::Tag, None::<String>),
            b().not(b().gte(widget::Column::Tag, None::<String>)),
        ] {
            assert_eq!(p.decide(&row, &nothing_invented), Truth::Unknown);
        }
    }

    /// A row cannot show a relation, nor its negation; its own columns still
    /// decide what they can around one.
    #[test]
    fn a_relation_is_undecided_and_the_rows_columns_decide_around_it() {
        let p = || PredicateBuilder::<child::Entity>::new();
        let in_org = || {
            p().related::<parent::Entity, _>(child::Relation::Parent, |c| {
                c.eq(parent::Column::OrgId, 7)
            })
        };
        let row = child::Model {
            id: 1,
            parent_id: 99,
        };
        let decide = |p: Predicate<child::Entity>| p.decide(&row, &nothing_invented);
        assert_eq!(decide(in_org()), Truth::Undecidable);
        assert_eq!(decide(p().not(in_org())), Truth::Undecidable);
        assert_eq!(
            decide(p().all([p().eq(child::Column::Id, 2), in_org()])),
            Truth::False
        );
        assert_eq!(
            decide(p().any([p().eq(child::Column::Id, 1), in_org()])),
            Truth::True
        );
    }

    #[test]
    fn a_list_holding_null_misses_as_unknown() {
        let p = b().is_in(widget::Column::Tag, [Some("a"), None]);
        assert_eq!(
            p.decide(&tagged(1, 7, "a", Some("a")), &nothing_invented),
            Truth::True
        );
        assert_eq!(
            p.decide(&tagged(1, 7, "a", Some("b")), &nothing_invented),
            Truth::Unknown
        );
        assert_eq!(
            b().not(p)
                .decide(&tagged(1, 7, "a", Some("b")), &nothing_invented),
            Truth::Unknown,
        );
    }

    /// What an equality and a list say of `set`, held to `held`, and whether either excludes it.
    #[track_caller]
    fn assert_excluded(set: impl Into<Value>, held: impl Into<Value>, excluded: bool) {
        let (set, held) = (set.into(), held.into());
        let given = |_| Some(set.clone());
        let column = widget::Column::Tag;
        let equal = Predicate::<widget::Entity>::Eq(column, held.clone());
        assert_eq!(equal.excludes(&given), excluded, "{set:?} = {held:?}");
        let listed = Predicate::<widget::Entity>::In(column, vec![held.clone()]);
        assert_eq!(listed.excludes(&given), excluded, "{set:?} in {held:?}");
    }

    /// Sent, a value the database holds equal is a write it keeps: excluded, it would be refused.
    #[test]
    fn a_value_is_another_where_its_column_tells_the_two_apart() {
        let (mine, theirs) = (uuid(1), uuid(2));
        assert_excluded(2, 1, true);
        assert_excluded(2_i64, 1, true);
        assert_excluded(2_u32, 1_i16, true);
        assert_excluded(1_i64, 1, false);
        assert_excluded(theirs.clone(), mine.clone(), true);
        assert_excluded(mine.clone(), mine, false);
        assert_excluded(true, false, true);
        assert_excluded("globex", "acme", true);
        assert_excluded("globex", label("acme"), true);
        assert_excluded(label("sent"), label("draft"), true);
        assert_excluded(label("draft"), label("draft"), false);
        assert_excluded(None::<i32>, 1, true);
        assert_excluded(1, None::<i32>, true);
        assert_excluded(None::<i32>, None::<i32>, false);

        assert_excluded(vec![2_u8], vec![1_u8], true);
        assert_excluded(vec![1_u8], vec![1_u8], false);

        for alike in ["ACME", "ac-me", "acme  ", "acmé"] {
            assert_excluded(alike, "acme", false);
        }
        // A numeric collation reads each run of digits as a number, a Lithuanian one `y` as `i`,
        // a traditional Swedish one `w` as `v`.
        for (set, held, another) in [
            ("team01", "team1", false),
            ("team1", "team001", false),
            ("t0", "t00", false),
            ("t0", "t", true),
            ("1-01", "1-1", false),
            ("1-01", "101", false),
            ("org1", "org10", true),
            ("org10", "org010", false),
            ("Vyta", "vita", false),
            ("wasa", "vasa", false),
            ("WA", "VA", false),
        ] {
            assert_excluded(set, held, another);
        }
        // A column may round what it is given, and Rust reads no text as another type.
        assert_excluded(1.5, 1.25, false);
        assert_excluded("1", 2, false);
        assert_excluded(theirs, "acme", false);
    }

    fn label(value: &str) -> Value {
        let label = sea_orm::sea_query::Enum {
            type_name: "status".into(),
            value: value.to_owned().into(),
        };
        Value::Enum(OptionEnum::Some(Box::new(label)))
    }

    /// PostgreSQL compares an enum's labels by identity, whichever way the entity sends one.
    #[test]
    fn two_labels_of_an_enum_column_are_told_apart_exactly() {
        #[expect(
            clippy::disallowed_types,
            clippy::disallowed_methods,
            reason = "the shape under test: `rs_type = \"Enum\"` expands to a type name"
        )]
        mod office {
            use sea_orm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, EnumIter, DeriveActiveEnum)]
            #[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "us_state")]
            pub(super) enum AsText {
                #[sea_orm(string_value = "WA")]
                Wa,
            }

            #[derive(Clone, Debug, PartialEq, EnumIter, DeriveActiveEnum)]
            #[sea_orm(rs_type = "Enum", db_type = "Enum", enum_name = "us_state")]
            pub(super) enum AsLabel {
                #[sea_orm(string_value = "WA")]
                Wa,
            }

            #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
            #[sea_orm(table_name = "offices")]
            pub(super) struct Model {
                #[sea_orm(primary_key)]
                pub id: i32,
                pub text: AsText,
                pub label: Option<AsLabel>,
            }

            #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
            pub(super) enum Relation {}

            impl ActiveModelBehavior for ActiveModel {}
        }
        use office::Column::{Label, Text};

        assert_eq!(Value::from(office::AsText::Wa), Value::from("WA"));
        let sent = Value::from(office::AsLabel::Wa);
        assert_eq!(text(&sent), Some("WA"));
        assert!(matches!(sent, Value::Enum(_)));

        let as_text = |value: &str| Value::from(value);
        for (column, value) in [(Text, as_text as fn(&str) -> Value), (Label, label)] {
            for (set, held, another) in [
                ("WA", "VA", true),
                ("NY", "NI", true),
                ("eu-1", "eu1", true),
                ("a01", "a1", true),
                ("A", "a", true),
                ("é", "e", true),
                ("VA", "VA", false),
            ] {
                let rule = PredicateBuilder::<office::Entity>::new().eq(column, value(held));
                let excluded = rule.excludes(&|_| Some(value(set)));
                assert_eq!(excluded, another, "{column:?}: {set} = {held}");
            }
        }
    }

    fn uuid(number: u128) -> Value {
        sea_orm::prelude::Uuid::from_u128(number).into()
    }

    /// Of an `and` one part excludes, of an `or` every one, and what is neither an equality nor a
    /// list is the database's to say, as a column left unset is.
    #[test]
    fn a_rule_is_excluded_by_the_columns_it_holds_to_values() {
        use widget::Column::{Id, Name, OrgId, Tag};
        let excludes = |rule: Predicate<widget::Entity>| {
            rule.excludes(&|column| match column {
                OrgId => Some(2.into()),
                Name => Some("ada".into()),
                Id | Tag => None,
            })
        };
        let mine = || b().eq(OrgId, 1);
        let named = |name: &'static str| b().eq(Name, name);

        assert!(excludes(mine()));
        assert!(excludes(b().is_in(OrgId, [1, 3])));
        assert!(!excludes(b().is_in(OrgId, [1, 2])));
        assert!(excludes(b().is_in(OrgId, Vec::<i32>::new())));
        assert!(excludes(b().all([mine(), b().eq(Id, 7)])));
        assert!(!excludes(b().all([named("ada"), b().eq(Id, 7)])));
        assert!(excludes(b().any([mine(), named("bob")])));
        assert!(!excludes(b().any([mine(), named("ada")])));
        assert!(!excludes(b().any([mine(), b().eq(Id, 7)])));
        for said_otherwise in [
            b().not(b().eq(OrgId, 2)),
            b().lt(OrgId, 2),
            b().ne(OrgId, 2),
            b().eq(Tag, "x"),
            Predicate::Always,
        ] {
            assert!(!excludes(said_otherwise));
        }
    }

    /// `save_as` hands the column's type a text it may read in several ways.
    #[test]
    fn a_column_casting_what_it_is_written_excludes_nothing() {
        #[expect(
            clippy::disallowed_methods,
            reason = "the column under test: `save_as` expands to a cast"
        )]
        mod host {
            use sea_orm::entity::prelude::*;

            #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
            #[sea_orm(table_name = "hosts")]
            pub(super) struct Model {
                #[sea_orm(primary_key)]
                pub id: i32,
                #[sea_orm(select_as = "text", save_as = "inet")]
                pub address: String,
            }

            #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
            pub(super) enum Relation {}

            impl ActiveModelBehavior for ActiveModel {}
        }

        let held = PredicateBuilder::<host::Entity>::new().eq(host::Column::Address, "10.0.0.1");
        assert!(!held.excludes(&|_| Some("10.0.0.1/32".into())));
    }

    #[test]
    fn two_value_types_only_the_database_compares_are_undecided() {
        let row = model(1, 7, "a");
        assert_eq!(
            b().eq(widget::Column::OrgId, 7_i64)
                .decide(&row, &nothing_invented),
            Truth::Undecidable,
        );
        assert_eq!(
            b().not(b().eq(widget::Column::OrgId, 8_i64))
                .decide(&row, &nothing_invented),
            Truth::Undecidable,
            "negated, a guess would admit the row",
        );
    }

    /// `IN` alone in a `RETURNING` reads every parent of org 7 for the one row.
    #[test]
    fn a_row_written_looks_its_own_parent_up() {
        let p = PredicateBuilder::<child::Entity>::new()
            .related::<parent::Entity, _>(child::Relation::Parent, |c| {
                c.eq(parent::Column::OrgId, 7)
            });
        assert_eq!(
            asked(p.condition_of_written()),
            r#"EXISTS(SELECT 1 FROM "parents" WHERE "parents"."org_id" = 7 AND "parents"."id" = "children"."parent_id") IS TRUE OR ("children"."parent_id" <> "children"."parent_id" AND EXISTS(SELECT "parents"."id" FROM "parents" WHERE "parents"."org_id" = 7))"#,
        );
    }

    /// Correlated by name, the subquery would compare a child to itself; and added to a filter
    /// holding an `or`, the relation's `on_condition` would be one more way into it.
    #[test]
    fn a_row_written_is_asked_for_its_children_of_its_own_table_under_the_whole_filter() {
        use sea_orm::RelationTrait;
        let mut relation = child::Relation::Parent.def().rev();
        relation.rel_type = RelationType::HasMany;
        relation.from_tbl = relation.to_tbl.clone();
        let of = PredicateBuilder::<child::Entity>::new();
        let filter = of.any([5, 6].map(|id| of.eq(child::Column::Id, id)));
        let rp = related_by(relation, filter.to_condition(), Some(Expr::val(true)));
        assert_eq!(
            asked(rp.lowered(true)),
            r#"EXISTS(SELECT 1 FROM (SELECT "children"."id" AS "key") AS "own" WHERE "own"."key" IN (SELECT "children"."parent_id" FROM "children" WHERE ("children"."id" = 5 OR "children"."id" = 6) AND TRUE)) IS TRUE"#,
        );
    }

    /// Added to a filter holding an `or`, it would be one more way into it.
    #[test]
    fn a_relations_on_condition_narrows_a_filter_holding_an_or() {
        use sea_orm::RelationTrait;
        let of = PredicateBuilder::<parent::Entity>::new();
        let filter = of.any([7, 8].map(|id| of.eq(parent::Column::OrgId, id)));
        let on = Expr::val(true);
        let rp = related_by(
            child::Relation::Parent.def(),
            filter.to_condition(),
            Some(on),
        );
        assert_eq!(
            asked(rp.lowered(false)),
            r#""children"."parent_id" IN (SELECT "parents"."id" FROM "parents" WHERE ("parents"."org_id" = 7 OR "parents"."org_id" = 8) AND TRUE)"#,
        );
    }

    fn related_by(
        relation: RelationDef,
        sub_condition: Condition,
        on: Option<Expr>,
    ) -> RelatedPredicate {
        RelatedPredicate {
            relation,
            sub_condition,
            on,
            malformed: false,
            uncontained: None,
        }
    }

    fn asked(condition: Condition) -> String {
        let query = Query::select().cond_where(condition).take();
        query
            .to_string(sea_orm::sea_query::PostgresQueryBuilder)
            .replacen("SELECT  WHERE ", "", 1)
    }

    #[test]
    fn related_has_many_lowers_to_correlated_exists() {
        use sea_orm::RelationTrait;
        // Fabricate the inverse `parent -> children` has_many relation from the
        // child's belongs_to def (rev keeps the type, so flip it to HasMany).
        let mut def = child::Relation::Parent.def().rev();
        def.rel_type = sea_orm::RelationType::HasMany;
        let sub = PredicateBuilder::<child::Entity>::new().eq(child::Column::Id, 5);
        let rp = related_by(def, sub.to_condition(), None);
        let s = parent::Entity::find()
            .filter(rp.lowered(false))
            .build(DatabaseBackend::Postgres)
            .to_string();
        assert!(
            s.to_uppercase().contains("EXISTS(SELECT"),
            "has_many must lower to a correlated EXISTS: {s}"
        );
        assert!(
            s.contains("children") && s.contains("parents"),
            "EXISTS must correlate the child table back to the parent: {s}"
        );
    }

    #[test]
    fn related_rejects_a_relation_not_pointing_at_r() {
        // The relation targets `parent`, but `R` is declared as `child`.
        let p = PredicateBuilder::<child::Entity>::new()
            .related::<child::Entity, _>(child::Relation::Parent, |c| c.eq(child::Column::Id, 1));
        assert!(matches!(p, Predicate::Deny));
        let s = child_sql(&p);
        assert!(
            s.contains("1 = 0"),
            "rejected relation must render always-false SQL: {s}"
        );
    }

    #[test]
    fn deny_matches_nothing_in_memory_and_renders_always_false_sql() {
        let p: Predicate<widget::Entity> = Predicate::Deny;
        assert!(!p.matches(&model(1, 7, "a")));
        assert!(!p.matches(&model(99, 0, "")));
        let s = sql(&p);
        assert!(
            s.contains("1 = 0"),
            "Deny must render always-false SQL: {s}"
        );
    }

    #[test]
    fn default_predicate_is_always() {
        let p: Predicate<widget::Entity> = Default::default();
        assert!(matches!(p, Predicate::Always));
    }
}
