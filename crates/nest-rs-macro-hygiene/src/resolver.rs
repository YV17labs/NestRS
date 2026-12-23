//! `#[resolver]` + `#[operations]`, through the umbrella alone: a resolver's
//! and its fields' guards, interceptors and exception filters, a
//! request-scoped parameter and a guard-attached one, included.
//!
//! `#[operations]` wraps async-graphql's `#[Object]`, which roots its paths at
//! the call site's manifest, falling back to a bare `::async_graphql`; this
//! compile fails if the `crate = ` override is ever dropped.

use nest_rs::core::{Ambient, Layer, Scoped, UnitContext, async_trait};
use nest_rs::graphql::async_graphql::SimpleObject;
#[cfg(feature = "authz")]
use nest_rs::graphql::async_graphql::futures_util::stream::BoxStream;
use nest_rs::graphql::async_graphql::futures_util::stream::{self, Stream};
use nest_rs::graphql::{GraphqlView, operations, resolver};
use nest_rs::guards::{Denial, Guard, GuardFor};

/// The federated type; its `@key` comes from the entity resolver's arguments.
#[derive(SimpleObject)]
#[graphql(crate = "::nest_rs::graphql::async_graphql")]
pub struct Greeting {
    pub id: i32,
    pub text: String,
}

/// The lead snippet of `/graphql/`, verbatim.
#[resolver]
pub struct GreetingResolver;

#[operations]
impl GreetingResolver {
    #[query]
    #[public]
    async fn greeting(&self, name: Option<String>) -> String {
        format!("Hello, {}!", name.as_deref().unwrap_or("World"))
    }

    #[query]
    #[public]
    async fn operator(&self, operator: Ambient<crate::operator::HygieneOperator>) -> String {
        operator.into_inner().0
    }

    #[subscription]
    #[public]
    async fn greetings(&self) -> impl Stream<Item = String> {
        stream::iter(["Hello, World!".to_string()])
    }

    #[entity]
    #[public]
    async fn find_greeting_by_id(
        &self,
        id: i32,
    ) -> nest_rs::graphql::async_graphql::Result<Greeting> {
        Ok(Greeting {
            id,
            text: "Hello, World!".to_owned(),
        })
    }

    #[query]
    #[public]
    fn farewell(&self) -> String {
        "Goodbye!".to_owned()
    }

    #[query]
    #[public]
    fn steady(&self) -> Result<String, crate::never::Never> {
        Ok("steady".to_owned())
    }

    #[cfg(feature = "seaorm")]
    #[query]
    #[authorize(nest_rs::authz::Read, crate::entity::Entity)]
    fn note_count(&self) -> u64 {
        0
    }

    #[cfg(feature = "seaorm")]
    #[query]
    #[public(nest_rs::authz::Read, crate::entity::Entity)]
    fn public_note_count(&self) -> u64 {
        0
    }

    #[cfg(feature = "authz")]
    #[query]
    #[public(nest_rs::authz::Read, crate::capability::HygieneExports)]
    fn open_export(&self) -> bool {
        true
    }

    #[cfg(feature = "authz")]
    #[mutation]
    #[authorize(nest_rs::authz::Manage, crate::capability::HygieneExports)]
    fn export(&self) -> bool {
        true
    }

