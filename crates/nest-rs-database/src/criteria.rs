//! [`Criteria`] — what a caller asks of the rows a statement finds.

use std::borrow::Cow;
use std::mem;

use crate::asked_columns::AskedColumns;
use crate::changeset::Changeset;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node, Op};
use crate::entity::{ColumnInfo, Entity, EntityInfo, keyed};
use crate::expression::Expr;
use crate::order::{NullsSaid, Order, OrderBy};
use crate::read_as::ReadAs;
use crate::relation::{Origin, Related, Relation};
use crate::relation_info::RelationInfo;
use crate::relation_kind::RelationKind;
use crate::row_lock::{IfHeld, RowLock};
use crate::selectable::{Groupable, Grouped, Selectable};
use crate::sql::{Sql, operator};
use crate::subquery::Subquery;
use crate::value::{ColumnType, Scalar, SqlType, Value};

/// What a caller asks of the rows a statement finds, beside what filters them for it: what each
/// meets, their order and how many.
#[derive(Clone, Default, PartialEq)]
pub struct Criteria {
    pub(crate) conditions: Vec<Node>,
    /// Whether a `None` stood where a condition does.
    pub(crate) left_out: bool,
    orders: Vec<Order>,
    /// Those of the rows the others leave equal, which are a relation's own.
    closing: Vec<Order>,
    limit: Option<u64>,
    offset: Option<u64>,
    /// What is answered beside each of them, or in its place, in the order it was asked for.
    pub(crate) members: Vec<Member>,
    /// Whether `members` stand in the place of the row.
    pub(crate) chosen: bool,
    /// How many of `members`, the first, tell the group a row is of.
    pub(crate) keys: usize,
    /// Whether each of them tells its key, whatever it answers.
    pub(crate) walks: bool,
    /// What is held on each of them, and what is done of one another transaction holds.
    lock: Option<(RowLock, IfHeld)>,
}

/// What a select answers of a row, beside its own columns or in their place.
#[derive(Clone, PartialEq)]
pub(crate) enum Member {
    /// What a relation reaches from it.
    Related(Box<Related>),
    /// One value of it.
    Value(Expr, SqlType),
}

/// What a value a select computes is called inside a statement, by its place.
const COMPUTED: [ColumnName; 8] = [
    ColumnName::new("nestrs_1"),
    ColumnName::new("nestrs_2"),
    ColumnName::new("nestrs_3"),
    ColumnName::new("nestrs_4"),
    ColumnName::new("nestrs_5"),
    ColumnName::new("nestrs_6"),
    ColumnName::new("nestrs_7"),
    ColumnName::new("nestrs_8"),
];

/// Why a write of many goes by no rows a `None` said nothing of.
pub(crate) const LEFT_OUT: &str = "a `None` left a filter out of what this write finds its rows by, \
                                   which may find more than was meant: say what it is to find, or \
                                   put `Condition::always()` in place of the `None` to find every \
                                   one";

pub(crate) const NOT_ANSWERED: &str = "an order of a union goes by a value its first side \
                                       answers: add it to its `.select(…)`";

const NOT_OF_THE_KEYS: &str = "an order of groups goes by one of their keys as `.group_by(…)` \
                               takes it, by what is computed of columns that are keys, or by what \
                               they add up to: make what it goes by a key, or take its `.max()`";

const PASSED_OVER: &str = "a lock takes no `offset`: the rows it passes over would be locked too";

impl Criteria {
    /// Those asking nothing.
    pub const fn new() -> Self {
        Self {
            conditions: Vec::new(),
            left_out: false,
            orders: Vec::new(),
            closing: Vec::new(),
            limit: None,
            offset: None,
            members: Vec::new(),
            chosen: false,
            keys: 0,
            walks: false,
            lock: None,
        }
    }

    /// The rows that meet `condition` too.
    pub fn filter<E>(&mut self, condition: Condition<E>) {
        self.conditions.push(condition.node);
    }

