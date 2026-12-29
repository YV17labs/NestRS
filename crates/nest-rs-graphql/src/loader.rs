//! Request-scoped DataLoaders, discovered at link time.
//!
//! `#[dataloader]` generates one batching loader per method and submits a
//! [`GraphqlLoaderRegistration`]; [`LoaderSeeds`] rebuilds it per request and
//! seeds it into the GraphQL context for a field to read. A field whose
//! resolver reads one — an exposed relation, a `#[field_resolver]`'s
//! `&DataLoader<L>` parameter — submits a [`GraphqlRelationRegistration`], a
//! root field's parameter a [`GraphqlRootLoaderRegistration`], so a served field
//! whose loader's owner the app does not reach refuses the boot rather than
//! every query selecting it.
//!
//! async-graphql runs every batch on a task of its own, so batches run in the
//! `/graphql` mount's [`DetachedWork`], which the transport stops at the close
//! of its shutdown window.

use std::any::TypeId;
use std::collections::HashMap;
use std::convert::Infallible;
use std::hash::Hash;
use std::sync::{Arc, Weak};

use async_graphql::dataloader::Loader;
use async_graphql::{Context, Request};
use futures_util::future::Either;
use nest_rs_core::__private::AnswerContext;
use nest_rs_core::{
    Container, Continuation, Failure, ReachableProviders, RequestContinuation,
    UngatedDiscoveryError, anyhow,
};
use nest_rs_http::DetachedWork;
use tracing::Instrument;

use crate::context::held_by;
use crate::error::{FieldFailure, UnseededLoader};
use crate::operation::field_name;
use crate::resolver::{ServedObjects, import_remedy};

/// One DataLoader registration, module-gated by its owner's reachability:
/// `container.get::<Owner>()` would panic at request time otherwise.
pub struct GraphqlLoaderRegistration {
    /// The `#[dataloader]` owner's type, read against the reachable providers.
    pub owner_type_id: fn() -> TypeId,
    /// Attach the owner's loaders to the request's data.
    pub seed: LoaderSeed,
}

inventory::collect!(GraphqlLoaderRegistration);

