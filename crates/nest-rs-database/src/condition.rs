//! [`Condition`] — what a row meets, always one operand of the statement it stands in.

use std::marker::PhantomData;
use std::ops::{BitAnd, BitOr, Not};

use crate::asked_columns::AskedColumns;
use crate::entity::{ColumnInfo, EntityInfo};
use crate::expression::{Expr, written};
use crate::relation::{Origin, Related};
use crate::sql::{Row, Sql, operator};
use crate::subquery::Subquery;
use crate::table;
use crate::value::Value;

/// What a row of `E` meets: comparisons of its columns, joined with `&`, `|` and `!`. Rust
/// keeps `&&` and `||` for a `bool`, which this is not.
///
/// It is a tree, never a text, so what it writes is one operand whatever its values:
/// nothing beside it, a row's filter among them, can be left out by it.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
///     votes: i64,
/// }
///
/// let read = Post::title.starts_with("Rust") | Post::votes.gte(10);
/// let posts = Repo::<Post>::unscoped().filter(read).statement().unwrap();
/// let (title, votes) = (r#"t1."title" OPERATOR(pg_catalog.~~) $1::pg_catalog.text"#, r#"t1."votes" OPERATOR(pg_catalog.>=) $2::pg_catalog.int8"#);
/// assert!(posts.text().ends_with(&format!(" WHERE ({title} OR {votes})")));
/// ```
///
/// What no comparison says is written in SQL by `condition!`, which refuses at compile
/// time a text that would read a table or leave its parentheses:
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::{condition, entity};
///
/// #[entity]
/// struct Post {
///     id: i64,
///     body: String,
/// }
///
/// let words = "rust orm";
/// let found = condition!(
///     "to_tsvector('simple', {Post::body}) @@ plainto_tsquery('simple', {words})"
/// );
/// let posts = Repo::<Post>::unscoped().filter(found).statement().unwrap();
/// assert!(posts.text().ends_with("@@ plainto_tsquery('simple', ($1::pg_catalog.text)))"));
/// ```
pub struct Condition<E> {
    pub(crate) node: Node,
    of: PhantomData<fn() -> E>,
}

/// What a `ne` that is not there would ask, for its refusal to say what to write.
#[diagnostic::on_unimplemented(
    message = "a group and a path of a document have no `ne`",
    label = "write `!x.eq(...)`, which keeps every row holding anything else, or nothing"
)]
pub trait Unequal<E> {
    /// Nothing answers it.
    fn unequal(self) -> Condition<E>;
}

#[derive(Clone, PartialEq)]
pub enum Node {
    Compare(Expr, Op, Expr),
    /// That its two sides are two values, a null being one.
    Distinct(Expr, Expr),
    /// Whether it is null, or is not.
    Null(Expr, bool),
    /// One that is true by itself.
    Holds(Expr),
    /// The same, of texts of this crate no row can fail.
    Sure(&'static [&'static str], Vec<Expr>),
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    /// That it is one of the values a select answers, which may be null where that is said.
    Among(Expr, bool, Box<Subquery>),
    /// That it reaches a row of another entity, which meets what is asked of it.
    Related(Box<Related>),
    /// That it is one a relation reaches from the row of another entity.
    ReachedFrom(Box<Origin>),
    /// The same condition, asked of the row a write found, as it stood.
    OfOld(Box<Node>),
    /// That it comes after the one holding these in its key, in the order of the key.
    After {
        key: Vec<(&'static ColumnInfo, Value)>,
        descending: bool,
    },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Lte,
    Gt,
    Gte,
    In,
    Like,
    ILike,
}

impl Op {
    /// What stands between its two sides, and after them.
    fn texts(self) -> (&'static str, &'static str) {
        match self {
            Self::Eq => (operator!("="), ""),
            Self::Ne => (operator!("<>"), ""),
            Self::Lt => (operator!("<"), ""),
            Self::Lte => (operator!("<="), ""),
            Self::Gt => (operator!(">"), ""),
            Self::Gte => (operator!(">="), ""),
            Self::In => (concat!(operator!("="), "ANY("), ")"),
            Self::Like => (operator!("~~"), ""),
            Self::ILike => (operator!("~~*"), ""),
        }
    }
}

impl<E> Condition<E> {
    pub(crate) fn new(node: Node) -> Self {
        Self {
            node,
            of: PhantomData,
        }
    }

