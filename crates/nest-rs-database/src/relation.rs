//! [`Relation`] — the rows of another entity one of its own reaches, and what a condition asks of
//! them.

use std::fmt;
use std::marker::PhantomData;

use crate::asked_columns::AskedColumns;
use crate::column::Column;
use crate::column_name::ColumnName;
use crate::condition::{Condition, Node};
use crate::criteria::{Criteria, Member};
use crate::declared::Declared;
use crate::entity::{ColumnInfo, Entity, EntityInfo, KeyValue as _};
use crate::expression::{Expr, Expression};
use crate::link::LinksOf;
use crate::order::{NullsSaid, OrderBy};
use crate::read_as::ReadAs;
use crate::relation_criteria::RelationCriteria;
use crate::relation_info::RelationInfo;
use crate::relation_kind::{AskedBy, BelongsTo, BelongsToMany, RelationKind, ToMany, ToOne};
use crate::row_condition::RowCondition;
use crate::row_count::RowCount;
use crate::row_with::LengthensRelated;
use crate::rows::Rows;
use crate::selectable::Selectable;
use crate::value::{ColumnType, Listed, SqlType, Value};

/// A key a column holding a `T` finds.
#[diagnostic::on_unimplemented(
    message = "this key holds a `{T}`, and the row it points to is found by a `{Self}`",
    label = "a key of another type",
    note = "a relation's key has the type of the column it points to, or is an `Option` of it",
    note = "it is one value, and neither a list nor a document is"
)]
pub trait FoundBy<T> {}

impl<T: Listed> FoundBy<T> for T {}

/// The same, asked of the key.
#[diagnostic::on_unimplemented(
    message = "this key holds a `{Self}`, and the row it points to is found by a `{T}`",
    label = "a key of another type",
    note = "a relation's key has the type of the column it points to, or is an `Option` of it",
    note = "it is one value, and neither a list nor a document is"
)]
pub trait Finds<T> {}

impl<T: Listed> Finds<T> for T {}

/// The entity a select reads.
#[diagnostic::on_unimplemented(
    message = "this relation reaches rows of `{Self}`, and the select reads `{E}`",
    label = "reaches `{Self}`, not `{E}`",
    note = "the rows of one parent are read by the select of their own entity: `Repo::<Post>::scoped(Read).of(Author::posts, id)`"
)]
pub trait OfSelect<E> {}

impl<E> OfSelect<E> for E {}

/// What `K` points to, once its key, a column of type `T`, is known to find it.
pub const fn target<K: RelationKind, T: ColumnType>() -> fn() -> &'static EntityInfo
where
    <K::To as Entity>::Key: FoundBy<T::Scalar>,
{
    pointing::<K>()
}

/// What `K` finds, by a column of its own that [`pointed`] or [`found`] checks.
pub const fn pointing<K: RelationKind>() -> fn() -> &'static EntityInfo {
    <K::Found as Entity>::info
}

/// The column `to` of what `K` points to, once its key, a column of type `T`, is known to find it.
pub const fn pointed<K: RelationKind, T: ColumnType, F: ColumnType>(
    to: Column<K::To, F>,
) -> ColumnName
where
    F::Scalar: FoundBy<T::Scalar>,
{
    to.name
}

/// The column `key` of the rows `K` finds, once it is known to find a row by an `N`.
pub const fn found<K: RelationKind, N, F: ColumnType>(key: Column<K::Found, F>) -> ColumnName
where
    F::Scalar: Finds<N>,
{
    key.name
}

/// A relation of `E`, which `K` says the kind of: a constant of the entity, never a field of a row.
///
/// Whatever asks for its rows, they are live, and ones their reader may read: any other is as one
/// that is not there.
pub struct Relation<E, K: RelationKind, R = <K as RelationKind>::To> {
    /// The column of `E` it goes by.
    near: ColumnName,
    /// What a row of `E` holds in it.
    held: fn(&E) -> Value,
    /// The one it goes by of the rows it finds: their key, where none is said.
    far: Option<ColumnName>,
    declared: Option<&'static Declared>,
    asked: RelationCriteria,
    /// What each of its rows is read as, where one adds it to its own.
    read: ReadAs<R>,
    of: PhantomData<fn() -> (E, K)>,
}

