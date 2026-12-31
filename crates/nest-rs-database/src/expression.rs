//! [`Expression`] — a value the database computes for each row, and [`Expr`], what a
//! condition and an order are written over.

use std::marker::PhantomData;

use crate::asked_columns::{AskedColumns, words};
use crate::column::Column;
use crate::column_name::ColumnName;
use crate::condition::Node;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::order::Nulls;
use crate::relation::Related;
use crate::rows::SUM_OF_INTEGERS;
use crate::sql::Sql;
use crate::subquery::Subquery;
use crate::table;
use crate::value::{ColumnType, SqlType, Value};

/// A value of one row, as a statement writes it.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum Expr {
    /// One a caller holds, bound.
    Value(Value),
    /// A column of the row read.
    Column(ColumnName),
    /// One the server computes as it reads it, unless its table stores it.
    Virtual(ColumnName),
    /// A text, or a list of them, in lower case.
    Caseless(Box<Expr>),
    /// The place in a list of what a row holds, null where it is not there.
    Position(Box<Expr>, Box<Expr>),
    /// Texts, and what stands between one and the next: the framework's own call `pg_catalog`
    /// alone, and write nothing.
    Written(&'static [&'static str], Vec<Expr>),
    /// The same, which no row fails but by what stands between them.
    Sure(&'static [&'static str], Vec<Expr>),
    /// What an app's source writes, which may call what writes.
    Literal(Box<Expr>),
    /// What the insert of an upsert gives a column, never sent where there is none.
    Given(ColumnName),
    /// The one value a select answers.
    Select(Box<Subquery>),
    /// The one value asked of the rows a relation reaches from it.
    Related(Box<Related>),
    /// Whether it meets a condition, an unknown being a no.
    Met(Box<Node>),
}

const MET_OF_A_RULE: &str = "a rule asks a condition by `filter` or by `has`, and never answers one as a \
                             value: it is false once a row it looks for is deleted, which would open it";

impl Expr {
    /// The value of `column`.
    pub(crate) fn of(column: &ColumnInfo) -> Self {
        Self::read(column.name, column.stored)
    }

    /// The value of the column `name`, which its table keeps where it is `stored`.
    const fn read(name: ColumnName, stored: bool) -> Self {
        match stored {
            true => Self::Column(name),
            false => Self::Virtual(name),
        }
    }

    pub(crate) fn caseless(self) -> Self {
        match self {
            Self::Caseless(_) => self,
            cased => Self::Caseless(Box::new(cased)),
        }
    }

    /// Whether it is a text in lower case, as is whatever it is compared with.
    pub(crate) fn is_caseless(&self) -> bool {
        match self {
            Self::Caseless(_) => true,
            Self::Select(select) => select.is_caseless(),
            Self::Related(related) => related.asked.is_caseless(),
            _ => false,
        }
    }

    /// Whether it is computed from the column `group`, or from a member of that group.
    pub(crate) fn reads(&self, group: &str) -> bool {
        match self {
            Self::Column(read) | Self::Virtual(read) => read.column == group,
            Self::Caseless(held) | Self::Literal(held) => held.reads(group),
            Self::Written(_, slots) | Self::Sure(_, slots) => {
                slots.iter().any(|slot| slot.reads(group))
            }
            _ => false,
        }
    }

    /// Whether computing it of a row may fail: what a source writes may, what it adds up, and what
    /// its table does.
    pub(crate) fn can_fail(&self) -> bool {
        match self {
            Self::Value(_) | Self::Column(_) | Self::Given(_) => false,
            Self::Caseless(held) | Self::Literal(held) => held.can_fail(),
            Self::Position(list, held) => list.can_fail() || held.can_fail(),
            Self::Sure(_, slots) => slots.iter().any(Self::can_fail),
            Self::Written(..) | Self::Virtual(_) => true,
            Self::Select(select) => select.can_fail(),
            Self::Related(related) => related.can_fail(),
            Self::Met(node) => node.can_fail(),
        }
    }

