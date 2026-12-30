//! [`Criteria`] — what a caller asks of the rows a statement finds.

use crate::asked_columns::AskedColumns;
use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::entity::{ColumnInfo, Entity, EntityInfo, keyed};
use crate::expression::Expr;
use crate::order::{NullsSaid, Order, OrderBy};
use crate::relation::{Origin, Related, Relation};
use crate::relation_info::RelationInfo;
use crate::relation_kind::RelationKind;
use crate::sql::Sql;
use crate::value::Value;

/// What a caller asks of the rows a statement finds, beside what filters them for it: what each
/// meets, their order and how many.
#[derive(Clone, Default, PartialEq)]
pub struct Criteria {
    pub(crate) conditions: Vec<Node>,
    orders: Vec<Order>,
    /// Those of the rows the others leave equal, which are a relation's own.
    closing: Vec<Order>,
    limit: Option<u64>,
    offset: Option<u64>,
    /// What is read beside each of them.
    pub(crate) with: Vec<Related>,
}

impl Criteria {
    /// Those asking nothing.
    pub const fn new() -> Self {
        Self {
            conditions: Vec::new(),
            orders: Vec::new(),
            closing: Vec::new(),
            limit: None,
            offset: None,
            with: Vec::new(),
        }
    }

    /// The rows that meet `condition` too.
    pub fn filter<E>(&mut self, condition: Condition<E>) {
        self.conditions.push(condition.node);
    }

    /// The rows holding what `row` gives each of `key`.
    pub fn holding(row: &Changeset, key: &[ColumnName]) -> Self {
        let held = |(column, to)| Node::compare(Expr::Column(column), Op::Eq, to);
        Self {
            conditions: row.given(key).map(held).collect(),
            ..Self::new()
        }
    }

    /// The rows of `entity` whose `relation` points to a row of one of `keys` too.
    pub fn pointing(
        &mut self,
        entity: &'static EntityInfo,
        relation: &RelationInfo,
        keys: Vec<Value>,
    ) {
        self.one_of(&entity.columns[relation.key], keys);
    }

    /// The rows holding one of `keys` in `column` too.
    pub(crate) fn one_of(&mut self, column: &'static ColumnInfo, keys: Vec<Value>) {
        let keys = Expr::Value(Value::List(&column.sql, keys));
        let held = Node::compare(Expr::Column(column.name), Op::In, keys);
        self.conditions.push(held);
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key.
    pub fn order_by<E, N: NullsSaid>(&mut self, order: OrderBy<E, N>) {
        self.orders.push(order.into());
    }

    /// The rows that `relation` reaches from the one whose key is `parent` too, in the order it says
    /// them where no other is said.
    pub fn of<P: Entity, K: RelationKind>(&mut self, relation: Relation<P, K>, parent: P::Key) {
        let mut related = relation.related();
        let asked = &mut related.asked;
        self.closing.extend(asked.orders.iter().cloned());
        if !asked.counts_off() {
            self.conditions.append(&mut asked.conditions);
        }
        self.conditions.push(Node::ReachedFrom(Box::new(Origin {
            entity: P::info,
            keyed: keyed::<P>(parent).node,
            related,
        })));
    }

    /// At most `limit` rows; `None` for all of them.
    pub fn limit(&mut self, limit: Option<u64>) {
        self.limit = limit;
    }

    /// One row at most.
    pub fn one(&mut self) {
        self.limit = Some(self.limit.map_or(1, |limit| limit.min(1)));
    }

    /// Past the first `offset` rows; `None` for none skipped.
    pub fn offset(&mut self, offset: Option<u64>) {
        self.offset = offset;
    }

    /// The same, and what `said` asks where they are used: its orders come first.
    pub(crate) fn at_use(&mut self, said: Self) {
        let Self {
            conditions,
            orders,
            closing,
            limit,
            offset,
            with,
        } = said;
        self.conditions.extend(conditions);
        self.orders.splice(0..0, orders);
        self.closing.extend(closing);
        (self.limit, self.offset) = (limit, offset);
        self.with.extend(with);
    }

    /// Whether there is one alone, whichever it is.
    pub(crate) fn any(&mut self) {
        self.orders.clear();
        self.closing.clear();
        if self.offset.is_none() && self.limit != Some(0) {
            self.limit = None;
        }
    }

    /// Whether the rows it asks for are counted off, so that one of them says which another is.
    pub(crate) fn counts_off(&self) -> bool {
        self.limit.is_some() || self.offset.is_some()
    }

    /// Whether asking it of a row may fail.
    pub(crate) fn can_fail(&self) -> bool {
        let fails = self.conditions.iter().any(Node::can_fail);
        let mut orders = self.orders.iter().chain(&self.closing);
        let fails = fails || orders.any(|order| order.by.can_fail());
        fails || self.with.iter().any(Related::can_fail)
    }

    /// Say in `columns` those it asks of the rows of `entity`, and of the ones they are related to.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, columns: &mut AskedColumns) {
        let Self {
            conditions,
            orders,
            closing,
            limit: _,
            offset: _,
            with,
        } = self;
        conditions
            .iter()
            .for_each(|node| node.asks(entity, columns));
        let orders = orders.iter().chain(closing);
        orders.for_each(|order| order.by.asks(entity, columns));
        with.iter()
            .for_each(|related| related.asks(entity, columns));
    }

    /// Whether the rows it asks for are put in an order, or counted off.
    pub(crate) fn is_ordered(&self) -> bool {
        !(self.orders.is_empty() && self.closing.is_empty()) || self.counts_off()
    }

    /// Write its order, which the columns of the key none of its orders names close, in the last
    /// one's direction, then how many: nothing where neither was asked. `write` writes what it goes
    /// by.
    pub(crate) fn write_order(
        mut self,
        entity: &EntityInfo,
        sql: &mut Sql,
        write: impl Fn(Expr, &mut Sql),
    ) {
        self.orders.append(&mut self.closing);
        if let Some(descending) = self.orders.last().map(|last| last.descending) {
            for place in entity.key {
                let key = entity.columns[*place].name;
                let named = |order: &Order| matches!(order.by, Expr::Column(name) if name == key);
                if !self.orders.iter().any(named) {
                    self.orders.push(Order {
                        by: Expr::Column(key),
                        descending,
                        nulls: "",
                    });
                }
            }
        }
        let mut joint = " ORDER BY ";
        for order in self.orders {
            sql.push(joint);
            write(order.by, sql);
            sql.push(if order.descending { " DESC" } else { " ASC" });
            sql.push(order.nulls);
            joint = ", ";
        }
        for (word, rows) in [(" LIMIT ", self.limit), (" OFFSET ", self.offset)] {
            if let Some(rows) = rows {
                sql.push(word);
                sql.bind(Value::BigInt(i64::try_from(rows).unwrap_or(i64::MAX)));
            }
        }
    }
}