    /// The same where a condition is said, and else a note that none was: a write of many goes by no
    /// filter left out.
    pub fn filter_if<E>(&mut self, condition: Option<Condition<E>>) {
        match condition {
            Some(condition) => self.filter(condition),
            None => self.left_out = true,
        }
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
        self.conditions.push(Node::one_of(column, keys));
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key.
    pub fn order_by<E, N: NullsSaid>(&mut self, order: OrderBy<E, N>) {
        self.ordered(order.into());
    }

    pub(crate) fn ordered(&mut self, order: Order) {
        self.orders.push(order);
    }

    /// The rows that `relation` reaches from the one whose key is `parent` too, in the order it says
    /// them where no other is said.
    pub fn of<P: Entity, K: RelationKind>(&mut self, relation: Relation<P, K>, parent: P::Key) {
        let keyed = keyed::<P>(parent).node;
        let (mut found, reached) = relation.halves();
        let Some(mut reached) = reached else {
            return self.reached_from(P::info, keyed, found);
        };
        if found.asked.counts_off() {
            let stands = Node::Related(Box::new(reached.clone()));
            found.asked.conditions.push(stands);
        }
        // The row read here is the one that a link of that row points to.
        let (near, link) = (reached.far, (found.target, reached.near));
        let mut links = Self::new();
        links.reached_from(P::info, keyed, found);
        for mut order in mem::take(&mut links.closing) {
            order.by = match order.by {
                Expr::Related(value) if value.goes_as(&reached) => value.asked.only(),
                by => {
                    let mut asked = links.clone();
                    asked.one();
                    Related::one(near, link, asked).value(by)
                }
            };
            self.closing.push(order);
        }
        self.left_out |= links.left_out || reached.asked.left_out;
        self.conditions.append(&mut reached.asked.conditions);
        self.conditions
            .push(Node::Related(Box::new(Related::one(near, link, links))));
    }

    /// The rows that `related` reaches from the one of `entity` that is `keyed` too, in the order it says
    /// them where no other is said.
    fn reached_from(
        &mut self,
        entity: fn() -> &'static EntityInfo,
        keyed: Node,
        mut related: Related,
    ) {
        let asked = &mut related.asked;
        self.left_out |= asked.left_out;
        self.closing.extend(asked.orders.iter().cloned());
        if !asked.counts_off() {
            self.conditions.append(&mut asked.conditions);
        }
        self.conditions.push(Node::ReachedFrom(Box::new(Origin {
            entity,
            keyed,
            related,
        })));
    }

    /// What `values` answers of each row, in the place of the row.
    pub fn select<E, V: Selectable<E>>(&mut self, values: V) -> ReadAs<V::Value> {
        self.chosen = true;
        values.chosen(self)
    }

    /// What `keys` answers of each group of rows that hold the same.
    pub fn group_by<E, K: Groupable<E>>(&mut self, keys: K) -> ReadAs<K::Value> {
        let read = self.select::<E, K>(keys);
        self.keys = self.members.len();
        read
    }

    /// The groups in `order`, those it leaves equal in the orders after it, then by their keys. One
    /// of a row's is refused, where it is not of the keys alone.
    pub fn order_groups<E, G: Grouped<E>, N: NullsSaid>(&mut self, order: OrderBy<G, N>) {
        let mut order = Order::from(order);
        if G::ROW && !are_of(self.keys(), &order.by) {
            let placed = |held: &Expr| self.keys().any(|key| key == held);
            order.by = match order.by {
                // Each row of a group holds its key, whose place is then the least of theirs.
                Expr::Position(list, held) if placed(&held) => {
                    Expr::Sure(&["pg_catalog.min(", ")"], vec![Expr::Position(list, held)])
                }
                _ => Expr::Value(Value::Refused(SqlType::Int, NOT_OF_THE_KEYS)),
            };
        }
        self.orders.push(order);
    }

    /// The rows of a union in `order`. One that is not of the values `first`, its first side, answers is
    /// refused.
    pub fn order_union<G, N: NullsSaid>(&mut self, first: &Subquery, order: OrderBy<G, N>) {
        let mut order = Order::from(order);
        let answered = first.answered();
        // What goes by the place of a value in a list goes by that value.
        let by = match &mut order.by {
            Expr::Position(_, held) => &mut **held,
            by => by,
        };
        if let Some(place) = values(&answered).position(|value| value == by) {
            *by = Expr::Column(names(&answered)[place]);
        } else if !are_of(values(&answered), &order.by) {
            order.by = Expr::Value(Value::Refused(SqlType::Int, NOT_ANSWERED));
        }
        self.orders.push(order);
    }

    /// The first rows of each side of a union that a page of them all, its values called `names`, may
    /// hold: none where it has no bound, or goes by what is computed of these.
    pub(crate) fn of_each_side(&self, names: &[ColumnName]) -> Option<Self> {
        let limit = self.limit?;
        let is_one = |order: &Order| order.by.plain().is_some_and(|by| names.contains(&by));
        self.orders.iter().all(is_one).then(|| Self {
            orders: self.orders.clone(),
            limit: Some(limit.saturating_add(self.offset.unwrap_or(0))),
            ..Self::new()
        })
    }

    /// What it answers of each row of `entity`: what it chooses, or else every column of it.
    pub(crate) fn answered(&self, entity: &EntityInfo) -> Cow<'_, [Member]> {
        if self.chosen {
            return Cow::Borrowed(&self.members);
        }
        let columns = entity.columns.iter();
        let columns = columns.map(|column| Member::Value(Expr::of(column), column.sql));
        columns.collect()
    }

