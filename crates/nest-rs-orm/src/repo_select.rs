//! [`RepoSelect`] — the rows of an entity a statement reads.

use std::marker::PhantomData;

use nest_rs_database::__private::{
    Criteria, Entity, Groupable, Lengthens, NullsSaid, OfSelect, OrderBy, ReadAs, Relation,
    RelationKind, RowCondition, RowCount, Rows, Selectable, SoftDeletable, Statement, UnitTurn,
    keyed,
};

use crate::error::RepoError;
use crate::repo_aggregate::RepoAggregate;
use crate::repo_group_by::RepoGroupBy;
use crate::repo_rows::{RepoRows, Told};
use crate::repo_scope::RepoScope;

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
    rows: RepoRows,
    read: ReadAs<R>,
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
        Self {
            rows: RepoRows::new(E::info(), scope),
            read: ReadAs::new(E::read),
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
    /// # async fn read() -> Result<(), RepoError> {
    /// let list = Repo::<Post>::unscoped().select((Post::id, Post::title));
    /// let list: Vec<(i64, String)> = list.order_by(Post::id.desc()).limit(20).all().await?;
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
    /// its turn; or the value an `expression!` computes of it, which a window computes over the rows
    /// the others ask for, their bounds left out.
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
    /// which is a filter a request leaves out.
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
        if let Some(condition) = condition.condition() {
            self.rows.asked.filter(condition);
        }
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

    /// The statement it sends from the unit running here, for a test to read.
    #[doc(hidden)]
    pub fn statement(self) -> Result<Statement, RepoError> {
        Ok(self.rows.statement(Told::Rows)?.0)
    }

    /// Every row it reads.
    pub async fn all(self) -> Result<Vec<R>, RepoError> {
        Box::pin(self.rows.all(Told::Rows, self.read)).await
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

    async fn run_first(mut self) -> Result<Option<R>, RepoError> {
        self.rows.asked.one();
        Ok(self.rows.all(Told::Rows, self.read).await?.pop())
    }

    async fn run_keyed(mut self, id: E::Key) -> Result<Option<R>, RepoError> {
        self.rows.asked.filter(keyed::<E>(id));
        let mut turn = UnitTurn::to_read().await?;
        let (statement, true) = self.rows.statement(Told::Rows)? else {
            return Ok(None);
        };
        let lease = turn.lease().await?;
        Ok(lease
            .one(statement, E::info(), |row| self.read.read(row))
            .await?)
    }
}
