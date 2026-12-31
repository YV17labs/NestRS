//! [`RepoSelect`] — the rows of an entity a statement reads.

use std::marker::PhantomData;

use nest_rs_database::__private::{
    Condition, Criteria, Entity, Expr, Groupable, Lengthens, Listed, NullsSaid, OfSelect, OneValue,
    OrderBy, ReadAs, Relation, RelationKind, RowCondition, RowCount, RowLock, Rows, Selectable,
    SoftDeletable, Statement, Subquery, UnionRow, Values, Writable, keyed,
};

use crate::error::RepoError;
use crate::repo_aggregate::RepoAggregate;
use crate::repo_chunks::RepoChunks;
use crate::repo_group_by::RepoGroupBy;
use crate::repo_lock::RepoLock;
use crate::repo_rows::{RepoRows, Told};
use crate::repo_scope::RepoScope;
use crate::repo_union::{RepoUnion, UnionSide};

/// The rows of `E` that [`Repo`](crate::repo::Repo) lets through, narrowed, put in an order and
/// counted off by its own methods. Whose they are is read off the unit it runs in, when it runs.
///
/// ```
/// use nest_rs_orm::__private::Repo;
/// use nest_rs_orm_macros::entity;
///
/// #[entity]
/// struct Post {
///     id: i64,
///     title: String,
/// }
///
/// let page = Repo::<Post>::unscoped().filter(Post::title.eq("Rust")).limit(20);
/// assert_eq!(
///     page.statement().unwrap().text(),
///     concat!(
///         r#"SELECT t1."id", t1."title" FROM "post" AS t1 "#,
///         r#"WHERE t1."title" OPERATOR(pg_catalog.=) $1::pg_catalog.text LIMIT $2::pg_catalog.int8"#,
///     )
/// );
/// ```
#[must_use = "nothing is read until it runs"]
pub struct RepoSelect<E, R = E> {
    pub(crate) rows: RepoRows,
    pub(crate) read: ReadAs<R>,
    of: PhantomData<fn() -> E>,
}

impl<E, R> Clone for RepoSelect<E, R> {
    fn clone(&self) -> Self {
        Self {
            rows: self.rows.clone(),
            read: self.read.clone(),
            of: PhantomData,
        }
    }
}

impl<E: Entity> RepoSelect<E> {
    pub(crate) fn new(scope: RepoScope) -> Self {
        Self::of_criteria(scope, Criteria::default(), ReadAs::new(E::read))
    }

    /// Those `asked` asks for, each read as `read` says.
    pub(crate) fn of_criteria<R>(
        scope: RepoScope,
        asked: Criteria,
        read: ReadAs<R>,
    ) -> RepoSelect<E, R> {
        let mut rows = RepoRows::new(E::info(), scope);
        rows.asked = asked;
        RepoSelect {
            rows,
            read,
            of: PhantomData,
        }
    }

    /// The same rows, and the ones a soft delete stamped.
    pub(crate) fn with_deleted(mut self) -> Self
    where
        E: SoftDeletable,
    {
        self.rows.deleted = true;
        self
    }

    /// `values` of each row, in the place of the row: a column, an `expression!`, or a tuple of two to
    /// eight of them. All else stands, the order, the bounds and what `with` adds, after the values.
    ///
    /// One value of each is what a condition of another select looks in, by `is_in` and `not_in`: the
    /// rows of this one's own caller, whoever asks the other.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     title: String,
    ///     body: String,
    /// }
    ///
    /// #[entity]
    /// struct Comment {
    ///     id: i64,
    ///     post_id: i64,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let list = Repo::<Post>::unscoped().select((Post::id, Post::title));
    /// let list: Vec<(i64, String)> = list.order_by(Post::id.desc()).limit(20).all().await?;
    ///
    /// let untitled = Repo::<Post>::unscoped().filter(Post::title.eq("")).select(Post::id);
    /// let of_them = Repo::<Comment>::unscoped().filter(Comment::post_id.is_in(untitled));
    /// # Ok(())
    /// # }
    /// ```
    pub fn select<V: Selectable<E>>(self, values: V) -> RepoSelect<E, V::Value> {
        self.reading(|asked, _| asked.select::<E, V>(values))
    }