    /// The same, and false where `held` is null, of which SQL answers nothing: `!` before it
    /// then keeps the row.
    pub(crate) fn false_of_a_null(self, held: Expr, nullable: bool) -> Self {
        if !nullable {
            return self;
        }
        Self::new(Node::All(vec![self.node, Node::Null(held, false)]))
    }

    /// Whether a row meets it, as a value of it.
    pub(crate) fn met(self) -> Expr {
        Expr::Met(Box::new(self.node))
    }

    /// The one every row meets.
    pub fn always() -> Self {
        Self::new(Node::All(Vec::new()))
    }

    /// The one no row meets.
    pub fn never() -> Self {
        Self::new(Node::Any(Vec::new()))
    }
}

impl<E> Clone for Condition<E> {
    fn clone(&self) -> Self {
        Self::new(self.node.clone())
    }
}

impl<E> BitAnd for Condition<E> {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self::new(Node::all([self.node, other.node]))
    }
}

impl<E> BitOr for Condition<E> {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self::new(Node::any([self.node, other.node]))
    }
}

impl<E> Not for Condition<E> {
    type Output = Self;

    fn not(self) -> Self {
        Self::new(Node::Not(Box::new(self.node)))
    }
}

impl Node {
    /// Both sides in lower case where either is.
    pub(crate) fn compare(left: Expr, op: Op, right: Expr) -> Self {
        if left.is_caseless() || right.is_caseless() {
            return Self::Compare(left.caseless(), op, right.caseless());
        }
        Self::Compare(left, op, right)
    }

    /// What holds one of `keys` in `column`.
    pub(crate) fn one_of(column: &'static ColumnInfo, keys: Vec<Value>) -> Self {
        let keys = Expr::Value(Value::List(&column.sql, keys));
        Self::compare(Expr::Column(column.name), Op::In, keys)
    }

    /// What meets each of `nodes`, a group of them counting for those it holds: how many calls
    /// said them changes nothing.
    pub(crate) fn all(nodes: impl IntoIterator<Item = Self>) -> Self {
        Self::group(nodes, Self::operands, Self::All)
    }

    /// The same, of what meets any of them.
    pub(crate) fn any(nodes: impl IntoIterator<Item = Self>) -> Self {
        let held = |node| match node {
            Self::Any(nodes) => nodes,
            node => vec![node],
        };
        Self::group(nodes, held, Self::Any)
    }

    /// `nodes` in one `group`, each giving what it `held`. The first one's list is kept and grows: a
    /// condition said in thousands of calls would otherwise be moved whole by each.
    fn group(
        nodes: impl IntoIterator<Item = Self>,
        held: impl Fn(Self) -> Vec<Self>,
        group: fn(Vec<Self>) -> Self,
    ) -> Self {
        let mut nodes = nodes.into_iter();
        let mut all = nodes.next().map(&held).unwrap_or_default();
        nodes.for_each(|node| all.extend(held(node)));
        match all.len() {
            1 => all.remove(0),
            _ => group(all),
        }
    }

    /// Those a row meets it by meeting each of.
    pub(crate) fn operands(self) -> Vec<Self> {
        match self {
            Self::All(nodes) => nodes,
            node if node.is_always() => Vec::new(),
            node => vec![node],
        }
    }

    /// Whether asking it of a row may fail, which would tell of one its caller may not read.
    pub(crate) fn can_fail(&self) -> bool {
        self.holds_one(&Expr::can_fail, &Subquery::can_fail, &Related::can_fail)
    }

