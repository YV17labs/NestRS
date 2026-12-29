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
use std::collections::{HashMap, HashSet};
use std::future::poll_fn;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::time::Duration;

use async_graphql::dataloader::{DataLoader, Loader};
use async_graphql::{Context, Request};
use futures_util::future::{Either, join_all};
use nest_rs_core::__private::{AnswerContext, BatchUnit, ambient_place};
use nest_rs_core::{
    AmbientValue, Container, Continuation, Failure, ReachableProviders, UngatedDiscoveryError,
    ambient, anyhow, with_ambient,
};
use nest_rs_http::DetachedWork;
use tokio::sync::OnceCell;
use tokio::time::Instant;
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
    pub seed: fn(&Container, &Arc<RequestBatches>, Request) -> Request,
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

/// How long an ask waits for others to join its batch, as async-graphql's own does.
const BATCH_DELAY: Duration = Duration::from_millis(1);

/// How many keys close a batch, as async-graphql's own does.
const BATCH_KEYS: usize = 1000;

/// The loader a request's fields ask, one an operation, each key read under what judges the
/// code asking for it.
///
/// A field holds async-graphql's own `DataLoader`, whose batch forgets who asked: held to one
/// key, it calls its spawner at each ask, on the asker's own task, where what judges it is
/// read. One task then runs the asks that waited together, those judged alike under what
/// judges them, where the generated `load` joins their keys ([`answered_together`]).
pub fn data_loader<L, K>(loader: L, batches: &Arc<RequestBatches>) -> DataLoader<L>
where
    L: Loader<K>,
    K: Send + Sync + Hash + Eq + Clone + 'static,
{
    let batches = Arc::clone(batches);
    let waiting: Arc<Mutex<Vec<Ask>>> = Arc::default();
    let ask = move |load| {
        let ask = Ask {
            judged_by: batches.judging(),
            load,
        };
        let first = {
            let mut waiting = lock(&waiting);
            waiting.push(ask);
            waiting.len() == 1
        };
        if first {
            let waiting = Arc::clone(&waiting);
            batches.spawn(async move {
                let asked = Instant::now();
                // Tokio's timer counts whole milliseconds and rounds up: asked for less than one,
                // it waits what is left of this one, where asked for one it waits up to two.
                while asked.elapsed() < BATCH_DELAY {
                    tokio::time::sleep(Duration::from_nanos(1)).await;
                }
                let asks = std::mem::take(&mut *lock(&waiting));
                run_together::<L, K>(asks).await;
            });
        }
    };
    DataLoader::new(loader, ask).max_batch_size(1)
}

/// One ask of a loader: what judges it, and the `load` answering it.
struct Ask {
    judged_by: AnswerContext,
    load: crate::BoxFuture<'static, ()>,
}

/// Run `asks`, those judged alike in one [`Gathered`].
async fn run_together<L, K>(asks: Vec<Ask>)
where
    L: Loader<K>,
    K: Send + Sync + Hash + Eq + Clone + 'static,
{
    let mut alike: HashMap<AnswerContext, Vec<_>> = HashMap::new();
    for Ask { judged_by, load } in asks {
        alike.entry(judged_by).or_default().push(load);
    }
    let run = alike.into_iter().map(|(judged_by, loads)| {
        let gathered = Arc::new(Gathered::<L, K>::default());
        let keys = Arc::clone(&gathered);
        judged_by
            .into_batch()
            .scope(with_ambient(gathered, async move {
                lock(&keys.0).open_in = ambient_place();
                let mut waiting = Vec::new();
                for mut load in loads {
                    // Asked once, so its keys are joined before any batch is read.
                    if poll_fn(|cx| Poll::Ready(load.as_mut().poll(cx).is_pending())).await {
                        waiting.push(load);
                    }
                }
                lock(&keys.0).open_in = None;
                join_all(waiting).await;
            }))
    });
    join_all(run).await;
}