    /// What the rows it asks for add up to, those within its bounds alone: an aggregate of a column
    /// or of an expression, or a tuple of two to eight of them. What each is where there is no row,
    /// [`Rows`] says.
    ///
    /// They are one answer: a text that adds nothing up, and so answers each row or none, is an
    /// error.
    ///
    /// ```
    /// use nest_rs_database::__private::Decimal;
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Order {
    ///     id: i64,
    ///     total: Decimal,
    ///     paid: bool,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let paid = Repo::<Order>::unscoped().filter(Order::paid.eq(true));
    /// let (orders, total): (i64, Option<Decimal>) = paid
    ///     .aggregate((Order::id.count(), Order::total.sum()))
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn aggregate<V: Selectable<Rows<E>>>(self, values: V) -> RepoAggregate<V::Value> {
        let mut asked = Criteria::new();
        let read = asked.select::<Rows<E>, V>(values);
        RepoAggregate::of(self.rows, asked, read)
    }

    /// A row for each group of those it asks for, the ones holding the same `keys`: a column, an
    /// expression, or a tuple of two to eight of them, which it answers. [`RepoGroupBy`] says what
    /// each group answers beside them, and which groups.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     author_id: i64,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let by_author = Repo::<Post>::unscoped().group_by(Post::author_id);
    /// let by_author: Vec<(i64, i64)> = by_author.with(Post::id.count()).all().await?;
    /// // Each author of a post once.
    /// let authors: Vec<i64> = Repo::<Post>::unscoped().group_by(Post::author_id).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn group_by<K: Groupable<E>>(self, keys: K) -> RepoGroupBy<E, K::Value> {
        RepoGroupBy::new(self.rows, keys)
    }
}