    /// Under a posture naming an entity or a capability a stream is filtered by
    /// item, and one a type names is answered as under a bare `#[public]`: boxed,
    /// here.
    #[cfg(feature = "authz")]
    #[subscription]
    #[authorize(nest_rs::authz::Read, crate::capability::HygieneExports)]
    async fn exports(&self) -> BoxStream<'static, i32> {
        Box::pin(stream::iter([1]))
    }

    /// A stream named by its own type, from a `fn`.
    #[cfg(feature = "authz")]
    #[subscription]
    #[public(nest_rs::authz::Read, crate::capability::HygieneExports)]
    fn open_exports(&self) -> stream::Iter<std::ops::Range<i32>> {
        stream::iter(0..3)
    }

    /// A named stream behind a `Result`.
    #[cfg(feature = "authz")]
    #[subscription]
    #[authorize(nest_rs::authz::Read, crate::capability::HygieneExports)]
    async fn exports_or_refusal(
        &self,
    ) -> nest_rs::graphql::async_graphql::Result<BoxStream<'static, i32>> {
        Ok(Box::pin(stream::iter([1])))
    }

    /// An operation compiled out takes its root field and guard with it.
    #[cfg(any())]
    #[query]
    #[public]
    #[use_guards(crate::does_not_exist::Guard)]
    async fn compiled_out(
        &self,
        input: crate::does_not_exist::Input,
    ) -> crate::does_not_exist::Output {
        crate::does_not_exist::answer(input)
    }

    /// async-graphql's `#[Object]` reads a plain `#[cfg]` only, so a
    /// `#[cfg_attr]` must reach it unfolded.
    #[cfg_attr(all(), cfg(any()))]
    #[query]
    #[public]
    fn compiled_out_by_cfg_attr(&self) -> crate::does_not_exist::Output {
        crate::does_not_exist::answer()
    }

    #[subscription]
    #[public]
    async fn farewells(&self) -> impl Stream<Item = String> {
        stream::iter(["Goodbye!".to_string()])
    }

    /// A duplicate operation name under an excluding condition is not a duplicate field.
    #[cfg(any())]
    #[query]
    #[public]
    fn farewell_elsewhere(&self) -> String {
        "Goodbye!".to_owned()
    }
}

#[derive(SimpleObject)]
#[graphql(complex, crate = "::nest_rs::graphql::async_graphql")]
pub struct Parcel {
    pub id: i32,
}

/// A value `#[meta]` declares, read by type.
pub struct HygieneLimit(pub u32);

#[resolver]
#[meta(HygieneLimit(100))]
pub struct ParcelResolver;

#[operations]
impl ParcelResolver {
    #[query]
    #[public]
    #[meta(HygieneLimit(10))]
    fn parcel(&self) -> Parcel {
        Parcel { id: 1 }
    }

    /// A field resolver compiled out through a `#[cfg_attr]`, likewise.
    #[cfg_attr(all(), cfg(any()))]
    #[field_resolver]
    fn gone(
        &self,
        parent: &Parcel,
        loader: &crate::does_not_exist::DataLoader<crate::does_not_exist::Loader>,
    ) -> crate::does_not_exist::Output {
        crate::does_not_exist::answer(parent, loader)
    }
}

#[derive(SimpleObject)]
#[graphql(complex, crate = "::nest_rs::graphql::async_graphql")]
pub struct Shelf {
    pub id: i32,
}

/// Per request: what a field reaches through a `Scoped<T>` parameter.
#[nest_rs::core::injectable(scope = request)]
#[derive(Default)]
pub struct HygieneShelfCount;

/// A resolver binding the pipeline's layers on itself, on a root field and on
/// a field resolver.
#[resolver]
#[use_interceptors(crate::pipeline::HygieneUnitAudit)]
#[use_exception_filters(crate::pipeline::HygieneUnitRefusal)]
pub struct ShelfResolver;

#[operations]
impl ShelfResolver {
    #[query]
    #[public]
    #[use_interceptors(crate::pipeline::HygieneCache)]
    #[use_exception_filters(crate::pipeline::HygieneUnitRefusal)]
    fn shelf(&self, count: Scoped<HygieneShelfCount>) -> Shelf {
        let _ = count;
        Shelf { id: 2 }
    }

    #[field_resolver]
    #[use_interceptors(crate::pipeline::HygieneUnitAudit)]
    fn label(&self, parent: &Shelf, count: Scoped<HygieneShelfCount>) -> String {
        let _ = count;
        format!("shelf {}", parent.id)
    }
}

/// Checks each field it is bound on, through `check`.
#[nest_rs::core::injectable]
#[derive(Layer)]
pub struct HygieneFieldGuard;

#[async_trait]
impl Guard for HygieneFieldGuard {
    async fn check(&self, _cx: &mut UnitContext<'_>) -> Result<(), Denial> {
        Ok(())
    }
}

impl GuardFor<GraphqlView> for HygieneFieldGuard {}

/// A resolver guarding its fields, a field adding the guard of its own and
/// one re-running the resolver's.
#[resolver]
#[use_guards(HygieneFieldGuard)]
pub struct DeskResolver;

#[operations]
impl DeskResolver {
    #[query]
    #[public]
    #[use_guards(HygieneFieldGuard)]
    fn desk(&self) -> i32 {
        1
    }

    #[query]
    #[public]
    #[force_guards(HygieneFieldGuard)]
    fn desk_again(&self) -> i32 {
        2
    }
}