/// The provider a `#[dataloader]` loader batches through, which a field
/// reading the loader needs the app to reach — said by a function, since the
/// provider may be private where its loader is not.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is no loader `#[dataloader]` generated, so the boot cannot check that the app reaches what it batches through",
    note = "write the batch as a method of a `#[dataloader]` impl block, and name the loader it generates, `{{Owner}}{{PascalMethod}}`"
)]
pub trait LoaderOwner {
    /// The `#[dataloader]` impl block's own type, and its name as
    /// `std::any::type_name` spells it.
    fn owner() -> (TypeId, &'static str);
}

/// One field whose resolver reads a loader — an exposed relation, a
/// `#[field_resolver]`'s `&DataLoader<L>` parameter — with the object it is
/// served on: the schema build refuses it when that object is served and the
/// loader's owner is not reached.
pub struct GraphqlRelationRegistration {
    /// The object the field is served on, as `std::any::type_name` spells it.
    pub parent: fn() -> &'static str,
    /// The field's GraphQL name.
    pub field: &'static str,
    /// What declares the field — the relation's entity, the field resolver's
    /// parent — as `std::any::type_name` spells it.
    pub entity: fn() -> &'static str,
    /// The loader's owner type, read against the reachable providers, and its
    /// name ([`LoaderOwner::owner`]).
    pub owner: fn() -> (TypeId, &'static str),
    /// Where the field is declared (`module_path!()`), which tells the app's
    /// own declaration from a dependency's.
    pub origin: &'static str,
}

inventory::collect!(GraphqlRelationRegistration);

/// One root field whose method reads a loader — a `#[query]`, `#[mutation]`,
/// `#[subscription]` or `#[entity]`'s `&DataLoader<L>` parameter. The schema
/// serves it whenever the app reaches its resolver, and an `#[entity]` is no
/// field of any object, so it is read against the resolver, never the objects.
pub struct GraphqlRootLoaderRegistration {
    /// The resolver declaring the field, read against the reachable providers,
    /// and its name.
    pub resolver: fn() -> (TypeId, &'static str),
    /// The field as a chain's log line and a refusal name it (`query label`).
    pub field: &'static str,
    /// The loader's owner type, read against the reachable providers, and its
    /// name ([`LoaderOwner::owner`]).
    pub owner: fn() -> (TypeId, &'static str),
    /// Where the field is declared (`module_path!()`), which tells the app's
    /// own declaration from a dependency's.
    pub origin: &'static str,
}

inventory::collect!(GraphqlRootLoaderRegistration);

/// The `L` loader of the operation `ctx` resolves a field of. Its absence fails the field,
/// never panics: the schema build refuses a field whose loader's owner the app does not reach,
/// so only a schema no `GraphqlModule` built gets here, and the type goes on the operator's
/// line, never to the client.
pub fn seeded_loader<'c, L>(ctx: &Context<'c>) -> Result<&'c DataLoader<L>, FieldFailure>
where
    L: Send + Sync + 'static,
{
    ctx.data_opt().ok_or_else(|| {
        FieldFailure::unanswered(Failure::from(UnseededLoader {
            field: field_name(ctx).to_owned(),
            loader: std::any::type_name::<L>(),
        }))
    })
}

/// The loader `L` a `#[dataloader]` method generated, one an operation, which a field's
/// `&DataLoader<L>` parameter reads: the keys its fields ask for load in one batch.
///
/// Each key is read under the ability in force where it was asked, [`with_ability`]'s
/// included, so a batch runs its method once for the keys asked under each. One whose
/// operation is gone starts no further call.
///
/// [`with_ability`]: https://docs.rs/nest-rs-authz/latest/nest_rs_authz/fn.with_ability.html
///
/// ```
/// use std::collections::HashMap;
/// use std::convert::Infallible;
/// use nest_rs_core::{injectable, module};
/// use nest_rs_graphql::async_graphql::SimpleObject;
/// use nest_rs_graphql::{DataLoader, GraphqlModule, dataloader, operations, resolver};
///
/// #[injectable]
/// #[derive(Default)]
/// struct PostsService;
///
/// #[dataloader]
/// impl PostsService {
///     async fn count_by_author(&self, authors: &[i32]) -> HashMap<i32, i32> {
///         authors.iter().map(|author| (*author, author * 10)).collect()
///     }
/// }
///
/// #[derive(SimpleObject)]
/// #[graphql(complex)]
/// struct Author {
///     id: i32,
/// }
///
/// #[resolver]
/// struct AuthorsResolver;
///
/// #[operations]
/// impl AuthorsResolver {
///     #[query]
///     #[public]
///     async fn authors(&self) -> Vec<Author> {
///         vec![Author { id: 1 }, Author { id: 2 }]
///     }
///
///     #[field_resolver]
///     async fn posts(
///         &self,
///         author: &Author,
///         counts: &DataLoader<PostsServiceCountByAuthor>,
///     ) -> Result<i32, Infallible> {
///         Ok(counts.load_one(author.id).await?.unwrap_or_default())
///     }
/// }
/// # #[module(imports = [GraphqlModule], providers = [PostsService, AuthorsResolver])]
/// # struct AppModule;
/// #
/// # #[nest_rs_core::main]
/// # async fn main() -> nest_rs_core::anyhow::Result<()> {
/// # let app = nest_rs_testing::TestApp::for_module::<AppModule>().await?;
/// # let resp = app.http().post("/graphql")
/// #     .body_json(&serde_json::json!({ "query": "{ authors { posts } }" })).send().await;
/// # let reply: serde_json::Value = resp.json().await.value().deserialize();
/// # assert_eq!(reply["data"]["authors"], serde_json::json!([{ "posts": 10 }, { "posts": 20 }]));
/// # Ok(())
/// # }
/// ```
pub struct DataLoader<L> {
    batches: async_graphql::dataloader::DataLoader<Judged<L>>,
    run_in: Arc<RequestBatches>,
    /// Held as long as the operation holds the loader, which its batches outlive.
    _asked: Arc<()>,
}

impl<L> DataLoader<L> {
    /// The value of `key`, `None` where the method answers none.
    pub async fn load_one<K>(&self, key: K) -> Result<Option<L::Value>, L::Error>
    where
        K: Send + Sync + Hash + Eq + Clone + 'static,
        L: Loader<K>,
        L::Error: Sync,
    {
        let judged_by = self.judging();
        let Ok(found) = self.batches.load_one(JudgedKey { key, judged_by }).await;
        found.transpose()
    }

    /// The value of each of `keys` the method answers.
    pub async fn load_many<K>(
        &self,
        keys: impl IntoIterator<Item = K>,
    ) -> Result<HashMap<K, L::Value>, L::Error>
    where
        K: Send + Sync + Hash + Eq + Clone + 'static,
        L: Loader<K>,
        L::Error: Sync,
    {
        let judged_by = self.judging();
        let asked = keys.into_iter().map(|key| JudgedKey {
            key,
            judged_by: judged_by.clone(),
        });
        let Ok(found) = self.batches.load_many(asked).await;
        found
            .into_iter()
            .map(|(asked, value)| Ok((asked.key, value?)))
            .collect()
    }