    /// Whether one of its values is `said`, as [`Expr::says`] tells it.
    pub(crate) fn says(&self, said: fn(&[&'static str]) -> bool) -> bool {
        self.holds_one(&|value| value.says(said), &|_| false, &|_| false)
    }

    /// Whether one of the values, of the selects or of the relations it holds is what is said of it.
    fn holds_one(
        &self,
        value: &impl Fn(&Expr) -> bool,
        select: &impl Fn(&Subquery) -> bool,
        related: &impl Fn(&Related) -> bool,
    ) -> bool {
        match self {
            Self::Compare(left, _, right) | Self::Distinct(left, right) => {
                value(left) || value(right)
            }
            Self::Null(held, _) | Self::Holds(held) => value(held),
            Self::Sure(_, slots) => slots.iter().any(value),
            Self::All(nodes) | Self::Any(nodes) => nodes
                .iter()
                .any(|node| node.holds_one(value, select, related)),
            Self::Not(node) | Self::OfOld(node) => node.holds_one(value, select, related),
            Self::Among(held, _, asked) => value(held) || select(asked),
            Self::Related(by) => related(by),
            Self::ReachedFrom(origin) => related(&origin.related),
            Self::After { .. } => false,
        }
    }

    /// Say in `columns` those it asks of a row of `entity`, and of the ones it is related to.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, columns: &mut AskedColumns) {
        match self {
            Self::Compare(left, _, right) | Self::Distinct(left, right) => {
                left.asks(entity, columns);
                right.asks(entity, columns);
            }
            Self::Null(held, _) | Self::Holds(held) => held.asks(entity, columns),
            Self::Sure(_, slots) => slots.iter().for_each(|slot| slot.asks(entity, columns)),
            Self::All(nodes) | Self::Any(nodes) => {
                nodes.iter().for_each(|node| node.asks(entity, columns));
            }
            Self::Not(node) | Self::OfOld(node) => node.asks(entity, columns),
            Self::Among(held, _, select) => {
                held.asks(entity, columns);
                select.asks(columns);
            }
            Self::Related(related) => related.asks(entity, columns),
            Self::ReachedFrom(origin) => {
                let Origin {
                    entity,
                    keyed,
                    related,
                } = &**origin;
                columns.reached(entity(), |columns| {
                    keyed.asks(entity(), columns);
                    related.asks(entity(), columns);
                });
            }
            // A key is anyone's to ask who reads the row.
            Self::After { .. } => {}
        }
    }

    /// One operand: a comparison, `TRUE`, `FALSE`, `NOT (…)` or a parenthesised group.
    pub(crate) fn write(self, sql: &mut Sql) {
        match self {
            Self::Compare(left, op, right) => {
                let (between, after) = op.texts();
                left.write(sql);
                sql.push(between);
                right.write(sql);
                sql.push(after);
            }
            // `IS DISTINCT FROM` takes no schema for the `=` it looks for.
            Self::Distinct(left, right) => {
                sql.push("(");
                Self::compare(left.clone(), Op::Eq, right.clone()).write(sql);
                sql.push(" OR (");
                left.write(sql);
                sql.push(" IS NULL AND ");
                right.write(sql);
                sql.push(" IS NULL)) IS NOT TRUE");
            }
            Self::Null(held, null) => {
                held.write(sql);
                sql.push(if null { " IS NULL" } else { " IS NOT NULL" });
            }
            Self::Holds(held) => held.write(sql),
            Self::Sure(texts, slots) => written(texts, slots, sql),
            Self::All(nodes) => group(nodes, " AND ", "TRUE", sql),
            Self::Any(nodes) => group(nodes, " OR ", "FALSE", sql),
            Self::Not(node) => match *node {
                // Inside the select, an aggregate would be one of its own rows.
                Self::Among(held, true, select) if !sql.is_of_a_group() => {
                    table::outside(held, *select, sql);
                }
                node => {
                    sql.push("NOT (");
                    sql.negated(|sql| node.write(sql));
                    sql.push(")");
                }
            },
            Self::Among(held, nullable, select) => table::among(held, nullable, *select, sql),
            Self::Related(related) => table::related(*related, sql),
            Self::ReachedFrom(origin) => table::reached_from(*origin, sql),
            Self::OfOld(node) => sql.off(Row::Old, |sql| node.write(sql)),
            // Compared whole, it is a range of the key's index: column by column, a filter over it.
            Self::After { key, descending } => {
                let mut joint = "(";
                for (column, _) in &key {
                    sql.push(joint);
                    sql.column(column.name);
                    joint = ", ";
                }
                sql.push(match descending {
                    true => concat!(")", operator!("<")),
                    false => concat!(")", operator!(">")),
                });
                joint = "(";
                for (column, last) in key {
                    sql.push(joint);
                    sql.bind_as(column.sql, last);
                    joint = ", ";
                }
                sql.push(")");
            }
        }
    }
}

/// `nodes` joined by `joint` between parentheses, one alone standing bare; `empty`
/// where there is none.
fn group(nodes: Vec<Node>, joint: &'static str, empty: &'static str, sql: &mut Sql) {
    let several = nodes.len() > 1;
    if nodes.is_empty() {
        sql.push(empty);
    }
    if several {
        sql.push("(");
    }
    for (place, node) in nodes.into_iter().enumerate() {
        if place > 0 {
            sql.push(joint);
        }
        node.write(sql);
    }
    if several {
        sql.push(")");
    }
}