    /// Whether it holds a sum of integers, whose cast fails past an `i64`: a relation is added up for each
    /// row, before its reader is asked, while a select adds up those it reaches alone.
    pub(crate) fn casts(&self) -> bool {
        self.says(|texts| texts == SUM_OF_INTEGERS)
    }

    /// Whether it is computed from a window, which is over the rows a statement finds.
    pub(crate) fn is_window(&self) -> bool {
        self.says(|texts| {
            let mut words = texts.iter().flat_map(|text| words(text));
            words.any(|word| word.eq_ignore_ascii_case("over"))
        })
    }

    /// Whether the texts of a value it is computed from are `said`, those of a select and of a relation
    /// aside.
    pub(crate) fn says(&self, said: fn(&[&'static str]) -> bool) -> bool {
        match self {
            Self::Value(_)
            | Self::Column(_)
            | Self::Virtual(_)
            | Self::Given(_)
            | Self::Select(_)
            | Self::Related(_) => false,
            Self::Caseless(held) | Self::Literal(held) => held.says(said),
            Self::Position(list, held) => list.says(said) || held.says(said),
            Self::Written(texts, slots) | Self::Sure(texts, slots) => {
                said(texts) || slots.iter().any(|slot| slot.says(said))
            }
            Self::Met(node) => node.says(said),
        }
    }

    /// Say in `columns` each one it is computed from.
    pub(crate) fn columns(&self, columns: &mut Vec<ColumnName>) {
        match self {
            Self::Column(read) | Self::Virtual(read) => columns.push(*read),
            Self::Caseless(held) | Self::Literal(held) => held.columns(columns),
            Self::Position(list, held) => {
                list.columns(columns);
                held.columns(columns);
            }
            Self::Written(_, slots) | Self::Sure(_, slots) => {
                slots.iter().for_each(|slot| slot.columns(columns));
            }
            Self::Related(related) => columns.push(related.near),
            Self::Met(node) => node.columns(columns),
            Self::Value(_) | Self::Given(_) | Self::Select(_) => {}
        }
    }

    /// Say in `columns` those of a row of `entity` it is computed from, the ones its source names by
    /// hand among them.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, columns: &mut AskedColumns) {
        match self {
            Self::Column(read) | Self::Virtual(read) => columns.add(entity, *read),
            Self::Caseless(held) => held.asks(entity, columns),
            Self::Literal(held) => {
                if let Self::Written(texts, _) = &**held {
                    texts.iter().for_each(|text| columns.named(text));
                }
                held.asks(entity, columns);
            }
            Self::Position(list, held) => {
                list.asks(entity, columns);
                held.asks(entity, columns);
            }
            Self::Written(_, slots) | Self::Sure(_, slots) => {
                slots.iter().for_each(|slot| slot.asks(entity, columns));
            }
            Self::Select(select) => select.asks(columns),
            Self::Related(related) => related.asks(entity, columns),
            Self::Met(node) => node.asks(entity, columns),
            Self::Value(_) | Self::Given(_) => {}
        }
    }

    /// The column it is, where it is one and nothing is computed from it here.
    pub(crate) fn plain(&self) -> Option<ColumnName> {
        match self {
            Self::Column(name) | Self::Virtual(name) => Some(*name),
            _ => None,
        }
    }

    /// Whether it is a column its table keeps, or the same in lower case: null of a row that is not
    /// there, and computed of any without fail.
    pub(crate) fn is_kept(&self) -> bool {
        match self {
            Self::Column(_) => true,
            Self::Caseless(held) => held.is_kept(),
            _ => false,
        }
    }

    pub(crate) fn write(self, sql: &mut Sql) {
        match self {
            Self::Value(value) => sql.bind(value),
            Self::Column(name) | Self::Virtual(name) => sql.column(name),
            Self::Caseless(held) => {
                let (before, after) = if matches!(*held, Self::Value(Value::List(..))) {
                    (
                        "ARRAY(SELECT pg_catalog.lower(nestrs_v) FROM pg_catalog.unnest(",
                        ") WITH ORDINALITY AS nestrs_u (nestrs_v, nestrs_n) ORDER BY nestrs_n)",
                    )
                } else {
                    ("pg_catalog.lower(", ")")
                };
                sql.push(before);
                held.write(sql);
                sql.push(after);
            }
            Self::Given(name) => sql.given(name),
            Self::Select(select) => table::scalar(*select, sql),
            Self::Related(related) => table::valued(*related, sql),
            Self::Met(_) if sql.is_ruled() => {
                sql.bind(Value::Refused(SqlType::Bool, MET_OF_A_RULE));
            }
            Self::Met(node) => {
                // `IS` binds less than an operator does: bare, it would be asked of a whole comparison.
                sql.push("((");
                node.write(sql);
                sql.push(") IS TRUE)");
            }
            Self::Position(list, held) => {
                sql.push("pg_catalog.array_position(");
                list.write(sql);
                sql.push(", ");
                held.write(sql);
                sql.push(")");
            }
            Self::Written(texts, slots) | Self::Sure(texts, slots) => written(texts, slots, sql),
            Self::Literal(held) => {
                sql.calls();
                held.write(sql);
            }
        }
    }
}

/// Write `texts`, each slot between two of them: the one writer of a literal, always between
/// parentheses of its own.
pub(crate) fn written(texts: &'static [&'static str], slots: Vec<Expr>, sql: &mut Sql) {
    let mut slots = slots.into_iter();
    sql.push("(");
    for text in texts {
        sql.push(text);
        match slots.next() {
            // A `[1]` written past it would otherwise be read as part of its type.
            Some(bound @ (Expr::Value(_) | Expr::Given(_))) => {
                sql.push("(");
                bound.write(sql);
                sql.push(")");
            }
            Some(slot) => slot.write(sql),
            None => {}
        }
    }
    sql.push(")");
}

