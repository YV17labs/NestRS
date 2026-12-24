//! [`Select`] — the rows of an entity, read through a lease.

use std::marker::PhantomData;

use crate::condition::{Condition, Node, Op};
use crate::engine_error::EngineError;
use crate::entity::{Entity, EntityInfo, KeyValue as _};
use crate::expression::Expr;
use crate::lease::Lease;
use crate::order::{NullsSaid, Order, OrderBy};
use crate::row_reader::RowReader;
use crate::sql::Sql;
use crate::statement::Statement;
use crate::table;
use crate::value::Value;

/// The live rows of `E` a statement reads: a row its entity soft-deleted is never one.
///
/// ```
/// use nest_rs_database::__private::Select;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
/// }
///
/// let page = Select::<Post>::unscoped().limit(20).statement();
/// assert_eq!(
///     page.text(),
///     r#"SELECT t1."id", t1."title" FROM "post" AS t1 LIMIT $1::bigint"#
/// );
/// ```
///
/// No app reaches it yet:
///
/// ```compile_fail,E0432
/// use nest_rs_database::Select;
/// ```
pub struct Select<E> {
    conditions: Vec<Node>,
    orders: Vec<Order>,
    limit: Option<u64>,
    offset: Option<u64>,
    of: PhantomData<fn() -> E>,
}

impl<E: Entity> Select<E> {
    /// Every live row, whoever asks: the filter of the rows a caller may read comes
    /// with `Repo`.
    pub fn unscoped() -> Self {
        Self {
            conditions: Vec::new(),
            orders: Vec::new(),
            limit: None,
            offset: None,
            of: PhantomData,
        }
    }

    /// The rows that meet `condition` too, whatever the filters before it.
    pub fn filter(mut self, condition: Condition<E>) -> Self {
        self.conditions.push(condition.node);
        self
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key,
    /// so that two reads answer one order.
    pub fn order_by<N: NullsSaid>(mut self, order: OrderBy<E, N>) -> Self {
        self.orders.push(order.into());
        self
    }

    /// At most `limit` rows, a `u64` as every count of rows is; `None` for all of them.
    pub fn limit(self, limit: impl Into<Option<u64>>) -> Self {
        Self {
            limit: limit.into(),
            ..self
        }
    }

    /// Past the first `offset` rows; `None` for none skipped.
    pub fn offset(self, offset: impl Into<Option<u64>>) -> Self {
        Self {
            offset: offset.into(),
            ..self
        }
    }

    /// The statement that reads them.
    pub fn statement(self) -> Statement {
        let mut sql = table::rows(E::info(), self.conditions);
        write_orders(self.orders, E::info(), &mut sql);
        for (word, rows) in [(" LIMIT ", self.limit), (" OFFSET ", self.offset)] {
            if let Some(rows) = rows {
                sql.push(word);
                sql.bind(Value::BigInt(i64::try_from(rows).unwrap_or(i64::MAX)));
            }
        }
        Statement::select(sql)
    }

    /// Every row it reads.
    pub async fn all(self, lease: &mut Lease) -> Result<Vec<E>, EngineError> {
        let (_, values) = lease.read(&self.statement()).await?;
        let mut values = values.into_iter();
        let mut rows = Vec::new();
        while values.len() > 0 {
            rows.push(E::read(&mut RowReader::new(E::info(), &mut values))?);
        }
        Ok(rows)
    }

    /// The first row it reads.
    pub async fn one(self, lease: &mut Lease) -> Result<Option<E>, EngineError> {
        let limit = self.limit.map_or(1, |limit| limit.min(1));
        Ok(self.limit(limit).all(lease).await?.pop())
    }

    /// The row whose key is `id`, where it meets the filters.
    pub async fn find_by_id(
        mut self,
        id: E::Key,
        lease: &mut Lease,
    ) -> Result<Option<E>, EngineError> {
        let entity = E::info();
        for (place, value) in entity.key.iter().zip(id.into_values()) {
            let column = Expr::Column(entity.columns[*place].name);
            let held = Node::compare(column, Op::Eq, Expr::Value(value));
            self.conditions.push(held);
        }
        self.one(lease).await
    }
}

/// `orders`, closed by the columns of the key none of them names, in the last one's
/// direction; nothing where none was asked.
fn write_orders(mut orders: Vec<Order>, entity: &EntityInfo, sql: &mut Sql) {
    let Some(descending) = orders.last().map(|last| last.descending) else {
        return;
    };
    for place in entity.key {
        let key = entity.columns[*place].name;
        let named = |order: &Order| matches!(order.by, Expr::Column(name) if name == key);
        if !orders.iter().any(named) {
            orders.push(Order {
                by: Expr::Column(key),
                descending,
                nulls: "",
            });
        }
    }
    let mut joint = " ORDER BY ";
    for order in orders {
        sql.push(joint);
        order.write(sql);
        joint = ", ";
    }
}
