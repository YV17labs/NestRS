use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::str::FromStr;

use nest_rs_pipes::PipeError;
use sea_orm::prelude::Uuid;
use sea_orm::sea_query::{
    Asterisk, Condition, Expr, ExprTrait, Order, Query, Value, ValueType, WindowStatement,
};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DbErr, EntityTrait, IdenStatic, Iterable, ModelTrait,
    PrimaryKeyToColumn, PrimaryKeyTrait, QueryFilter, QueryTrait,
};

use nest_rs_authz::Action;

use crate::contained::{contained, refused};
use crate::error::RepoError;
use crate::readable::{Reached, kept_for_replies};
use crate::repo::{Repo, scope_for};

/// One keyset page. `next_cursor` is the last row's primary key, present only
/// when [`has_more`](Page::has_more).
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Page<M> {
    /// The rows on this page, ascending by primary key.
    pub items: Vec<M>,
    /// Cursor to pass as `after` for the next page — the last row's key, set
    /// only when [`has_more`](Self::has_more).
    pub next_cursor: Option<PageCursor>,
    /// Whether a further page exists (an extra row was over-fetched).
    pub has_more: bool,
}

impl<M> Page<M> {
    /// The page holding `items`, its next page starting after `next_cursor`
    /// when `has_more` — as a service hands on a page whose rows it mapped.
    ///
    /// ```
    /// use nest_rs_seaorm::Page;
    ///
    /// let rows = Page::new(vec![1, 2], None, false);
    /// let shown = Page::new(
    ///     rows.items.iter().map(|id| format!("post {id}")).collect(),
    ///     rows.next_cursor,
    ///     rows.has_more,
    /// );
    /// assert_eq!(shown.items, ["post 1", "post 2"]);
    /// ```
    pub fn new(items: Vec<M>, next_cursor: Option<PageCursor>, has_more: bool) -> Self {
        Self {
            items,
            next_cursor,
            has_more,
        }
    }
}

/// Why a cursor no page issued is refused, never the value a client sent: each
/// edge says it after where it read the cursor, as it places a value its type
/// refused.
const NOT_A_CURSOR: &str = "not a cursor this endpoint issued";

/// Where a keyset page starts: the last key of the page before.
///
/// Its text is the key's own — a UUID's hyphenated form — so a client passes
/// back what a page gave it, and reads any spelling of that UUID back the same.
/// Any other text is refused saying it is not a cursor this endpoint issued,
/// never the text; the reader says where it read it.
///
/// ```
/// use nest_rs_seaorm::PageCursor;
///
/// let cursor: PageCursor = "0195b4a6-4c1c-7d3e-8f00-000000000001".parse()?;
/// assert_eq!(cursor.to_string(), "0195b4a6-4c1c-7d3e-8f00-000000000001");
/// assert!("not-a-cursor".parse::<PageCursor>().is_err());
/// # Ok::<(), nest_rs_pipes::PipeError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PageCursor(Uuid);

impl PageCursor {
    /// The key the page starts after.
    pub(crate) fn key(&self) -> Uuid {
        self.0
    }
}

impl From<Uuid> for PageCursor {
    fn from(key: Uuid) -> Self {
        Self(key)
    }
}

impl fmt::Display for PageCursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.hyphenated(), f)
    }
}

impl FromStr for PageCursor {
    type Err = PipeError;

    #[expect(
        clippy::map_err_ignore,
        reason = "the refusal says what the text is not, never a parser's internals"
    )]
    fn from_str(text: &str) -> Result<Self, PipeError> {
        Uuid::parse_str(text)
            .map(Self)
            .map_err(|_| PipeError::new(NOT_A_CURSOR))
    }
}