/// The keys the asks running together join, ambient where they load.
struct Gathered<L: Loader<K>, K: Send + Sync + Hash + Eq + Clone + 'static>(Mutex<Keys<L, K>>);

/// Their batches, and the place whose code alone joins one: a load narrowing itself further reads
/// its own keys.
struct Keys<L: Loader<K>, K: Send + Sync + Hash + Eq + Clone + 'static> {
    batches: Vec<Batch<L, K>>,
    open_in: Option<usize>,
}

/// One call of the loader's method, and what it `answered`: read by whichever of its asks gets
/// there first, and by the next where that one is dropped before it is read. The lock is what
/// shares an error, which need not be `Sync`.
struct Batch<L: Loader<K>, K: Send + Sync + Hash + Eq + Clone + 'static> {
    keys: HashSet<K>,
    answered: Arc<OnceCell<Mutex<Answered<L, K>>>>,
}

/// What a loader's method answers.
type Answered<L, K> = Result<HashMap<K, <L as Loader<K>>::Value>, <L as Loader<K>>::Error>;

impl<L: Loader<K>, K: Send + Sync + Hash + Eq + Clone + 'static> Default for Gathered<L, K> {
    fn default() -> Self {
        Self(Mutex::new(Keys {
            batches: Vec::new(),
            open_in: None,
        }))
    }
}

/// Its own task's alone.
impl<L: Loader<K>, K: Send + Sync + Hash + Eq + Clone + 'static> AmbientValue for Gathered<L, K> {
    fn carry(self: Arc<Self>, _into: Continuation) -> Option<Arc<Self>> {
        None
    }
}