impl<E, K: RelationKind> Relation<E, K> {
    /// The one through the columns `near`, which `held` reads off a row, and `far`, of whose rows
    /// `declared` asks more, and `link`, by which one that is a link points to the row it reaches:
    /// `#[entity]` alone writes it, having checked them.
    #[doc(hidden)]
    pub const fn __nestrs_named(
        near: &'static str,
        held: fn(&E) -> Value,
        far: Option<ColumnName>,
        link: Option<ColumnName>,
        declared: Option<&'static Declared>,
    ) -> Self {
        Self {
            near: ColumnName::new(near),
            held,
            far,
            declared,
            asked: RelationCriteria::new(link),
            read: ReadAs::new(<K::To as Entity>::read),
            of: PhantomData,
        }
    }

    /// The field of the column it goes by, a group's where a group holds it.
    #[doc(hidden)]
    pub const fn __nestrs_near(&self) -> &'static str {
        self.near.field()
    }

    /// What its declaration asks, for its entity to say.
    #[doc(hidden)]
    pub fn __nestrs_declared(self) -> Option<&'static Declared> {
        self.declared
    }

    /// The rows one of whose rows meets `condition`: a live one, which their reader may read. It is
    /// true or false of every row, one that reaches none having none.
    ///
    /// Of a relation that chooses its rows, by a bound or as the first in an order, those chosen are
    /// asked and no other: the author whose latest post is about Rust, and not one of whose posts is.
    ///
    /// Of a `BelongsToMany`, `condition` asks the row it reaches, or the link.
    ///
    /// A rule asks it of rows whosever they are, and, where it bars what it finds, under a denial
    /// or a `!`, of deleted ones too: deleting the row a denial names never lifts it. One that
    /// chooses its rows is refused in a rule, since deleting the row it chose would choose another.
    pub fn has<X, By>(&self, condition: Condition<X>) -> Condition<E>
    where
        K: AskedBy<X, By>,
    {
        let mut related = self.clone().related();
        if related.asked.counts_off() {
            related.test = Some(self.asked.node::<K, X, By>(condition));
        } else {
            related = self.clone().filter(condition).related();
            related.asked.unordered();
        }
        Condition::new(Node::Related(Box::new(related)))
    }

    /// The rows it reaches one from, as [`has`](Self::has) says.
    pub fn exists(&self) -> Condition<E> {
        let mut related = self.clone().related();
        related.asked.any();
        Condition::new(Node::Related(Box::new(related)))
    }

    /// How many rows it reaches from each of `E`, its bounds counted in: those a select of them would
    /// answer, live and ones their reader may read.
    ///
    /// It goes wherever a value of the row does, and a rule asks for none.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, HasMany};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Customer {
    ///     id: i64,
    ///     orders: HasMany<Order>,
    /// }
    ///
    /// #[entity]
    /// struct Order {
    ///     id: i64,
    ///     customer_id: i64,
    ///     customer: BelongsTo<Customer>,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let orders = Customer::orders.count();
    /// let best = Repo::<Customer>::unscoped().with(orders.clone()).order_by(orders.desc());
    /// let best: Vec<(Customer, i64)> = best.limit(10).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn count(&self) -> Expression<E, i64>
    where
        K: ToMany,
    {
        let mut related = self.clone().related();
        related.asked.members = Criteria::counting().members;
        related.valued()
    }

    /// What the rows it reaches from each of `E` add up to, as [`count`](Self::count) says which: one
    /// aggregate, which answers what one of a select of them does, `None` for the sum of no row. A
    /// [`BelongsToMany`] adds up its links, and a value of the rows they
    /// reach by the links' own relation, `Post::tags.aggregate(PostTag::tag.select(Tag::votes).max())`.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, Decimal, HasMany};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Customer {
    ///     id: i64,
    ///     orders: HasMany<Order>,
    /// }
    ///
    /// #[entity]
    /// struct Order {
    ///     id: i64,
    ///     total: Decimal,
    ///     paid: bool,
    ///     customer_id: i64,
    ///     customer: BelongsTo<Customer>,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let paid = Customer::orders.filter(Order::paid.eq(true)).aggregate(Order::total.sum());
    /// let customers = Repo::<Customer>::unscoped().select((Customer::id, paid));
    /// let customers: Vec<(i64, Option<Decimal>)> = customers.all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn aggregate<A>(&self, one: A) -> Expression<E, A::Value>
    where
        K: ToMany,
        A: Selectable<Rows<K::Found>, Value: ColumnType>,
    {
        let mut related = self.clone().related();
        one.chosen(&mut related.asked);
        related.valued()
    }

    /// A value of the one row it reaches from each of `E`: `None` where it reaches none, whether that one
    /// is missing, deleted or out of its reader's reach, as where it holds a null.
    ///
    /// The rows whose own meets a condition are found by [`has`](Self::has), which goes by the index of
    /// the one reached; comparing a value of it asks for that value row by row.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, HasMany};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Customer {
    ///     id: i64,
    ///     name: String,
    ///     orders: HasMany<Order>,
    /// }
    ///
    /// #[entity]
    /// struct Order {
    ///     id: i64,
    ///     customer_id: i64,
    ///     customer: BelongsTo<Customer>,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let customer = Order::customer.select(Customer::name);
    /// let orders = Repo::<Order>::unscoped().select((Order::id, customer.clone()));
    /// let orders = orders.order_by(customer.asc().nulls_last()).limit(20);
    /// let orders: Vec<(i64, Option<String>)> = orders.all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn select<V>(&self, one: V) -> Expression<E, Option<<V::Value as ColumnType>::Scalar>>
    where
        K: ToOne,
        V: Selectable<K::To, Value: ColumnType>,
    {
        let mut related = self.clone().related();
        one.chosen(&mut related.asked);
        related.valued()
    }
}