    /// What judges a key asked where this runs, withheld where that code's own reads are.
    fn judging(&self) -> AnswerContext {
        AnswerContext::asked_of(self.run_in.unit.as_ref()).withheld_alike()
    }
}

/// A key, and what judges the field that asked for it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct JudgedKey<K> {
    key: K,
    judged_by: AnswerContext,
}

/// `L`, its keys read under what judged each, as long as the operation asking them runs.
struct Judged<L> {
    loader: L,
    asked: Weak<()>,
}

impl<K, L> Loader<JudgedKey<K>> for Judged<L>
where
    K: Send + Sync + Hash + Eq + Clone + 'static,
    L: Loader<K>,
    L::Error: Sync,
{
    type Value = Result<L::Value, L::Error>;
    type Error = Infallible;

    async fn load(
        &self,
        asked: &[JudgedKey<K>],
    ) -> Result<HashMap<JudgedKey<K>, Self::Value>, Infallible> {
        let mut together: HashMap<&AnswerContext, Vec<K>> = HashMap::new();
        for JudgedKey { key, judged_by } in asked {
            together.entry(judged_by).or_default().push(key.clone());
        }
        let mut answered = HashMap::with_capacity(asked.len());
        for (judged_by, keys) in together {
            if self.asked.strong_count() == 0 {
                break;
            }
            let judged = |key| JudgedKey {
                key,
                judged_by: judged_by.clone(),
            };
            let run_under = judged_by.handed_to_a_batch();
            let loaded = run_under.scope(self.loader.load(&keys)).await;
            match loaded {
                Ok(values) => {
                    answered.extend(
                        values
                            .into_iter()
                            .map(|(key, value)| (judged(key), Ok(value))),
                    );
                }
                Err(error) => {
                    answered.extend(
                        keys.into_iter()
                            .map(|key| (judged(key), Err(error.clone()))),
                    );
                }
            }
        }
        Ok(answered)
    }
}

/// What the batches of one request's loaders run in, captured where the request seeds them,
/// before any field runs: whichever field triggers a batch, it runs as the request's.
pub struct RequestBatches {
    /// The `/graphql` mount's.
    carried_by: DetachedWork,
    /// What the request carries into a [`Batch`](Continuation::Batch) — its trace, the
    /// caller's ability, the pool rather than its transaction. What a field adds to that
    /// comes with its keys ([`JudgedKey`]).
    unit: Option<RequestContinuation>,
    /// The span of the unit whose identity a batch carries — the request's, outside the
    /// operation's own — so the export files a batch where its lines do.
    span: tracing::Span,
}

impl RequestBatches {
    fn new(carried_by: DetachedWork, span: tracing::Span) -> Arc<Self> {
        Arc::new(Self {
            carried_by,
            unit: RequestContinuation::capture(Continuation::Batch),
            span,
        })
    }
}

/// `loader` for one request, its batches run in `batches`.
pub fn data_loader<L>(loader: L, batches: &Arc<RequestBatches>) -> DataLoader<L> {
    let asked = Arc::new(());
    let loader = Judged {
        loader,
        asked: Arc::downgrade(&asked),
    };
    DataLoader {
        batches: async_graphql::dataloader::DataLoader::new(loader, batch_spawner(batches)),
        run_in: Arc::clone(batches),
        _asked: asked,
    }
}

/// The spawner a request's DataLoader batches run through, in `batches`: async-graphql
/// calls it inside the `load_many` of the first field to ask.
fn batch_spawner(
    batches: &Arc<RequestBatches>,
) -> impl Fn(crate::BoxFuture<'static, ()>) + Send + Sync + 'static {
    let batches = Arc::clone(batches);
    move |batch| {
        let batch = match &batches.unit {
            Some(unit) => Either::Left(unit.scope(batch)),
            None => Either::Right(batch),
        };
        let batch = nest_rs_core::panic::contain(batch.instrument(batches.span.clone()));
        let batches = Arc::clone(&batches);
        tokio::spawn(async move {
            if let Some(Err(unwound)) = batches.carried_by.run(batch).await {
                nest_rs_core::contained_panic!(
                    target: crate::TARGET,
                    unwound.as_ref(),
                    "a DataLoader batch panicked; the loads it served answer no value",
                );
            }
        });
    }
}

/// The per-request seeding step of one reachable dataloader.
type LoaderSeed = fn(&Container, &Arc<RequestBatches>, Request) -> Request;

/// The span a request's batches run in, put in its data by the operation's
/// unit before it opens its own: a batch carries its outermost unit's
/// identity, so it runs in that unit's span, never the operation's.
pub(crate) struct BatchSpan(pub(crate) tracing::Span);

/// What seeds every discovered DataLoader into each GraphQL request.
pub(crate) struct LoaderSeeds {
    container: Container,
    /// The reachable loaders, resolved **once** at schema build.
    seeds: Box<[LoaderSeed]>,
    /// What the batches are carried by — the `/graphql` mount's.
    batches: DetachedWork,
}

/// What the loader registry holds, as a refusal to read it ungated names it.
const LOADERS: &str = "#[dataloader] method";

impl LoaderSeeds {
    /// The loaders the app reaches, or a refusal of a container no app sealed.
    pub(crate) fn new(
        container: Container,
        batches: DetachedWork,
    ) -> Result<Self, UngatedDiscoveryError> {
        let seeds = reachable_seeds(&container)?;
        Ok(Self {
            container,
            seeds,
            batches,
        })
    }

    /// `request`, holding a loader of each owner the app reaches.
    pub(crate) fn seed(&self, mut request: Request) -> Request {
        if self.seeds.is_empty() {
            return request;
        }
        let span = held_by::<BatchSpan>(&request.data)
            .map_or_else(tracing::Span::current, |held| held.0.clone());
        let batches = RequestBatches::new(self.batches.clone(), span);
        for seed in self.seeds.iter() {
            request = seed(&self.container, &batches, request);
        }
        request
    }
}

/// Freeze the seeds of the loaders the app reaches.
fn reachable_seeds(container: &Container) -> Result<Box<[LoaderSeed]>, UngatedDiscoveryError> {
    let reachable = ReachableProviders::of(container, LOADERS)?;
    Ok(inventory::iter::<GraphqlLoaderRegistration>()
        .filter(|reg| reachable.reaches((reg.owner_type_id)()))
        .map(|reg| reg.seed)
        .collect())
}

/// Refuse every field the schema serves reading a loader whose owner the app
/// does not reach — each query selecting one would fail — naming the field,
/// what declares it and the module to import; then count at `warn` the
/// unreached loaders no served field reads.
pub(crate) fn check_served_relations(
    container: &Container,
    served: &ServedObjects,
) -> anyhow::Result<()> {
    let reachable = ReachableProviders::of(container, LOADERS)?;
    let mut unreached: Vec<String> = inventory::iter::<GraphqlRelationRegistration>()
        .filter(|relation| !reachable.reaches((relation.owner)().0))
        .filter_map(|relation| {
            let parent = served.serving((relation.parent)(), relation.field)?;
            Some(unreached_relation(container, relation, parent))
        })
        .collect();
    unreached.extend(
        inventory::iter::<GraphqlRootLoaderRegistration>()
            .filter(|read| {
                reachable.reaches((read.resolver)().0) && !reachable.reaches((read.owner)().0)
            })
            .map(|read| unreached_root_read(container, read)),
    );
    if !unreached.is_empty() {
        unreached.sort_unstable();
        anyhow::bail!(
            "a served field reads a loader this app does not reach, so every query \
             selecting it would fail: {}",
            unreached.join("; ")
        );
    }
    warn_unreachable_loaders(&reachable);
    Ok(())
}

/// What a refusal says of one field of the object `parent`: its name, what
/// declares it, the loader's owner and the import its cause prescribes.
fn unreached_relation(
    container: &Container,
    relation: &GraphqlRelationRegistration,
    parent: &str,
) -> String {
    let (owner_type, owner) = (relation.owner)();
    let remedy = import_remedy(container, relation.origin, owner_type, parent);
    format!(
        "`{parent}.{}` (declared on `{}`) reads a loader of `{owner}`: {remedy}",
        relation.field,
        (relation.entity)(),
    )
}

/// What a refusal says of one root field: its name, the resolver declaring it,
/// the loader's owner and the import its cause prescribes.
fn unreached_root_read(container: &Container, read: &GraphqlRootLoaderRegistration) -> String {
    let (owner_type, owner) = (read.owner)();
    let (_, resolver) = (read.resolver)();
    let remedy = import_remedy(container, read.origin, owner_type, resolver);
    format!(
        "`{}` (declared on `{resolver}`) reads a loader of `{owner}`: {remedy}",
        read.field,
    )
}

/// Warn once at schema build about `#[dataloader]`s linked into the binary
/// whose owner's module is unreachable, which no served field reads. Only a
/// count: a registration carries the owner's `TypeId`, not a name.
fn warn_unreachable_loaders(reachable: &ReachableProviders) {
    let skipped = inventory::iter::<GraphqlLoaderRegistration>()
        .filter(|reg| !reachable.reaches((reg.owner_type_id)()))
        .count();
    if skipped > 0 {
        tracing::warn!(
            target: crate::TARGET,
            count = skipped,
            hint = "no field this schema serves reads them; import the modules that provide them if one should",
            "dataloaders linked but unreachable",
        );
    }
}

#[cfg(test)]
mod tests {
    use async_graphql::registry::Registry;

    use super::*;

    #[test]
    fn loaders_seeded_over_a_container_no_app_sealed_are_refused_naming_their_reader() {
        let by_hand = Container::builder().build().expect("the container builds");

        let Err(ungated) = reachable_seeds(&by_hand) else {
            panic!("an ungated discovery is refused, never served empty");
        };

        assert_eq!(ungated.reader, "#[dataloader] method");
    }

    /// The owner of a loader no module provides. Link-time, so it is in every
    /// test of this binary, inert: `reachable_seeds` filters it out.
    struct AbsentOwner;

    inventory::submit! {
        GraphqlLoaderRegistration {
            owner_type_id: || TypeId::of::<AbsentOwner>(),
            seed: |_, _, request| request,
        }
    }

    #[derive(async_graphql::SimpleObject)]
    struct Shelf {
        owner: i32,
    }

    inventory::submit! {
        GraphqlRelationRegistration {
            parent: std::any::type_name::<Shelf>,
            field: "owner",
            entity: || "shelves::Entity",
            owner: || (TypeId::of::<AbsentOwner>(), "AbsentOwner"),
            origin: module_path!(),
        }
    }

    /// An unrelated object spelling the relation's object's GraphQL name, as a
    /// binary links objects its schema does not all serve.
    #[derive(async_graphql::SimpleObject)]
    #[graphql(name = "Shelf")]
    struct NamesakeShelf {
        owner: i32,
    }

    /// What a schema serving only `T` serves.
    fn serving<T: async_graphql::OutputType>() -> ServedObjects {
        let mut registry = Registry::default();
        T::create_type_info(&mut registry);
        ServedObjects(registry)
    }

    #[tokio::test]
    async fn a_field_reading_a_loader_its_request_holds_no_seed_of_fails_and_tells_the_operator() {
        use crate::root_fields::RootFields;

        struct Unseeded;

        impl Loader<i32> for Unseeded {
            type Value = i32;
            type Error = Infallible;

            async fn load(&self, _: &[i32]) -> Result<HashMap<i32, i32>, Self::Error> {
                Ok(HashMap::new())
            }
        }

        struct Query;

        #[async_graphql::Object]
        impl Query {
            async fn shelf(&self, ctx: &Context<'_>) -> async_graphql::Result<i32> {
                seeded_loader::<Unseeded>(ctx).map_err(FieldFailure::into_answer)?;
                Ok(1)
            }
        }

        let logs = nest_rs_testing::LogCapture::install();
        let schema = async_graphql::Schema::new(
            Query,
            async_graphql::EmptyMutation,
            async_graphql::EmptySubscription,
        );

        let answer = schema.execute("{ shelf }").await;

        assert_eq!(
            answer.errors[0].message,
            nest_rs_core::OPAQUE_CLIENT_MESSAGE
        );
        // What the operation's unit does with its answer, which a bare schema has none of.
        crate::error::file_kept(&answer.errors, Some("query"), &RootFields::default());
        let filed = logs.expect_one(crate::TARGET, "graphql operation failed");
        assert_eq!(filed.level, "error");
        let said = filed.field("error").unwrap_or_default();
        assert!(
            said.contains("`shelf`") && said.contains("Unseeded"),
            "the operator reads the field and the loader: {said}",
        );
    }

    #[test]
    fn a_served_relation_whose_loader_owner_is_unreached_is_refused_naming_the_field() {
        let served = serving::<Shelf>();

        let refused = check_served_relations(&reached(&[]), &served)
            .expect_err("every query selecting `owner` would fail")
            .to_string();

        assert!(
            refused.contains(
                "`Shelf.owner` (declared on `shelves::Entity`) reads a loader of `AbsentOwner`"
            ),
            "{refused}"
        );
        check_served_relations(&reached(&[TypeId::of::<AbsentOwner>()]), &served)
            .expect("its owner reached, the relation is served");
    }

    #[test]
    fn an_object_of_the_same_graphql_name_serves_no_relation_of_another() {
        check_served_relations(&reached(&[]), &serving::<NamesakeShelf>())
            .expect("the schema serves its namesake, whose `owner` reads no loader");
    }

    /// `ReachableProviders` seeded with exactly `types`.
    fn reached(types: &[TypeId]) -> Container {
        Container::builder()
            .provide(nest_rs_core::__private::reachable_providers(
                types.iter().copied(),
            ))
            .build()
            .expect("the container builds")
    }

    #[test]
    fn a_loader_whose_owner_module_is_not_imported_is_counted_at_boot() {
        let logs = nest_rs_testing::LogCapture::install();
        check_served_relations(&reached(&[]), &ServedObjects(Registry::default()))
            .expect("no served field reads it");

        let event = logs.expect_one("nest_rs::graphql", "dataloaders linked but unreachable");
        assert_eq!(event.level, "warn");
        // At least one: the link-time count is a property of the whole test binary.
        let counted: usize = event
            .field("count")
            .and_then(|c| c.parse().ok())
            .unwrap_or_default();
        assert!(
            counted >= 1,
            "the skipped loader is counted: {:?}",
            event.fields,
        );
        assert!(
            event.field("hint").is_some_and(|h| h.contains("import")),
            "the remedy is the point of the line, got {:?}",
            event.fields,
        );
    }

    #[test]
    fn a_loader_whose_owner_is_reachable_is_not_reported() {
        let logs = nest_rs_testing::LogCapture::install();
        let container = reached(&[TypeId::of::<AbsentOwner>()]);
        check_served_relations(&container, &ServedObjects(Registry::default()))
            .expect("no served relation is unreached");
        logs.expect_none("nest_rs::graphql", "dataloaders linked but unreachable");
        let seeds = reachable_seeds(&container).expect("the set is seeded");
        assert!(!seeds.is_empty(), "and it is seeded rather than skipped");
    }

    /// The batches of a request seeded where this runs.
    fn batches() -> Arc<RequestBatches> {
        RequestBatches::new(DetachedWork::new(), tracing::Span::none())
    }

    /// A value the triggering unit carries, read back by the batch.
    #[derive(Debug, PartialEq)]
    struct Caller(&'static str);

    impl nest_rs_core::AmbientValue for Caller {}

    #[tokio::test]
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the test's receiver may already be gone"
    )]
    async fn a_batch_runs_under_what_its_unit_carried_when_its_loader_was_seeded() {
        let correlation = nest_rs_core::Correlation::minted(None);
        let trace = correlation.trace_id();
        let (tx, rx) = tokio::sync::oneshot::channel();
        nest_rs_core::with_request_scope(None, correlation, async {
            nest_rs_core::with_ambient(Arc::new(Caller("alice")), async {
                batch_spawner(&batches())(Box::pin(async move {
                    let _ = tx.send((
                        nest_rs_core::current_trace_id(),
                        nest_rs_core::ambient::<Caller>(),
                    ));
                }));
            })
            .await;
        })
        .await;

        let (seen_trace, seen_caller) = rx.await.expect("the batch runs");
        assert_eq!(seen_trace, Some(trace), "the batch keeps its unit's trace");
        assert_eq!(seen_caller.as_deref(), Some(&Caller("alice")));
    }

    /// Who a shelf is read for, which judges the answers of the unit it is attached to.
    struct Reader(&'static str);

    impl nest_rs_core::AmbientValue for Reader {
        fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
            (into != Continuation::Envelope).then_some(self)
        }
    }

    /// Answers each key who read it, and refuses one reader.
    struct ReadBy;

    impl Loader<i32> for ReadBy {
        type Value = &'static str;
        type Error = &'static str;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, Self::Value>, Self::Error> {
            match nest_rs_core::ambient::<Reader>().map(|reader| reader.0) {
                Some("barred") => Err("refused"),
                reader => Ok(keys
                    .iter()
                    .map(|&key| (key, reader.unwrap_or("nobody")))
                    .collect()),
            }
        }
    }