impl serde::Serialize for PageCursor {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// The cursor an `after` argument names: `None` when it is absent or empty,
/// the refusal when it is not a cursor.
pub(crate) fn parse_after(after: Option<&str>) -> Result<Option<PageCursor>, PipeError> {
    match after {
        None | Some("") => Ok(None),
        Some(text) => text.parse().map(Some),
    }
}

/// An `after` argument read at the GraphQL edge, a `#[crud]` list's or a
/// relation's: its refusal is the `INVALID_ARGUMENT` field error a malformed
/// id answers there, naming the argument as async-graphql names one its type
/// refused.
#[cfg(feature = "graphql")]
pub fn graphql_page_cursor(after: Option<&str>) -> async_graphql::Result<Option<PageCursor>> {
    parse_after(after).map_err(|refused| {
        nest_rs_graphql::problem_error(
            &nest_rs_core::Problem::new(400, nest_rs_core::code::INVALID_ARGUMENT).with_detail(
                format!(
                    r#"Invalid value for argument "after", {}"#,
                    refused.message()
                ),
            ),
        )
    })
}

/// Clamp the requested page size to the `1..=100` window [`PageParams::limit`]
/// applies.
pub fn clamp_page_size(first: u64) -> u64 {
    first.clamp(1, 100)
}

/// The page size a caller who asked for none gets — on the `?first=` query, on
/// a `#[crud]` list operation, and on an auto-resolved relation.
pub const DEFAULT_PAGE_SIZE: u64 = 20;

/// Hard backstop on `CrudService::list`: no unpaginated read returns more
/// rows than this — a capped result logs a `warn` naming the entity. A
/// collection that can grow past it must paginate (`CrudService::page`).
pub const LIST_CAP: u64 = 1_000;

/// Prefixed so neither alias can collide with a column of the paged entity.
const RANK_ALIAS: &str = "__nest_rs_rank";
const RANKED_ALIAS: &str = "__nest_rs_ranked";

/// Wrap an already-scoped child select so each parent keeps only its own first
/// `limit + 1` rows: rank within the partition, then filter on the rank.
fn rank_per_parent<E: EntityTrait>(
    scoped: sea_orm::Select<E>,
    fk: E::Column,
    pk: E::Column,
    limit: u64,
    after: Option<PageCursor>,
) -> sea_orm::sea_query::SelectStatement {
    let scoped = match after {
        Some(after) => scoped.filter(pk.gt(after.key())),
        None => scoped,
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "a constant holding no value: a window function sea-query has no typed call for"
    )]
    let row_number = Expr::cust("ROW_NUMBER()");
    let mut ranked = scoped.into_query();
    ranked.expr_window_as(
        row_number,
        WindowStatement::partition_by(fk)
            .order_by(pk, Order::Asc)
            .take(),
        RANK_ALIAS,
    );

    let mut windowed = Query::select();
    windowed
        .column(Asterisk)
        .from_subquery(ranked, RANKED_ALIAS)
        .and_where(Expr::col(RANK_ALIAS).lte(limit + 1))
        // The caller buckets rows in arrival order and reads the last one.
        .order_by(fk, Order::Asc)
        .order_by(pk, Order::Asc);
    windowed
}

/// `(items, has_more)` from a `limit + 1` cursor fetch, truncated to `limit`.
pub(crate) fn split_overfetched<M>(mut items: Vec<M>, limit: u64) -> (Vec<M>, bool) {
    let has_more = items.len() as u64 > limit;
    items.truncate(limit as usize);
    (items, has_more)
}

/// `next_cursor` from a finished page: the last row's primary key when there
/// is more to fetch, else `None`.
pub(crate) fn next_cursor_from<M>(
    items: &[M],
    has_more: bool,
    pk: impl FnMut(&M) -> Option<Uuid>,
) -> Option<PageCursor> {
    if has_more {
        items.last().and_then(pk).map(PageCursor::from)
    } else {
        None
    }
}

/// The `?first=&after=` cursor query. An `after` no page issued is refused,
/// never read as the first page.
#[derive(Debug, Clone, serde::Deserialize, schemars::JsonSchema)]
#[non_exhaustive]
pub struct PageParams {
    /// Requested page size; defaults to 20 and is clamped to `1..=100`.
    pub first: Option<u64>,
    /// The cursor a prior page's `next` link carries, passed back as given;
    /// absent or empty for the first page, refused when no page issued it.
    pub after: Option<String>,
}