impl<E: Entity, T: Entity> Relation<E, BelongsTo<T>> {
    /// What its entity says of it.
    pub fn info(&self) -> &'static RelationInfo {
        let entity = E::info();
        let goes_by = |relation: &&RelationInfo| entity.columns[relation.key].name != self.near;
        let before = entity.relations.iter().take_while(goes_by);
        &entity.relations[before.count()]
    }
}

impl<E, K: RelationKind, R> Clone for Relation<E, K, R> {
    fn clone(&self) -> Self {
        Self {
            near: self.near,
            held: self.held,
            far: self.far,
            declared: self.declared,
            asked: self.asked.clone(),
            read: self.read.clone(),
            of: PhantomData,
        }
    }
}

impl<E, K: RelationKind, R: 'static> Relation<E, K, R> {
    /// Of the rows it reaches, those that meet `condition` too; `None` for all of them, but where a
    /// write of many finds its rows by it, which is refused. A row left with none stays: a select
    /// drops it where it asks [`exists`](Self::exists). A `BelongsToMany` is asked of the row it reaches, or
    /// of the link, and a condition written in SQL says which: `let old: Condition<Tag> = condition!("…");`.
    pub fn filter<X, By>(mut self, condition: impl RowCondition<X>) -> Self
    where
        K: AskedBy<X, By>,
    {
        self.asked.filter_if::<K, X, By>(condition.condition());
        self
    }

    /// Its rows in `order`, those it leaves equal in the orders after it, then in the one its
    /// declaration says, then by the key: of a `BelongsToMany`, the link's, and `order` is of either.
    pub fn order_by<X, By, N: NullsSaid>(mut self, order: OrderBy<X, N>) -> Self
    where
        K: ToMany + AskedBy<X, By>,
    {
        self.asked.order_by::<K, X, By, N>(order);
        self
    }

    /// At most `limit` of its rows for each row they point to; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self
    where
        K: ToMany,
    {
        self.asked.found.limit(limit.rows());
        self
    }

    /// Past the first `offset` of its rows for each row they point to; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self
    where
        K: ToMany,
    {
        self.asked.found.offset(offset.rows());
        self
    }

    /// Each of its rows, and beside it what `member` adds to it: a relation of theirs, a value
    /// computed over those reached from one row of `E`, or, by the entity's own name, the link to it of a
    /// `BelongsToMany`.
    pub fn with<M, By>(mut self, member: M) -> Relation<E, K, M::Row>
    where
        M: LengthensRelated<K, R, By>,
    {
        let read = member.lengthen(self.read, self.asked.of_reached());
        Relation {
            near: self.near,
            held: self.held,
            far: self.far,
            declared: self.declared,
            asked: self.asked,
            read,
            of: PhantomData,
        }
    }

    /// What a row holds in the column it goes by.
    pub(crate) fn held(&self) -> fn(&E) -> Value {
        self.held
    }

    /// What it asks for, and how each of its rows is read.
    pub(crate) fn parted(self) -> (Related, ReadAs<R>) {
        let read = self.read.clone();
        let (mut found, reached) = self.halves();
        if let Some(mut reached) = reached {
            reached.needed = true;
            found.asked.members.push(Member::Related(Box::new(reached)));
        }
        (found, read)
    }

    /// What it goes by, and all it asks of the rows it finds, of which a link stands where the row it points
    /// to does.
    pub(crate) fn related(self) -> Related {
        let (mut found, reached) = self.halves();
        if let Some(reached) = reached {
            found
                .asked
                .conditions
                .push(Node::Related(Box::new(reached)));
        }
        found
    }

    /// All it asks: what its declaration does, then what its use does.
    fn asking(&self) -> RelationCriteria {
        let mut asked = RelationCriteria::new(self.asked.link);
        if let Some(declared) = self.declared {
            declared.ask(&mut asked);
        }
        let first = !K::MANY && asked.found.is_ordered();
        asked.at_use(self.asked.clone());
        if first {
            asked.found.one();
        }
        asked
    }

    /// What it goes by, and what it asks of the rows it finds. Beside it the same of the row each of these
    /// points to, where they are links.
    pub(crate) fn halves(self) -> (Related, Option<Related>) {
        let RelationCriteria {
            found,
            link,
            reached,
        } = self.asking();
        let found = Related {
            near: self.near,
            far: self.far.unwrap_or_else(key_of::<K::To>),
            target: <K::Found as Entity>::info,
            many: K::MANY,
            asked: found,
            test: None,
            needed: false,
        };
        (
            found,
            link.map(|link| Related::linked::<K::To>(link, reached)),
        )
    }
}