/// A value of type `T` the database computes for each row of `E`: a generated column,
/// or what `expression!` writes in SQL, which goes wherever a column does.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::{entity, expression};
///
/// #[entity]
/// struct Post {
///     id: i64,
///     author_id: i64,
///     votes: i64,
/// }
///
/// let rank = expression!(
///     "rank() OVER (PARTITION BY {Post::author_id} ORDER BY {Post::votes} DESC)" as i64
/// );
/// let posts = Repo::<Post>::unscoped().order_by(rank.asc()).statement().unwrap();
/// assert!(posts.text().contains(r#"(PARTITION BY t1."author_id" ORDER BY t1."votes" DESC)"#));
/// ```
pub struct Expression<E, T> {
    expr: Expr,
    of: PhantomData<fn() -> (E, T)>,
}

impl<E, T> Expression<E, T> {
    pub(crate) fn new(expr: Expr) -> Self {
        Self {
            expr,
            of: PhantomData,
        }
    }
}

/// The column `name` the database computes, which `#[entity]` alone writes, having
/// checked it, and which its table keeps where it is `stored`.
pub const fn generated<E, T: ColumnType>(name: &'static str, stored: bool) -> Expression<E, T> {
    Expression {
        expr: Expr::read(ColumnName::new(name), stored),
        of: PhantomData,
    }
}

impl<E, T> Clone for Expression<E, T> {
    fn clone(&self) -> Self {
        Self::new(self.expr.clone())
    }
}

impl<E, T: ColumnType> Column<E, T> {
    /// What the insert gives it, in what an `.or_update` sets: a null where it may be one and the
    /// insert leaves it unsaid.
    pub fn given(self) -> Expression<E, <T::Nulls as Nulls>::Of<T>> {
        Expression::new(Expr::Given(self.name))
    }
}

impl<E, T> From<Column<E, T>> for Expr {
    fn from(column: Column<E, T>) -> Self {
        Self::Column(column.name)
    }
}

impl<E, T> From<Expression<E, T>> for Expr {
    fn from(expression: Expression<E, T>) -> Self {
        expression.expr
    }
}