impl PageParams {
    /// The query asking `first` rows after `after`, as a request spells it.
    ///
    /// ```
    /// use nest_rs_seaorm::PageParams;
    ///
    /// let params = PageParams::new(Some(500), None);
    /// assert_eq!(params.limit(), 100);
    /// assert!(params.cursor()?.is_none());
    /// # Ok::<(), nest_rs_pipes::PipeError>(())
    /// ```
    pub fn new(first: Option<u64>, after: Option<String>) -> Self {
        Self { first, after }
    }

    /// Page size, defaulting to 20 and clamped to `1..=100`.
    pub fn limit(&self) -> u64 {
        clamp_page_size(self.first.unwrap_or(DEFAULT_PAGE_SIZE))
    }

    /// The page's start: `None` when `after` is absent or empty, the refusal
    /// when it is not a cursor a page issued, naming the query parameter.
    pub fn cursor(&self) -> Result<Option<PageCursor>, PipeError> {
        parse_after(self.after.as_deref()).map_err(|refused| {
            PipeError::new(format!("query parameter `after`: {}", refused.message()))
        })
    }
}

impl<E: EntityTrait> Repo<E>
where
    E::PrimaryKey: PrimaryKeyTrait<ValueType = Uuid>,
    E::Model: Send + Sync,
{
    /// A keyset page of readable rows, ascending by primary key, starting after
    /// `after`. Fetches one extra row to decide `has_more` and `next_cursor`.
    /// `extra` is ANDed onto the scope (e.g. a tenant predicate) as one operand,
    /// refused before any statement as [`RepoSelect::filter`](crate::RepoSelect::filter)
    /// refuses a condition.
    pub async fn page(
        first: u64,
        after: Option<PageCursor>,
        extra: Condition,
    ) -> Result<Page<E::Model>, RepoError> {
        let extra = operand::<E>(extra)?;
        let conn = Self::conn()?;
        let limit = clamp_page_size(first);

        let pk_col = Self::keyset_column()?;

        let mut cursor = E::find()
            .filter(scope_for::<E>(Action::Read))
            .filter(extra)
            .cursor_by(pk_col);
        if let Some(after) = after {
            cursor.after(after.key());
        }
        cursor.first(limit + 1);

        let (items, has_more) = split_overfetched(cursor.all(&conn).await?, limit);
        kept_for_replies::<E>(Reached::to(Action::Read), &items).await?;

        let next_cursor = next_cursor_from(&items, has_more, |model| {
            <Uuid as ValueType>::try_from(ModelTrait::get(model, pk_col)).ok()
        });

        Ok(Page {
            items,
            next_cursor,
            has_more,
        })
    }

    /// The column keyset pagination pages by; a `DbErr` for an entity with no
    /// primary key, which SeaORM permits (views, raw tables).
    fn keyset_column() -> Result<E::Column, DbErr> {
        let Some(pk) = E::PrimaryKey::iter().next() else {
            let entity = E::default().table_name();
            tracing::error!(
                target: crate::target::ORM,
                entity,
                "entity has no primary-key column — keyset pagination requires one",
            );
            return Err(DbErr::Custom(format!(
                "entity `{entity}` has no primary-key column; keyset pagination requires one"
            )));
        };
        Ok(pk.into_column())
    }

    /// **One keyset page per parent**, for every key in `keys`, in a single
    /// round trip. The read-side primitive an auto-resolved `has_many` relation
    /// is built on; `extra` is ANDed onto the scope exactly as in
    /// [`page`](Self::page) (e.g. a tenant predicate).
    ///
    /// Every key gets an entry, empty when it has no children. The limit is
    /// applied **per partition** — a single `LIMIT` would starve the parents
    /// sorting last:
    ///
    /// ```sql
    /// SELECT * FROM (
    ///   SELECT …, ROW_NUMBER() OVER (PARTITION BY fk ORDER BY pk) AS rank
    ///   FROM child
    ///   WHERE <ability scope> AND <extra> AND fk IN (…) AND pk > <after>
    /// ) ranked
    /// WHERE rank <= limit + 1
    /// ```
    ///
    /// `ROW_NUMBER() OVER` needs MySQL 8, MariaDB 10.2 or SQLite 3.25.
    pub async fn relation_pages<K>(
        fk: E::Column,
        keys: &[K],
        first: u64,
        after: Option<PageCursor>,
        extra: Condition,
    ) -> Result<HashMap<K, Page<E::Model>>, RepoError>
    where
        K: Clone + Eq + Hash + Into<Value> + ValueType + Send + Sync,
    {
        let mut pages: HashMap<K, Page<E::Model>> = keys
            .iter()
            .map(|key| {
                (
                    key.clone(),
                    Page {
                        items: Vec::new(),
                        next_cursor: None,
                        has_more: false,
                    },
                )
            })
            .collect();
        if pages.is_empty() {
            return Ok(pages);
        }

        let extra = operand::<E>(extra)?;
        let conn = Self::conn()?;
        let limit = clamp_page_size(first);
        let pk_col = Self::keyset_column()?;

        let scoped = E::find()
            .filter(scope_for::<E>(Action::Read))
            .filter(extra)
            .filter(fk.is_in(keys.iter().cloned()));
        let windowed = rank_per_parent(scoped, fk, pk_col, limit, after);

        let statement = conn.get_database_backend().build(&windowed);
        let rows = E::find().from_raw_sql(statement).all(&conn).await?;
        kept_for_replies::<E>(Reached::to(Action::Read), &rows).await?;

        for row in rows {
            let value = ModelTrait::get(&row, fk);
            #[expect(clippy::map_err_ignore, reason = "K::Error is any type, with no Display bound to carry")]
            let key = K::try_from(value).map_err(|_| {
                DbErr::Custom(format!(
                    "relation page: foreign key `{}` on `{}` did not read back as the batch key type",
                    fk.as_str(),
                    std::any::type_name::<E>(),
                ))
            })?;
            let Some(page) = pages.get_mut(&key) else {
                return Err(DbErr::Custom(format!(
                    "relation page: `{}` returned a row outside the requested key set",
                    std::any::type_name::<E>(),
                ))
                .into());
            };
            page.items.push(row);
        }

        for page in pages.values_mut() {
            let (items, has_more) = split_overfetched(std::mem::take(&mut page.items), limit);
            page.next_cursor = next_cursor_from(&items, has_more, |model| {
                <Uuid as ValueType>::try_from(ModelTrait::get(model, pk_col)).ok()
            });
            page.items = items;
            page.has_more = has_more;
        }

        Ok(pages)
    }
}