impl<E: Entity, T: Entity, L: Entity> Relation<E, BelongsToMany<T, L>> {
    /// The links by which it reaches rows from the one of `E` whose key is `id`, for a write of them.
    pub fn links_of(self, id: E::Key) -> LinksOf {
        let (asked, near) = (self.asking(), self.far.unwrap_or_else(key_of::<L>));
        let (pinned, alone) = asked.pinned();
        let id = id.into_values().into_iter().map(|id| (near, id));
        let row = Related::linked::<E>(near, Criteria::new());
        // One with no link points to its own row twice, which no key is.
        let reached = Related::linked::<T>(asked.link.unwrap_or(near), Criteria::new());
        LinksOf::new(L::info(), id.chain(pinned).collect(), (row, reached), alone)
    }
}

/// The column a row of `E` is found by.
fn key_of<E: Entity>() -> ColumnName {
    let entity = E::info();
    entity.columns[entity.key[0]].name
}

/// The rows of another entity that hold what a row does, and what is asked of them.
#[derive(Clone)]
pub struct Related {
    /// The column of the row they are related to.
    pub(crate) near: ColumnName,
    /// The one of theirs that holds the same.
    pub(crate) far: ColumnName,
    pub(crate) target: fn() -> &'static EntityInfo,
    /// Whether it reaches as many of them as there are.
    pub(crate) many: bool,
    pub(crate) asked: Criteria,
    /// What is asked of those a bound of `asked` chose.
    pub(crate) test: Option<Node>,
    /// Whether a row that reaches none is left out, where it is read beside it.
    pub(crate) needed: bool,
}