    /// The keys of its groups.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &Expr> {
        values(&self.members[..self.keys])
    }

    /// How many rows there are.
    pub fn counting() -> Self {
        let every = Expr::Sure(&["pg_catalog.count(*)"], Vec::new());
        Self {
            members: vec![Member::Value(every, SqlType::BigInt)],
            chosen: true,
            ..Self::new()
        }
    }

    /// Whether there is a row.
    pub fn standing() -> Self {
        let any = Expr::Sure(&["pg_catalog.count(*)", operator!(">"), "0"], Vec::new());
        Self {
            members: vec![Member::Value(any, SqlType::Bool)],
            chosen: true,
            ..Self::new()
        }
    }

    /// The value `by` too, read as a `T`.
    pub(crate) fn answer<T: ColumnType>(&mut self, by: Expr) -> ReadAs<T> {
        self.members.push(Member::Value(by, T::Scalar::SQL));
        ReadAs::new(|row| row.read())
    }

    /// At most `limit` rows; `None` for all of them.
    pub fn limit(&mut self, limit: Option<u64>) {
        self.limit = limit;
    }

    /// One row at most.
    pub fn one(&mut self) {
        self.at_most(1);
    }

    /// The first `limit` of them at most.
    pub fn at_most(&mut self, limit: u64) {
        self.limit = Some(self.limit.map_or(limit, |said| said.min(limit)));
    }

    /// How many there are at most, where a limit says it.
    pub fn most(&self) -> Option<u64> {
        self.limit
    }

    /// Past the first `offset` rows; `None` for none skipped.
    pub fn offset(&mut self, offset: Option<u64>) {
        self.offset = offset;
    }

    /// The rows of `entity` in the order of its key, each telling it, and no other order. One a
    /// relation brings gives way; another that is asked for is why not, as a window is.
    pub fn by_key(&mut self, entity: &'static EntityInfo) -> Result<(), String> {
        let descending = self.orders.first().is_some_and(|first| first.descending);
        let key = entity.by_key().map(|by| Order {
            by,
            descending,
            nulls: "",
        });
        let key: Vec<Order> = key.collect();
        if !key.starts_with(&self.orders) {
            return Err(format!(
                "a walk of `{}` goes by its key, up or down, and by no other order: read the rows \
                 whole with `all`, or order the walk by the key",
                entity.name
            ));
        }
        let window = |member: &Member| matches!(member, Member::Value(by, _) if by.is_window());
        if self.members.iter().any(window) {
            return Err(format!(
                "a walk of `{}` computes no window, which each piece would count from its own first \
                 row: read the rows whole with `all`",
                entity.name
            ));
        }
        self.orders = key;
        self.closing.clear();
        self.walks = true;
        Ok(())
    }

    /// The rows of `entity`, taken by a write of them in the order of its key, as a lock takes them, but
    /// where another is asked for.
    pub(crate) fn taken_by_key(&mut self, entity: &'static EntityInfo) {
        let key = entity.by_key().map(|by| Order {
            by,
            descending: false,
            nulls: "",
        });
        self.closing = key.collect();
    }

    /// Those that come after the one whose key is `last`, in the order of the key of `entity` that
    /// [`by_key`](Self::by_key) says: the ones an offset passes over come before it.
    pub fn after(&mut self, entity: &'static EntityInfo, last: Vec<Value>) {
        let key = entity.key.iter().map(|place| &entity.columns[*place]);
        self.conditions.push(Node::After {
            key: key.zip(last).collect(),
            descending: self.orders.iter().any(|order| order.descending),
        });
        self.offset = None;
    }

    /// Hold `lock` on each of them, once no other transaction holds one of them against it.
    pub fn lock(&mut self, lock: RowLock) {
        self.lock = Some((lock, IfHeld::Wait));
    }

    /// The same, `if_held` saying what is done of one that is held.
    pub fn if_held(&mut self, if_held: IfHeld) {
        self.lock = self.lock.map(|(lock, _)| (lock, if_held));
    }

    /// That what it asks for may be locked alone, or why not.
    pub fn lockable(&self) -> Result<(), &'static str> {
        self.offset.map_or(Ok(()), |_| Err(PASSED_OVER))
    }

    /// Whether they are locked.
    pub fn locks(&self) -> bool {
        self.lock.is_some()
    }

    /// The same, and what `said` asks where they are used: its orders come first.
    pub(crate) fn at_use(&mut self, said: Self) {
        let Self {
            conditions,
            left_out,
            orders,
            closing,
            limit,
            offset,
            members,
            chosen,
            keys: _,
            walks: _,
            lock: _,
        } = said;
        self.conditions.extend(conditions);
        self.left_out |= left_out;
        self.orders.splice(0..0, orders);
        self.closing.extend(closing);
        (self.limit, self.offset) = (limit, offset);
        self.members.extend(members);
        self.chosen |= chosen;
    }

    /// The same rows, of which neither the order nor what is answered of each is asked: neither
    /// changes how many they are.
    pub fn bare(&mut self) {
        self.orders.clear();
        self.closing.clear();
        self.members.clear();
        self.chosen = false;
    }

    /// Whether it asks nothing of the rows but values.
    pub(crate) fn is_bare(&self) -> bool {
        self.conditions.is_empty() && !self.is_ordered()
    }

    /// The one value it answers.
    pub(crate) fn only(mut self) -> Expr {
        match self.members.pop() {
            Some(Member::Value(by, _)) => by,
            _ => Expr::Value(Value::Null(SqlType::Bool)),
        }
    }

    /// The same rows, whose order is asked where they are counted off alone.
    pub(crate) fn unordered(&mut self) {
        if !self.counts_off() {
            self.orders.clear();
            self.closing.clear();
        }
    }

    /// Whether the first value it answers is a text in lower case.
    pub(crate) fn is_caseless(&self) -> bool {
        matches!(self.members.first(), Some(Member::Value(by, _)) if by.is_caseless())
    }

    /// Whether there is one alone, whichever it is.
    pub(crate) fn any(&mut self) {
        self.bare();
        if self.limit != Some(0) {
            self.limit = None;
        }
    }

    /// Whether the rows it asks for are counted off, so that one of them says which another is.
    pub(crate) fn counts_off(&self) -> bool {
        self.limit.is_some() || self.offset.is_some()
    }

    /// Whether it is of the rows one key finds, told from those of another: they are counted off, or
    /// a value beside each is computed, which may be one of them all.
    pub(crate) fn is_of_each_key(&self) -> bool {
        let computed = |member: &Member| match member {
            Member::Value(by, _) => by.can_fail(),
            Member::Related(related) => related.needed && related.asked.is_of_each_key(),
        };
        self.counts_off() || self.members.iter().any(computed)
    }

    /// Whether asking it of a row may fail.
    pub(crate) fn can_fail(&self) -> bool {
        let fails = self.conditions.iter().any(Node::can_fail);
        let mut orders = self.orders.iter().chain(&self.closing);
        let fails = fails || orders.any(|order| order.by.can_fail());
        fails || self.members.iter().any(Member::can_fail)
    }

    /// Say in `columns` those it asks of the rows of `entity`, and of the ones they are related to.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, columns: &mut AskedColumns) {
        let Self {
            conditions,
            left_out: _,
            orders,
            closing,
            limit: _,
            offset: _,
            members,
            chosen: _,
            keys: _,
            walks: _,
            lock: _,
        } = self;
        columns.beside(self.joined(), |columns| {
            conditions
                .iter()
                .for_each(|node| node.asks(entity, columns));
            let orders = orders.iter().chain(closing);
            orders.for_each(|order| order.by.asks(entity, columns));
            for member in members {
                match member {
                    Member::Related(related) => related.asks(entity, columns),
                    Member::Value(by, _) => by.asks(entity, columns),
                }
            }
        });
    }

    /// The entities a row of each is joined to one of its own.
    fn joined(&self) -> Vec<&'static EntityInfo> {
        let related = self.members.iter().filter_map(|member| match member {
            Member::Related(related) if !related.is_apart() => Some(related),
            _ => None,
        });
        let entities = related.flat_map(|related| {
            let mut entities = related.asked.joined();
            entities.push((related.target)());
            entities
        });
        entities.collect()
    }

    /// Whether the rows it asks for are put in an order, or counted off.
    pub(crate) fn is_ordered(&self) -> bool {
        !(self.orders.is_empty() && self.closing.is_empty()) || self.counts_off()
    }

    /// Write its order, which those of `key` none of its orders names close, in the last one's
    /// direction, then how many, then the lock it takes, in the order of `key` where it says none:
    /// two that take the same rows would else wait for each other. `write` writes what it goes by.
    pub(crate) fn write_order(
        mut self,
        key: impl IntoIterator<Item = Expr>,
        sql: &mut Sql,
        write: impl Fn(Expr, &mut Sql),
    ) {
        self.orders.append(&mut self.closing);
        let last = self.orders.last().map(|last| last.descending);
        if let Some(descending) = last.or(self.lock.map(|_| false)) {
            for by in key {
                if !self.orders.iter().any(|order| order.by == by) {
                    self.orders.push(Order {
                        by,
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
        if let Some((lock, if_held)) = self.lock {
            sql.push(lock.sql());
            sql.push(if_held.sql());
        }
    }
}

/// The values among `members`: the rows of a relation are none.
fn values(members: &[Member]) -> impl Iterator<Item = &Expr> {
    members.iter().filter_map(Member::value)
}

/// What the values of `members` are called inside a statement: as their columns are, and one computed,
/// or answered twice, by its place.
pub(crate) fn names(members: &[Member]) -> Vec<ColumnName> {
    let mut names: Vec<ColumnName> = Vec::new();
    for (place, by) in values(members).enumerate() {
        let column = by.plain().filter(|column| !names.contains(column));
        names.push(column.unwrap_or_else(|| COMPUTED[place]));
    }
    names
}

/// Whether `by` is one of `values`, or computed from columns that are.
fn are_of<'e>(values: impl Iterator<Item = &'e Expr>, by: &Expr) -> bool {
    let values: Vec<&Expr> = values.collect();
    let mut read = Vec::new();
    by.columns(&mut read);
    let is_one = |column: &ColumnName| values.iter().any(|value| value.plain() == Some(*column));
    values.contains(&by) || read.iter().all(is_one)
}

impl Member {
    /// The value it is, where it is one.
    pub(crate) fn value(&self) -> Option<&Expr> {
        match self {
            Self::Value(by, _) => Some(by),
            Self::Related(_) => None,
        }
    }

    /// What it is to the server; a related row is no value.
    pub(crate) fn sql(&self) -> SqlType {
        match self {
            Self::Related(_) => SqlType::Bool,
            Self::Value(_, sql) => *sql,
        }
    }

    /// Whether answering it of a row may fail.
    pub(crate) fn can_fail(&self) -> bool {
        match self {
            Self::Related(related) => related.can_fail(),
            Self::Value(by, _) => by.can_fail(),
        }
    }
}