    #[tokio::test]
    async fn one_reader_s_refusal_fails_the_keys_it_asked_alone() {
        let loader = data_loader(ReadBy, &batches());
        let correlation = || nest_rs_core::Correlation::minted(None);
        let under =
            |reader| nest_rs_core::with_ambient(Arc::new(Reader(reader)), loader.load_one(1));

        let field = async {
            let both =
                nest_rs_core::with_ambient(Arc::new(Reader("ada")), loader.load_many([1, 2]));
            tokio::join!(under("barred"), both, under("bob"), loader.load_one(2))
        };
        // Nested, as a field is in its request: what each attached is its own.
        let (barred, ada, bob, unjudged) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_request_scope(None, correlation(), field),
        )
        .await;

        assert_eq!(barred, Err("refused"));
        let ada = ada.expect("ada's keys are read apart from the refused");
        assert_eq!((ada.get(&1), ada.get(&2)), (Some(&"ada"), Some(&"ada")));
        assert_eq!(bob, Ok(Some("bob")), "one key, read for each who asked it");
        assert_eq!(unjudged, Ok(Some("nobody")));
    }

    /// Work a field carries as a task holds that field's values as its own unit's.
    #[tokio::test]
    async fn the_first_field_to_ask_judges_no_other_s_keys() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (first, neighbour) = nest_rs_core::with_request_scope(None, correlation(), async {
            let loader = data_loader(ReadBy, &batches());
            let carried = async {
                let task = nest_rs_core::TaskContext::current();
                task.carry(loader.load_one(1)).await
            };
            let field = async {
                tokio::join!(
                    nest_rs_core::with_ambient(Arc::new(Reader("ada")), carried),
                    loader.load_one(2),
                )
            };
            nest_rs_core::with_request_scope(None, correlation(), field).await
        })
        .await;