/// `extra` as the one operand [`RepoSelect::filter`](crate::RepoSelect::filter) makes
/// of a condition, or its refusal.
fn operand<E: EntityTrait>(extra: Condition) -> Result<Condition, DbErr> {
    let operand = contained(extra).map_err(refused::<E>)?;
    Ok(Condition::all().add_option(operand))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::__private::SeaOrmExecutor;

    mod child {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
        #[sea_orm(table_name = "child")]
        pub(super) struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub id: Uuid,
            pub parent_id: Uuid,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    // `DeriveEntityModel` cannot express a keyless entity, so it is written out.
    mod keyless {
        use sea_orm::entity::prelude::*;

        #[derive(Copy, Clone, Default, Debug, DeriveEntity)]
        pub(super) struct Entity;

        impl EntityName for Entity {
            fn table_name(&self) -> &'static str {
                "keyless"
            }
        }

        #[derive(Clone, Debug, PartialEq, DeriveModel, DeriveActiveModel)]
        pub(super) struct Model {
            pub label: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveColumn)]
        pub(super) enum Column {
            Label,
        }

        impl ColumnTrait for Column {
            type EntityName = Entity;

            fn def(&self) -> ColumnDef {
                match self {
                    Self::Label => ColumnType::String(StringLen::None).def(),
                }
            }
        }

        #[derive(Copy, Clone, Debug, EnumIter)]
        pub(super) enum PrimaryKey {}

        impl sea_orm::Iden for PrimaryKey {
            fn unquoted(&self) -> &str {
                match *self {}
            }
        }

        impl sea_orm::IdenStatic for PrimaryKey {
            fn as_str(&self) -> &'static str {
                match *self {}
            }
        }

        impl PrimaryKeyTrait for PrimaryKey {
            type ValueType = Uuid;

            fn auto_increment() -> bool {
                false
            }
        }

        impl PrimaryKeyToColumn for PrimaryKey {
            type Column = Column;

            fn into_column(self) -> Self::Column {
                match self {}
            }

            fn from_column(_: Self::Column) -> Option<Self> {
                None
            }
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub(super) enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    #[test]
    fn an_entity_with_no_primary_key_is_refused_by_name_rather_than_panicking() {
        let logs = nest_rs_testing::LogCapture::install();

        let err = Repo::<keyless::Entity>::keyset_column()
            .expect_err("an entity with no primary key cannot be paged by one");
        let message = err.to_string();
        assert!(
            message.contains("keyless") && message.contains("primary-key"),
            "the error names the entity and the missing column: {message}",
        );

        let event = logs.expect_one(
            crate::target::ORM,
            "entity has no primary-key column — keyset pagination requires one",
        );
        assert_eq!(event.level, "error");
        assert_eq!(
            event.field("entity").as_deref(),
            Some("keyless"),
            "the event names the entity, got {:?}",
            event.fields,
        );
    }

    /// No statement can ask of such a row, and `sea-orm`'s own reading of its key panics.
    #[tokio::test]
    async fn a_row_no_key_names_is_answered_whatever_is_kept_of_another() {
        use std::sync::Arc;

        use nest_rs_authz::__private::{asked_row, install_ability, judge};
        use nest_rs_authz::AbilityBuilder;
        use nest_rs_database::__private::{with_request_executor, withheld_rows};

        let mut rules = AbilityBuilder::new();
        rules.can(Action::Update, keyless::Entity);
        // Two value types the database alone compares.
        rules
            .can(Action::Read, keyless::Entity)
            .when(|p| p.eq(keyless::Column::Label, 7));
        let ability = Arc::new(rules.build().expect("valid rules"));
        let row = keyless::Model { label: "7".into() };
        let answered = install_ability(Arc::clone(&ability), async {
            let another = asked_row::<child::Entity>(&ability, [Uuid::nil().into()]);
            withheld_rows().expect("a unit runs").keep(another, false);
            for reached in [Reached::Otherwise, Reached::to(Action::Read)] {
                let kept = kept_for_replies::<keyless::Entity>(reached, std::slice::from_ref(&row));
                kept.await.expect("no statement is sent");
            }
            judge::<keyless::Entity>(&row).permits(keyless::Column::Label)
        });
        let pool = SeaOrmExecutor::Pool(sea_orm::DatabaseConnection::default()).into();
        assert!(with_request_executor(pool, answered).await);
    }

    #[test]
    fn an_entity_with_a_primary_key_pages_by_it() {
        assert_eq!(
            Repo::<child::Entity>::keyset_column()
                .expect("a keyed entity pages")
                .as_str(),
            child::Column::Id.as_str(),
        );
    }

    fn relation_sql(limit: u64, after: Option<PageCursor>) -> String {
        use sea_orm::sea_query::PostgresQueryBuilder;

        rank_per_parent(
            <child::Entity as EntityTrait>::find(),
            child::Column::ParentId,
            child::Column::Id,
            limit,
            after,
        )
        .to_string(PostgresQueryBuilder)
    }

    /// What `extra` holds goes through the check a select's `filter` makes, on a page
    /// and on a relation's batch alike: one leaving its operand sends nothing.
    #[tokio::test]
    #[expect(clippy::disallowed_methods, reason = "the fragment under test")]
    async fn a_page_refuses_an_extra_condition_leaving_its_operand_before_any_statement() {
        let pool = SeaOrmExecutor::Pool(sea_orm::DatabaseConnection::default()).into();
        let widening = || Condition::all().add(Expr::cust("1 = 1) OR (1 = 1"));
        let refused =
            |answer: &RepoError| answer.to_string().contains("refused before any statement");

        let (page, pages) = nest_rs_database::__private::with_job_executor(pool, async {
            let page = Repo::<child::Entity>::page(10, None, widening()).await;
            let pages = Repo::<child::Entity>::relation_pages(
                child::Column::ParentId,
                &[Uuid::nil()],
                10,
                None,
                widening(),
            )
            .await;
            (page.map(drop), pages.map(drop))
        })
        .await;
        assert!(page.as_ref().is_err_and(refused), "{page:?}");
        assert!(pages.as_ref().is_err_and(refused), "{pages:?}");
    }

    #[test]
    fn relation_pages_ranks_within_each_parent() {
        let sql = relation_sql(2, None);
        assert!(
            sql.contains(r#"ROW_NUMBER() OVER ( PARTITION BY "parent_id" ORDER BY "id" ASC )"#),
            "the limit must be applied per parent, not to the result set: {sql}",
        );
    }

    #[test]
    fn relation_pages_keeps_one_row_beyond_the_page_to_decide_has_more() {
        assert!(
            relation_sql(2, None).contains(r#""__nest_rs_rank" <= 3"#),
            "{}",
            relation_sql(2, None),
        );
    }

    #[test]
    fn relation_pages_orders_parents_together_and_rows_by_key() {
        let sql = relation_sql(5, None);
        assert!(
            sql.contains(r#"ORDER BY "parent_id" ASC, "id" ASC"#),
            "buckets are filled in arrival order, so the SQL must group and sort them: {sql}",
        );
    }

    #[test]
    fn relation_pages_applies_the_cursor_inside_the_ranking() {
        // Applied outside, a parent's rank would count rows the caller already
        // has, and page 2 would come back short.
        let after = PageCursor::from(Uuid::now_v7());
        let sql = relation_sql(2, Some(after));
        let (inner, outer) = sql
            .split_once(r#") AS "__nest_rs_ranked""#)
            .expect("the ranked subquery is aliased");
        assert!(inner.contains(r#""id" > "#), "{sql}");
        assert!(!outer.contains(r#""id" > "#), "{sql}");
    }

    fn params(first: Option<u64>, after: Option<&str>) -> PageParams {
        PageParams {
            first,
            after: after.map(str::to_owned),
        }
    }

    #[test]
    fn limit_defaults_to_20() {
        assert_eq!(params(None, None).limit(), 20);
    }

    #[test]
    fn limit_clamps_zero_up_to_one() {
        assert_eq!(params(Some(0), None).limit(), 1);
    }

    #[test]
    fn limit_clamps_above_one_hundred() {
        assert_eq!(params(Some(1_000), None).limit(), 100);
    }

    #[test]
    fn limit_passes_through_in_range_values() {
        assert_eq!(params(Some(50), None).limit(), 50);
    }

    #[test]
    fn a_cursor_no_page_issued_is_refused_naming_after_never_the_value() {
        for sent in [
            "zzz",
            "0195b4a6-4c1c-7d3e-8f00",
            "0195b4a6-4c1c-7d3e-8f00-00000000000g",
        ] {
            let refused = params(None, Some(sent))
                .cursor()
                .expect_err("a cursor no page issued is refused");
            assert_eq!(
                refused.message(),
                "query parameter `after`: not a cursor this endpoint issued",
                "said where the query carried it, as a value its type refused is",
            );
            assert!(
                refused.details().is_none(),
                "one value, not a form: {refused}"
            );
            let parsed = sent
                .parse::<PageCursor>()
                .expect_err("a cursor no page issued is refused");
            assert_eq!(
                parsed.message(),
                "not a cursor this endpoint issued",
                "the type says why; whoever read it says where",
            );
        }
    }

    #[test]
    fn an_absent_or_empty_cursor_is_the_first_page() {
        assert_eq!(params(None, None).cursor().expect("absent"), None);
        assert_eq!(params(None, Some("")).cursor().expect("empty"), None);
    }

    #[test]
    fn a_cursor_round_trips_through_its_text() {
        let cursor = PageCursor::from(Uuid::now_v7());
        let text = cursor.to_string();
        assert_eq!(text, cursor.key().hyphenated().to_string());
        assert_eq!(text.parse::<PageCursor>().expect("its own text"), cursor);
        assert_eq!(
            params(None, Some(&text)).cursor().expect("a page's cursor"),
            Some(cursor),
        );
    }

    #[test]
    fn a_cursor_reads_every_spelling_of_its_key() {
        let cursor = PageCursor::from(Uuid::now_v7());
        let key = cursor.key();
        for spelling in [
            key.simple().to_string(),
            key.braced().to_string(),
            key.urn().to_string(),
            key.hyphenated().to_string().to_uppercase(),
        ] {
            assert_eq!(spelling.parse::<PageCursor>().expect(&spelling), cursor);
        }
    }

    #[test]
    fn a_cursor_serializes_as_its_text() {
        let cursor = PageCursor::from(Uuid::now_v7());
        assert_eq!(
            serde_json::to_value(&cursor).expect("a cursor serializes"),
            serde_json::Value::String(cursor.to_string()),
        );
    }

    #[test]
    fn clamp_page_size_matches_params_window() {
        assert_eq!(clamp_page_size(0), 1);
        assert_eq!(clamp_page_size(1), 1);
        assert_eq!(clamp_page_size(20), 20);
        assert_eq!(clamp_page_size(100), 100);
        assert_eq!(clamp_page_size(u64::MAX), 100);
    }

    #[test]
    fn split_overfetched_under_limit_has_no_more() {
        let (items, more) = split_overfetched(vec![1, 2, 3], 5);
        assert_eq!(items, vec![1, 2, 3]);
        assert!(!more);
    }

    #[test]
    fn split_overfetched_exactly_at_limit_has_no_more() {
        let (items, more) = split_overfetched(vec![1, 2, 3], 3);
        assert_eq!(items, vec![1, 2, 3]);
        assert!(!more);
    }

    #[test]
    fn split_overfetched_over_limit_drops_the_probe_row_and_flags_more() {
        let (items, more) = split_overfetched(vec![1, 2, 3, 4], 3);
        assert_eq!(items, vec![1, 2, 3], "the probe row is truncated");
        assert!(
            more,
            "an over-fetched row means there is at least one more page"
        );
    }

    #[test]
    fn split_overfetched_empty_is_a_terminal_empty_page() {
        let (items, more) = split_overfetched::<i32>(vec![], 10);
        assert!(items.is_empty());
        assert!(!more);
    }

    #[test]
    fn next_cursor_from_returns_last_pk_when_more_to_fetch() {
        let cursor = Uuid::now_v7();
        let next = next_cursor_from(&[1, 2, 3], true, |_| Some(cursor));
        assert_eq!(next, Some(PageCursor::from(cursor)));
    }

    #[test]
    fn next_cursor_from_returns_none_on_a_terminal_page() {
        let mut calls = 0;
        let next = next_cursor_from(&[1, 2, 3], false, |_| {
            calls += 1;
            Some(Uuid::now_v7())
        });
        assert_eq!(next, None);
        assert_eq!(calls, 0, "the pk closure must not run on a terminal page");
    }

    #[test]
    fn next_cursor_from_handles_a_pk_extractor_returning_none() {
        let next = next_cursor_from(&[1, 2, 3], true, |_| None);
        assert_eq!(next, None);
    }

    #[test]
    fn next_cursor_from_on_empty_with_has_more_is_none() {
        let next = next_cursor_from::<i32>(&[], true, |_| Some(Uuid::now_v7()));
        assert_eq!(next, None);
    }

    #[test]
    fn next_cursor_from_passes_the_last_item_to_the_pk_closure() {
        let cursor = Uuid::now_v7();
        let mut seen = None;
        let next = next_cursor_from(&[10, 20, 30], true, |m| {
            seen = Some(*m);
            Some(cursor)
        });
        assert_eq!(next, Some(PageCursor::from(cursor)));
        assert_eq!(seen, Some(30), "the closure receives the LAST item");
    }

    #[test]
    fn page_params_derives_clone_and_debug() {
        let p = params(Some(10), Some("not-a-uuid"));
        let cloned = p.clone();
        assert_eq!(cloned.first, Some(10));
        assert_eq!(cloned.after.as_deref(), Some("not-a-uuid"));
        assert!(format!("{p:?}").contains("not-a-uuid"));
    }
}