impl<E: Entity, R: Send + 'static> RepoSelect<E, R> {
    /// Each row, and beside it what `member` adds to it: the one row a relation reaches, as an
    /// `Option`, or a `Vec` of those one reaches, each a row or a row and what was added to it in
    /// its turn; or a value of it, which a window computes over the rows the others ask for, their bounds
    /// left out: an `expression!`, what the rows of a relation add up to, `Author::posts.count()`, or
    /// whether it meets a condition.
    ///
    /// The rows, their number and their order are the same with it and without: a related row that is
    /// deleted, that its caller may not read or that is not there is `None`, or is not in the list,
    /// and the three are alike.
    ///
    /// The row a key finds is joined, and a list read by one statement more, however many rows there
    /// are: whole, unless the relation says a `limit`, which is each row's own.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, HasMany};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Author {
    ///     id: i64,
    ///     name: String,
    ///     posts: HasMany<Post>,
    /// }
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     author_id: i64,
    ///     author: BelongsTo<Author>,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let posts = Repo::<Post>::unscoped().with(Post::author).all().await?;
    /// for (post, author) in posts {
    ///     println!("{} {:?}", post.id, author.map(|author| author.name));
    /// }
    /// let last = Author::posts.order_by(Post::id.desc()).limit(3);
    /// for (author, posts) in Repo::<Author>::unscoped().with(last).all().await? {
    ///     println!("{} {}", author.name, posts.len());
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn with<M: Lengthens<E, R>>(self, member: M) -> RepoSelect<E, M::Row> {
        self.reading(|asked, read| member.lengthen(read, asked))
    }

    /// The same rows, each read as `read` says, what it asks for being asked.
    fn reading<V>(
        mut self,
        read: impl FnOnce(&mut Criteria, ReadAs<R>) -> ReadAs<V>,
    ) -> RepoSelect<E, V> {
        let read = read(&mut self.rows.asked, self.read);
        RepoSelect {
            rows: self.rows,
            read,
            of: PhantomData,
        }
    }

    /// The rows that `relation` reaches from the one whose key is `parent` too, in the order the
    /// relation says where no other is said.
    ///
    /// Where that one is deleted, or its caller may not read it, it has none: their number would tell
    /// that it is there.
    ///
    /// ```
    /// use nest_rs_database::__private::{BelongsTo, HasMany};
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Author {
    ///     id: i64,
    ///     posts: HasMany<Post>,
    /// }
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     author_id: i64,
    ///     author: BelongsTo<Author>,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let posts = Repo::<Post>::unscoped().of(Author::posts, 7);
    /// let last = posts.order_by(Post::id.desc()).limit(20).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn of<P, K>(mut self, relation: Relation<P, K>, parent: P::Key) -> Self
    where
        P: Entity,
        K: RelationKind<To: OfSelect<E>>,
    {
        self.rows.asked.of(relation, parent);
        self
    }

    /// The rows that meet `condition` too, whatever the filters before it; `None` for all of them,
    /// which is a filter a request leaves out. A write of many that finds its rows by one of these
    /// selects is refused.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     author_id: i64,
    ///     draft: bool,
    /// }
    ///
    /// # async fn read(author: Option<i64>) -> Result<(), RepoError> {
    /// let posts = Repo::<Post>::unscoped().filter(Post::draft.eq(false));
    /// let posts = posts.filter(author.map(|id| Post::author_id.eq(id))).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn filter(mut self, condition: impl RowCondition<E>) -> Self {
        self.rows.asked.filter_if(condition.condition());
        self
    }

    /// The rows in `order`, those it leaves equal in the orders after it, then by the key,
    /// so that two reads answer one order.
    pub fn order_by<N: NullsSaid>(mut self, order: OrderBy<E, N>) -> Self {
        self.rows.asked.order_by(order);
        self
    }

    /// At most `limit` rows; `None` for all of them.
    pub fn limit(mut self, limit: impl RowCount) -> Self {
        self.rows.asked.limit(limit.rows());
        self
    }

    /// Past the first `offset` rows; `None` for none skipped.
    pub fn offset(mut self, offset: impl RowCount) -> Self {
        self.rows.asked.offset(offset.rows());
        self
    }

    /// How many rows [`all`](Self::all) would answer, its bounds counted in. What is asked of each
    /// beside them is not, and asks nothing of who reads.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Post {
    ///     id: i64,
    ///     draft: bool,
    /// }
    ///
    /// # async fn read() -> Result<(), RepoError> {
    /// let drafts = Repo::<Post>::unscoped().filter(Post::draft.eq(true));
    /// let total: u64 = drafts.clone().count().await?;
    /// let page: Vec<Post> = drafts.order_by(Post::id.desc()).limit(20).all().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn count(mut self) -> RepoAggregate<u64> {
        self.rows.asked.bare();
        RepoAggregate::count(self.rows)
    }

    /// Whether [`all`](Self::all) would answer a row, as [`count`](Self::count) says how many.
    ///
    /// ```
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct User {
    ///     id: i64,
    ///     email: String,
    /// }
    ///
    /// # async fn taken(email: String) -> Result<bool, RepoError> {
    /// let of_it = Repo::<User>::unscoped().filter(User::email.eq(email));
    /// of_it.exists().await
    /// # }
    /// ```
    pub fn exists(mut self) -> RepoAggregate<bool> {
        self.rows.asked.bare();
        RepoAggregate::exists(self.rows)
    }

    /// The rows it answers and those `other` does, two alike among them all being one.
    pub fn union(self, other: impl UnionSide<R>) -> RepoUnion<E, R>
    where
        R: UnionRow,
    {
        RepoUnion::of(self.rows.subquery(None), self.read).union(other)
    }

    /// The rows it answers and those `other` does, each of them.
    pub fn union_all(self, other: impl UnionSide<R>) -> RepoUnion<E, R>
    where
        R: UnionRow,
    {
        RepoUnion::of(self.rows.subquery(None), self.read).union_all(other)
    }

    /// The same rows in the order of the key, `size` at a time, each `next` answering some: what
    /// [`all`](Self::all) would, end to end, and never more in memory than a piece.
    ///
    /// The key goes up, or down where `order_by` says so of it. No other order is taken, since the loop
    /// may move a row in it, nor a window; the order a relation brings gives way. All else stands, a
    /// `limit` and an `offset` being those of the whole.
    ///
    /// Each piece is a statement of its own, which starts after the last key read: a row is answered
    /// once, though the loop changes or erases it, and one inserted meanwhile is answered where it is
    /// ahead. A loop that inserts into the table it walks so goes down, or never ends. A piece is
    /// under the bound of a statement and the rules of the unit that asks for it, and one refused is
    /// asked again by the next `next`.
    ///
    /// Outside a transaction no connection is held between two pieces. Inside one the whole walk is
    /// the transaction's, so a long one belongs in a job that says `transactional = false`, and writes
    /// what each piece asks for in an [`atomic`](fn@nest_rs_database::atomic).
    ///
    /// ```
    /// use nest_rs_database::__private::Timestamp;
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct User {
    ///     id: i64,
    ///     last_seen_at: Timestamp,
    ///     active: bool,
    /// }
    ///
    /// # async fn close(then: Timestamp) -> Result<(), RepoError> {
    /// let users = || Repo::<User>::unscoped();
    /// let mut unseen = users().filter(User::last_seen_at.lt(then)).chunks(500);
    /// while let Some(unseen) = unseen.next().await? {
    ///     let ids = unseen.into_iter().map(|user| user.id);
    ///     users().update_many(User::id.is_in(ids)).set(User::active, false).await?;
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn chunks(self, size: u64) -> RepoChunks<E, R>
    where
        E: Writable,
    {
        RepoChunks::new(self, size)
    }

    /// The same rows, held until the transaction ends, or the [`atomic`](fn@nest_rs_database::atomic)
    /// they are read in is undone: a row read to be written, which nobody writes between the two.
    ///
    /// No other transaction changes, deletes or locks them meanwhile. Any reads them, and inserts rows
    /// that point to them. Only the rows it answers are held, never those `with` adds nor those it did
    /// not reach, and no grant to write them is asked for: the scope says which rows, the lock what is
    /// held on them.
    ///
    /// One that another transaction holds is waited for, unless [`skip_locked`](RepoLock::skip_locked)
    /// or [`no_wait`](RepoLock::no_wait) says otherwise, and until the bound of the statement:
    /// [`QueryCanceled`](RepoError::QueryCanceled). One that changed meanwhile is answered as it now is,
    /// at the place it had, or left out where it no longer meets what is asked, the next one taking its
    /// place under a `limit`.
    ///
    /// They are locked in the order the select says, and in that of the key where it says none, so that
    /// two units that lock the same rows do not each wait for the other. An `offset` is refused, since
    /// the rows it passes over would be locked too, and so is a unit that runs without a transaction.
    ///
    /// ```
    /// use nest_rs_database::__private::Timestamp;
    /// use nest_rs_orm::__private::{Repo, RepoError};
    /// use nest_rs_orm_macros::entity;
    ///
    /// #[entity]
    /// struct Export {
    ///     id: i64,
    ///     started_at: Option<Timestamp>,
    /// }
    ///
    /// # async fn start(id: i64, now: Timestamp) -> Result<(), RepoError> {
    /// let exports = || Repo::<Export>::unscoped();
    /// let export = exports().for_update().find_by_id(id).await?;
    /// if export.is_some_and(|export| export.started_at.is_none()) {
    ///     exports().update(id).set(Export::started_at, now).await?;
    /// }
    /// // The next one nobody works on.
    /// let next = exports().filter(Export::started_at.is_null()).for_update().skip_locked();
    /// let next: Option<Export> = next.one().await?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn for_update(self) -> RepoLock<E, R>
    where
        E: Writable,
    {
        RepoLock::new(self, RowLock::Update)
    }

    /// The same as [`for_update`](Self::for_update), but that others may hold them so too: they stay as
    /// they were read, and nobody changes them.
    pub fn for_share(self) -> RepoLock<E, R>
    where
        E: Writable,
    {
        RepoLock::new(self, RowLock::Share)
    }

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        Ok(self.rows.statement(Told::Rows)?.0)
    }

    /// Every row it reads.
    pub async fn all(self) -> Result<Vec<R>, RepoError> {
        Box::pin(self.run()).await
    }

    /// The first row it reads.
    pub async fn one(self) -> Result<Option<R>, RepoError> {
        Box::pin(self.run_first()).await
    }

    /// The row whose key is `id`, where it is one of them. Where the table lets several rows hold
    /// it, that is refused, as a write of it is.
    pub async fn find_by_id(self, id: E::Key) -> Result<Option<R>, RepoError> {
        Box::pin(self.run_keyed(id)).await
    }

    async fn run(self) -> Result<Vec<R>, RepoError> {
        let read = self.read;
        self.rows.all(Told::Rows, |row| read.read(row)).await
    }

    async fn run_first(mut self) -> Result<Option<R>, RepoError> {
        self.rows.asked.one();
        Ok(self.run().await?.pop())
    }

    async fn run_keyed(mut self, id: E::Key) -> Result<Option<R>, RepoError> {
        self.rows.asked.filter(keyed::<E>(id));
        let mut turn = self.rows.turn().await?;
        let (statement, true) = self.rows.statement(Told::Rows)? else {
            return Ok(None);
        };
        let lease = turn.lease().await?;
        Ok(lease
            .one(statement, E::info(), |row| self.read.read(row))
            .await?)
    }
}

impl<F: Entity, R> UnionSide<R> for RepoSelect<F, R> {
    fn side(self) -> Subquery {
        self.rows.subquery(None)
    }
}

/// What a condition looks in: the values it answers, the nulls of them being none.
#[diagnostic::do_not_recommend]
impl<F: Entity, T: Listed, R: OneValue<T>> Values<T> for RepoSelect<F, R> {
    fn hold<E>(self, held: Expr, nullable: bool) -> Condition<E> {
        self.rows.subquery(None).holds(held, nullable)
    }
}