        assert_eq!(neighbour, Ok(Some("nobody")));
        assert_eq!(first, Ok(Some("ada")));
    }

    /// Work a narrowed field carries as a task, opening a unit of its own to ask, asks under the
    /// field's reader: the batch runs as the request, whose own reader it never falls back to.
    #[tokio::test]
    async fn a_unit_opened_in_the_work_a_field_carries_asks_under_the_field_s_reader() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let read = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Reader("request")), async {
                let loader = data_loader(ReadBy, &batches());
                let field = async {
                    nest_rs_core::TaskContext::current()
                        .carry(nest_rs_core::with_request_scope(
                            None,
                            correlation(),
                            loader.load_one(1),
                        ))
                        .await
                };
                nest_rs_core::with_request_scope(
                    None,
                    correlation(),
                    nest_rs_core::with_ambient(Arc::new(Reader("ada")), field),
                )
                .await
            }),
        )
        .await;

        assert_eq!(read, Ok(Some("ada")));
    }

    /// Answers whether its reads are withheld.
    struct Withheld;

    impl Loader<i32> for Withheld {
        type Value = bool;
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, bool>, Infallible> {
            let withheld =
                nest_rs_core::ambient::<nest_rs_core::__private::ReadsWithheld>().is_some();
            Ok(keys.iter().map(|&key| (key, withheld)).collect())
        }
    }

    #[tokio::test]
    async fn a_key_asked_by_code_nothing_judges_reads_nothing_the_request_may() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let withheld = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Reader("request")), async {
                let loader = data_loader(Withheld, &batches());
                RequestContinuation::new(None, correlation())
                    .scope(loader.load_one(1))
                    .await
            }),
        )
        .await;

        assert_eq!(withheld, Ok(Some(true)));
    }

    /// Who a shelf is read for, a batch on behalf of whom it delegates to alone.
    struct Clerk {
        name: &'static str,
        delegate: Option<Arc<Clerk>>,
    }

    impl Clerk {
        fn alone(name: &'static str) -> Arc<Self> {
            Arc::new(Self {
                name,
                delegate: None,
            })
        }

        fn delegating(name: &'static str, delegate: &'static str) -> Arc<Self> {
            let delegate = Self {
                name: delegate,
                delegate: Some(Self::alone(delegate)),
            };
            Arc::new(Self {
                name,
                delegate: Some(Arc::new(delegate)),
            })
        }
    }

    impl nest_rs_core::AmbientValue for Clerk {
        fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
            match into {
                Continuation::Envelope => None,
                Continuation::Batch => self.delegate.clone(),
                _ => Some(self),
            }
        }
    }

    /// Answers each key the clerk it was read for, and whether reads were withheld.
    struct ReadByClerk;

    impl Loader<i32> for ReadByClerk {
        type Value = (&'static str, bool);
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, Self::Value>, Infallible> {
            let clerk = nest_rs_core::ambient::<Clerk>().map_or("nobody", |clerk| clerk.name);
            let withheld =
                nest_rs_core::ambient::<nest_rs_core::__private::ReadsWithheld>().is_some();
            Ok(keys.iter().map(|&key| (key, (clerk, withheld))).collect())
        }
    }

    /// What judges the asker crosses into the batch as its own `carry` says of a batch, never
    /// as it judges an answer; one it hands no batch at all leaves the reads withheld, whoever
    /// holds it: the batch holds the request's alone, or none.
    #[tokio::test]
    async fn a_batch_never_runs_under_more_than_a_value_hands_a_batch() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (request, field, handing_none) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Clerk::delegating("manager", "assistant"), async {
                let loader = data_loader(ReadByClerk, &batches());
                let under = |clerk| nest_rs_core::with_ambient(clerk, loader.load_one(2));
                nest_rs_core::with_request_scope(None, correlation(), async {
                    tokio::join!(
                        loader.load_one(1),
                        under(Clerk::delegating("director", "deputy")),
                        under(Clerk::alone("auditor")),
                    )
                })
                .await
            }),
        )
        .await;

        assert_eq!(request, Ok(Some(("assistant", false))));
        assert_eq!(field, Ok(Some(("deputy", false))));
        assert_eq!(handing_none, Ok(Some(("assistant", true))));
    }

    #[tokio::test]
    async fn a_value_handing_a_batch_nothing_withholds_its_reads_whoever_holds_it() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let asked = || async {
            let loader = data_loader(ReadByClerk, &batches());
            let auditor = nest_rs_core::with_ambient(Clerk::alone("auditor"), loader.load_one(2));
            let field = async { tokio::join!(loader.load_one(1), auditor) };
            nest_rs_core::with_request_scope(None, correlation(), field).await
        };
        let (unjudged, asker_alone) =
            nest_rs_core::with_request_scope(None, correlation(), asked()).await;
        let (request_alone, both) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Clerk::alone("manager"), asked()),
        )
        .await;

        assert_eq!(unjudged, Ok(Some(("nobody", false))));
        assert_eq!(asker_alone, Ok(Some(("nobody", true))));
        assert_eq!(request_alone, Ok(Some(("nobody", true))));
        assert_eq!(both, Ok(Some(("nobody", true))));
    }

    /// The very value the request handed the batch, asked under: it hands a batch what its own
    /// `carry` says all the same.
    #[tokio::test]
    async fn a_key_asked_under_the_value_the_batch_holds_reads_as_what_it_hands_one() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let asked_as_deputy = |deputy: Arc<Clerk>| {
            let manager = Arc::new(Clerk {
                name: "manager",
                delegate: Some(Arc::clone(&deputy)),
            });
            let request = nest_rs_core::with_ambient(manager, async {
                let loader = data_loader(ReadByClerk, &batches());
                nest_rs_core::with_ambient(deputy, loader.load_one(1)).await
            });
            nest_rs_core::with_request_scope(None, correlation(), request)
        };

        let handing_none = asked_as_deputy(Clerk::alone("deputy")).await;
        let delegating = asked_as_deputy(Clerk::delegating("deputy", "intern")).await;

        assert_eq!(handing_none, Ok(Some(("deputy", true))));
        assert_eq!(delegating, Ok(Some(("intern", false))));
    }

    /// How far down its holder reads, a batch one step less, built where it crosses.
    struct Depth(u8);

    impl nest_rs_core::AmbientValue for Depth {
        fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
            match into {
                Continuation::Batch => self.0.checked_sub(1).map(|less| Arc::new(Self(less))),
                _ => Some(self),
            }
        }
    }

    #[tokio::test]
    async fn keys_asked_under_one_value_load_in_one_call_whatever_it_builds_for_the_batch() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let read = nest_rs_core::with_request_scope(None, correlation(), async {
            let loader = data_loader(ReadTogether, &batches());
            let fields =
                async { tokio::join!(loader.load_one(1), loader.load_one(2), loader.load_one(3)) };
            nest_rs_core::with_request_scope(
                None,
                correlation(),
                nest_rs_core::with_ambient(Arc::new(Depth(2)), fields),
            )
            .await
        })
        .await;

        assert_eq!(read, (Ok(Some(3)), Ok(Some(3)), Ok(Some(3))));
    }

    /// Answers how many keys were read with each.
    struct ReadTogether;

    impl Loader<i32> for ReadTogether {
        type Value = usize;
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, usize>, Infallible> {
            Ok(keys.iter().map(|&key| (key, keys.len())).collect())
        }
    }

    #[tokio::test]
    async fn a_key_asked_from_a_carried_task_shares_the_batch_of_one_asked_outside_it() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (carried, outside) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Reader("request")), async {
                let loader = data_loader(ReadTogether, &batches());
                let field = async {
                    let task = nest_rs_core::TaskContext::current();
                    tokio::join!(task.carry(loader.load_one(1)), loader.load_one(2))
                };
                nest_rs_core::with_request_scope(None, correlation(), field).await
            }),
        )
        .await;

        assert_eq!((carried, outside), (Ok(Some(2)), Ok(Some(2))));
    }

    /// Says who it reads for, then waits to be let go.
    struct Held {
        reading: tokio::sync::mpsc::UnboundedSender<&'static str>,
        let_go: Arc<tokio::sync::Notify>,
    }

    impl Loader<i32> for Held {
        type Value = ();
        type Error = Infallible;

        async fn load(&self, _: &[i32]) -> Result<HashMap<i32, ()>, Infallible> {
            let reader = nest_rs_core::ambient::<Reader>().expect("a reader asks");
            self.reading.send(reader.0).expect("the test reads it");
            self.let_go.notified().await;
            Ok(HashMap::new())
        }
    }

    /// Two readers asking `held` in one operation, which owns the loader.
    async fn asked_by_two(held: Held) {
        let loader = data_loader(held, &batches());
        let under =
            |reader| nest_rs_core::with_ambient(Arc::new(Reader(reader)), loader.load_one(1));
        let (_, _) = tokio::join!(under("ada"), under("bob"));
    }

    #[tokio::test]
    async fn a_batch_whose_operation_is_gone_starts_no_read_for_the_next_reader() {
        let (reading, mut read_for) = tokio::sync::mpsc::unbounded_channel();
        let let_go = Arc::new(tokio::sync::Notify::new());
        let mut operation = Box::pin(asked_by_two(Held {
            reading,
            let_go: Arc::clone(&let_go),
        }));
        tokio::select! {
            () = &mut operation => panic!("no read is let go"),
            first = read_for.recv() => assert!(first.is_some()),
        }

        drop(operation);
        let_go.notify_one();

        assert_eq!(read_for.recv().await, None, "nobody waits for the second");
    }

    #[tokio::test]
    async fn a_batch_whose_operation_is_gone_before_it_starts_reads_nothing() {
        let (reading, mut read_for) = tokio::sync::mpsc::unbounded_channel();
        let mut operation = Box::pin(asked_by_two(Held {
            reading,
            let_go: Arc::default(),
        }));
        assert!(futures_util::poll!(&mut operation).is_pending());

        drop(operation);

        assert_eq!(read_for.recv().await, None);
    }
}