/// `keys` as the batch they join answers them, or `None` where the method reads them itself:
/// for that batch, under rules of its own, and in a loader built by hand.
pub async fn answered_together<L, K>(loader: &L, keys: &[K]) -> Option<Answered<L, K>>
where
    L: Loader<K>,
    K: Send + Sync + Hash + Eq + Clone + 'static,
{
    let gathered = ambient::<Gathered<L, K>>()?;
    let (batch, answered) = {
        let mut held = lock(&gathered.0);
        if held.open_in.is_none() || held.open_in != ambient_place() {
            return None;
        }
        let open = held.batches.last();
        if open.is_none_or(|batch| batch.keys.len() >= BATCH_KEYS) {
            held.batches.push(Batch {
                keys: HashSet::new(),
                answered: Arc::default(),
            });
        }
        let batch = held.batches.len() - 1;
        held.batches[batch].keys.extend(keys.iter().cloned());
        (batch, Arc::clone(&held.batches[batch].answered))
    };
    tokio::task::yield_now().await;
    let read = async || {
        let keys: Vec<K> = lock(&gathered.0).batches[batch]
            .keys
            .iter()
            .cloned()
            .collect();
        let read: crate::BoxFuture<'_, _> = Box::pin(loader.load(&keys));
        Mutex::new(read.await)
    };
    Some(match &*lock(answered.get_or_init(read).await) {
        Ok(values) => Ok(keys
            .iter()
            .filter_map(|key| Some((key.clone(), values.get(key)?.clone())))
            .collect()),
        Err(refused) => Err(refused.clone()),
    })
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the batches of one request's loaders run in, captured where the request seeds them,
/// before any field runs: whichever field triggers a batch, it runs as the request's.
pub struct RequestBatches {
    /// The `/graphql` mount's.
    carried_by: DetachedWork,
    /// What the request carries into a [`Batch`](Continuation::Batch) — its trace, the
    /// caller's ability, the pool rather than its transaction. What a field adds to that
    /// comes with its keys ([`Ask`]).
    unit: Option<BatchUnit>,
    /// The span of the unit whose identity a batch carries — the request's, outside the
    /// operation's own — so the export files a batch where its lines do.
    span: tracing::Span,
}

impl RequestBatches {
    fn new(carried_by: DetachedWork, span: tracing::Span) -> Arc<Self> {
        Arc::new(Self {
            carried_by,
            unit: BatchUnit::capture(),
            span,
        })
    }

    /// What judges a key asked where this runs, withheld where that code's own reads are.
    fn judging(&self) -> AnswerContext {
        AnswerContext::asked_of(self.unit.as_ref()).withheld_alike()
    }

    /// Run `batch` as the request's.
    fn spawn(&self, batch: impl Future<Output = ()> + Send + 'static) {
        let batch = match &self.unit {
            Some(unit) => Either::Left(unit.scope(batch)),
            None => Either::Right(batch),
        };
        let batch = nest_rs_core::panic::contain(batch.instrument(self.span.clone()));
        let carried_by = self.carried_by.clone();
        tokio::spawn(async move {
            if let Some(Err(unwound)) = carried_by.run(batch).await {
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

    use std::convert::Infallible;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use nest_rs_core::RequestContinuation;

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

        impl async_graphql::dataloader::Loader<i32> for Unseeded {
            type Value = i32;
            type Error = std::convert::Infallible;

            async fn load(
                &self,
                _: &[i32],
            ) -> Result<std::collections::HashMap<i32, i32>, Self::Error> {
                Ok(std::collections::HashMap::new())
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
                batches().spawn(async move {
                    let _ = tx.send((
                        nest_rs_core::current_trace_id(),
                        nest_rs_core::ambient::<Caller>(),
                    ));
                });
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
            if let Some(answered) = answered_together(self, keys).await {
                return answered;
            }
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
        let loader = data_loader::<_, i32>(ReadBy, &batches());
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
            let loader = data_loader::<_, i32>(ReadBy, &batches());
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
                let loader = data_loader::<_, i32>(ReadBy, &batches());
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
            if let Some(answered) = answered_together(self, keys).await {
                return answered;
            }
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
                let loader = data_loader::<_, i32>(Withheld, &batches());
                RequestContinuation::new(None, correlation())
                    .scope(loader.load_one(1))
                    .await
            }),
        )
        .await;

        assert_eq!(withheld, Ok(Some(true)));
    }

    /// Who a shelf is read for, and by whom a batch reads it, built anew at each crossing.
    struct Clerk(&'static str, Option<&'static str>);

    impl nest_rs_core::AmbientValue for Clerk {
        fn carry(self: Arc<Self>, into: Continuation) -> Option<Arc<Self>> {
            match into {
                Continuation::Batch => self.1.map(|deputy| Arc::new(Self(deputy, Some(deputy)))),
                _ => Some(self),
            }
        }
    }

    /// Answers the clerk a batch was read for, whether its reads were withheld, and its size.
    struct ReadByClerk;

    impl Loader<i32> for ReadByClerk {
        type Value = (&'static str, bool, usize);
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, Self::Value>, Infallible> {
            if let Some(answered) = answered_together(self, keys).await {
                return answered;
            }
            let clerk = ambient::<Clerk>().map_or("nobody", |clerk| clerk.0);
            let withheld = ambient::<nest_rs_core::__private::ReadsWithheld>().is_some();
            let read = (clerk, withheld, keys.len());
            Ok(keys.iter().map(|&key| (key, read)).collect())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_batch_reads_as_a_value_hands_itself_to_one_and_its_keys_stay_together() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (request, field, unhanded) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Clerk("manager", Some("assistant"))), async {
                let loader = data_loader::<_, i32>(ReadByClerk, &batches());
                let both = || async { tokio::join!(loader.load_one(1), loader.load_one(2)) };
                let under = |clerk| nest_rs_core::with_ambient(Arc::new(clerk), both());
                nest_rs_core::with_request_scope(None, correlation(), async {
                    tokio::join!(
                        both(),
                        under(Clerk("director", Some("deputy"))),
                        under(Clerk("auditor", None)),
                    )
                })
                .await
            }),
        )
        .await;

        assert_eq!(request.0, Ok(Some(("assistant", false, 2))));
        assert_eq!(field.0, Ok(Some(("deputy", false, 2))));
        assert_eq!(unhanded.0, Ok(Some(("auditor", false, 2))));
    }

    /// Answers how many keys were read with each: a test counting them pauses the clock, which a
    /// loaded machine would otherwise run past a batch's millisecond.
    struct ReadTogether;

    impl Loader<i32> for ReadTogether {
        type Value = usize;
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, usize>, Infallible> {
            if let Some(answered) = answered_together(self, keys).await {
                return answered;
            }
            Ok(keys.iter().map(|&key| (key, keys.len())).collect())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_asked_from_a_carried_task_shares_the_batch_of_one_asked_outside_it() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (carried, outside) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Reader("request")), async {
                let loader = data_loader::<_, i32>(ReadTogether, &batches());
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

    /// Read by another key too, its impl written beside the generated one.
    impl Loader<String> for ReadTogether {
        type Value = &'static str;
        type Error = Infallible;

        async fn load(&self, names: &[String]) -> Result<HashMap<String, Self::Value>, Infallible> {
            let ids: Vec<i32> = names.iter().filter_map(|name| name.parse().ok()).collect();
            let Ok(found) = Loader::<i32>::load(self, &ids).await;
            assert_eq!(found.len(), names.len());
            let reader = nest_rs_core::ambient::<Reader>().map_or("nobody", |reader| reader.0);
            Ok(names.iter().map(|name| (name.clone(), reader)).collect())
        }
    }

    /// Read by a third, which narrows itself first.
    impl Loader<char> for ReadTogether {
        type Value = usize;
        type Error = Infallible;

        async fn load(&self, keys: &[char]) -> Result<HashMap<char, usize>, Infallible> {
            let ids: Vec<i32> = keys.iter().map(|&key| key as i32).collect();
            let narrowed = Arc::new(Reader("narrowed"));
            let Ok(found) =
                nest_rs_core::with_ambient(narrowed, Loader::<i32>::load(self, &ids)).await;
            let read = found.values().copied().next().unwrap_or_default();
            Ok(keys.iter().map(|&key| (key, read)).collect())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_load_run_under_rules_of_its_own_joins_no_batch_of_its_asker_s() {
        let loader = data_loader::<_, i32>(ReadTogether, &batches());
        let (asked, narrowed) = tokio::join!(loader.load_one(1), loader.load_one('2'));

        assert_eq!((asked, narrowed), (Ok(Some(1)), Ok(Some(1))));
    }

    #[tokio::test]
    async fn a_key_the_block_does_not_generate_is_read_as_the_code_asking_for_it() {
        let correlation = || nest_rs_core::Correlation::minted(None);
        let (own, narrowed) = nest_rs_core::with_request_scope(
            None,
            correlation(),
            nest_rs_core::with_ambient(Arc::new(Reader("request")), async {
                let loader = data_loader::<_, i32>(ReadTogether, &batches());
                let asked = |name: &str| loader.load_one(name.to_owned());
                let field = async {
                    let ada = nest_rs_core::with_ambient(Arc::new(Reader("ada")), asked("2"));
                    tokio::join!(asked("1"), ada)
                };
                nest_rs_core::with_request_scope(None, correlation(), field).await
            }),
        )
        .await;

        assert_eq!((own, narrowed), (Ok(Some("request")), Ok(Some("ada"))));
    }

    /// Reads in a while, and by a code whose impl works on once it has read the row.
    #[derive(Default)]
    struct Meters {
        reads: Arc<AtomicUsize>,
        printer: Arc<tokio::sync::Mutex<()>>,
    }

    const READ: Duration = Duration::from_millis(10);
    const PRINT: Duration = Duration::from_millis(400);

    impl Loader<i32> for Meters {
        type Value = i32;
        type Error = Infallible;

        async fn load(&self, keys: &[i32]) -> Result<HashMap<i32, i32>, Infallible> {
            if let Some(answered) = answered_together(self, keys).await {
                return answered;
            }
            self.reads.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(READ).await;
            Ok(keys.iter().map(|&key| (key, key)).collect())
        }
    }

    impl Loader<String> for Meters {
        type Value = i32;
        type Error = Infallible;

        async fn load(&self, codes: &[String]) -> Result<HashMap<String, i32>, Infallible> {
            let Ok(read) = Loader::<i32>::load(self, &[1]).await;
            let printing = self.printer.lock().await;
            tokio::time::sleep(PRINT).await;
            drop(printing);
            Ok(codes.iter().map(|code| (code.clone(), read[&1])).collect())
        }
    }

    /// Gives its read up before it is answered.
    impl Loader<char> for Meters {
        type Value = bool;
        type Error = Infallible;

        async fn load(&self, keys: &[char]) -> Result<HashMap<char, bool>, Infallible> {
            let read = tokio::time::timeout(READ / 2, Loader::<i32>::load(self, &[1])).await;
            Ok(keys.iter().map(|&key| (key, read.is_ok())).collect())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_ask_waits_for_its_read_and_not_for_what_another_does_with_it() {
        let meters = Meters::default();
        let reads = Arc::clone(&meters.reads);
        let loader = data_loader::<_, i32>(meters, &batches());
        let began = tokio::time::Instant::now();
        let by_id = async { (loader.load_one(2).await, began.elapsed()) };

        let (by_code, (by_id, waited)) = tokio::join!(loader.load_one("M-1".to_owned()), by_id);

        assert_eq!((by_code, by_id), (Ok(Some(1)), Ok(Some(2))));
        assert!(waited < PRINT, "{waited:?}");
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn an_ask_holding_what_another_of_its_batch_waits_for_is_answered() {
        let meters = Meters::default();
        let printer = Arc::clone(&meters.printer);
        let loader = data_loader::<_, i32>(meters, &batches());
        let by_id = async {
            let _printing = printer.lock().await;
            loader.load_one(2).await
        };

        let both = async { tokio::join!(loader.load_one("M-1".to_owned()), by_id) };
        let answered = tokio::time::timeout(Duration::from_secs(5), both).await;

        assert_eq!(answered, Ok((Ok(Some(1)), Ok(Some(2)))));
    }

    #[tokio::test(start_paused = true)]
    async fn an_ask_given_up_while_it_reads_leaves_its_batch_to_another() {
        let meters = Meters::default();
        let reads = Arc::clone(&meters.reads);
        let loader = data_loader::<_, i32>(meters, &batches());

        let all =
            async { tokio::join!(loader.load_one('M'), loader.load_one(2), loader.load_one(3)) };
        let answered = tokio::time::timeout(Duration::from_secs(5), all).await;

        assert_eq!(answered, Ok((Ok(Some(false)), Ok(Some(2)), Ok(Some(3)))));
        assert_eq!(reads.load(Ordering::SeqCst), 2, "one given up, one for all");
    }

    /// Each reader's keys fill batches of their own, one ask never split.
    #[tokio::test(start_paused = true)]
    async fn a_batch_is_cut_among_the_keys_one_reader_asked() {
        let loader = &data_loader::<_, i32>(ReadTogether, &batches());
        let asked = |reader, keys: std::ops::Range<i32>| {
            let asks = keys.map(|key| loader.load_one(key));
            nest_rs_core::with_ambient(Arc::new(Reader(reader)), join_all(asks))
        };
        let (ada, bob, whole) = tokio::join!(
            asked("ada", 0..600),
            asked("bob", 0..1_100),
            loader.load_many(0..2_000),
        );

        let read_with = |found: Vec<Result<Option<usize>, Infallible>>| {
            let mut sizes: Vec<_> = found.into_iter().map(|Ok(size)| size).collect();
            sizes.dedup();
            sizes
        };
        assert_eq!(read_with(ada), [Some(600)]);
        assert_eq!(read_with(bob), [Some(1_000), Some(100)]);
        let Ok(whole) = whole;
        assert_eq!(whole.get(&0), Some(&2_000));
    }
}