/// One row, and the rows a relation reaches from it.
#[derive(Clone)]
pub struct Origin {
    pub(crate) entity: fn() -> &'static EntityInfo,
    /// That it is that one.
    pub(crate) keyed: Node,
    pub(crate) related: Related,
}

impl PartialEq for Origin {
    fn eq(&self, other: &Self) -> bool {
        let entity = (self.entity)().id == (other.entity)().id;
        entity && self.keyed == other.keyed && self.related == other.related
    }
}

impl Related {
    /// The row of `T` that a link points to by `link`, and what is `asked` of it.
    pub(crate) fn linked<T: Entity>(link: ColumnName, asked: Criteria) -> Self {
        Self::one(link, (T::info, key_of::<T>()), asked)
    }

    /// The row that holds in `far` what the one it is beside does in `near`, and what is `asked` of it.
    pub(crate) fn one(
        near: ColumnName,
        (target, far): (fn() -> &'static EntityInfo, ColumnName),
        asked: Criteria,
    ) -> Self {
        Self {
            near,
            far,
            target,
            many: false,
            asked,
            test: None,
            needed: false,
        }
    }

    /// What `by` is of the row it reaches.
    pub(crate) fn value(mut self, by: Expr) -> Expr {
        // Read into nothing: an order goes by it.
        self.asked.members = vec![Member::Value(by, SqlType::Bool)];
        self.asked.chosen = true;
        Expr::Related(Box::new(self))
    }

    /// Whether it goes to the row `other` does, and asks nothing of it but values.
    pub(crate) fn goes_as(&self, other: &Self) -> bool {
        let to = |one: &Self| (one.near, one.far, one.many, (one.target)().id);
        to(self) == to(other) && self.asked.is_bare() && self.test.is_none()
    }

    /// The value it asks of the rows it reaches.
    fn valued<E, T>(mut self) -> Expression<E, T> {
        self.asked.unordered();
        Expression::new(Expr::Related(Box::new(self)))
    }

    /// Say in `columns` the two it goes by, that of a row of `entity` and that of the ones it
    /// reaches, and all else it asks of these.
    pub(crate) fn asks(&self, entity: &'static EntityInfo, columns: &mut AskedColumns) {
        let Self {
            near,
            far,
            target,
            many: _,
            asked,
            test,
            needed: _,
        } = self;
        let target = target();
        columns.add(entity, *near);
        columns.add(target, *far);
        columns.reached(target, |columns| {
            asked.asks(target, columns);
            test.iter().for_each(|test| test.asks(target, columns));
        });
    }

    /// Whether a statement of its own reads them beside a row: a list, or the first of one, would
    /// answer it once for each. Nor is one joined that its table does not keep whole: the server
    /// computes the rest before it asks who may read it.
    pub(crate) fn is_apart(&self) -> bool {
        let computed = |column: &ColumnInfo| !column.stored;
        let apart = self.many
            || self.asked.is_ordered()
            || self.asked.is_of_each_key()
            || (self.target)().columns.iter().any(computed);
        apart && !self.needed
    }

    /// Whether asking them of a row may fail.
    pub(crate) fn can_fail(&self) -> bool {
        let casts = |member: &Member| member.value().is_some_and(Expr::casts);
        self.asked.can_fail()
            || self.asked.members.iter().any(casts)
            || self.test.as_ref().is_some_and(Node::can_fail)
    }
}

/// The table it reaches alone.
impl fmt::Debug for Related {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Related({:?})", (self.target)().table)
    }
}

/// Its entity is compared by what it is: two addresses may be one function's.
impl PartialEq for Related {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            near,
            far,
            target,
            many,
            asked,
            test,
            needed,
        } = other;
        let by = (self.near, self.far, self.many, self.needed) == (*near, *far, *many, *needed)
            && (self.target)().id == target().id;
        by && self.asked == *asked && self.test == *test
    }
}
