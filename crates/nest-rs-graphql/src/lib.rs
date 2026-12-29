//! GraphQL support, mirroring HTTP's `#[controller]`/`#[routes]` model.
//! `#[resolver]` builds from the container and registers `#[query]` /
//! `#[mutation]` / `#[subscription]` in a link-time registry; the schema
//! composes itself at boot. A listed resolver brings [`GraphqlModule`], which
//! serves it over HTTP, subscriptions included: the same path carries `POST` and
//! the graphql-ws socket.
//!
//! # Pinned async-graphql version
//!
//! `src/resolver.rs` reads async-graphql's registry internals, so the workspace
//! pins the exact version, held by a compile-time canary in `resolver.rs` and the
//! `tests/integration/sdl_snapshot.rs` snapshot. To bump it: raise the pin, fix
//! the canary until the crate compiles, then review the SDL snapshot diff.
//! Each behaviour of async-graphql the crate reads is held by its tests:
//!
//! - `src/null_propagation.rs`: a failed field's key left out, the first of a
//!   field's selections to finish kept, a request's cached parse executed, and a
//!   mutation root field reading the errors filed so far off its context;
//! - `src/field_collection.rs`: a root field run once per selection (so a
//!   mutation's copies of one merge), a later copy's list items joined only where
//!   they are objects (`insert_value`, so a list of lists selected twice merges), a
//!   type condition applied to the concrete type, an interface it implements or the
//!   type its position resolves (`Fields::add_set`, so one on a union is rewritten
//!   where a member of it is resolved), `OverlappingFieldsCanBeMerged` comparing
//!   copies under one type condition alone (so copies naming different fields are
//!   refused) and no rule comparing their shapes (so copies answering in two shapes
//!   are refused), the parse `Request::set_parsed_query` caches being the one validated
//!   and executed, `check_recursive_depth` counting an inline fragment as a spread,
//!   and complexity and depth counting every field the document holds;
//! - `src/own_key.rs`: `null` for an object with no key, what finishes after a
//!   `null` dropped, and `__typename` answered under its response key by
//!   `Fields::add_set` and scored nothing;
//! - `src/operation_units.rs`: the private rule of `remove_skipped_selection`
//!   (copied), a directive reading `request.variables` alone (so a variable's
//!   default is filled in), a variable's Non-Null wrappers read by no validation
//!   rule (so a `null` is refused there), and `check_recursive_depth`'s bound;
//! - `src/request_extension.rs`: `Extension::validation` wrapping `check_rules`
//!   with the request's data attached, its errors said once;
//! - `src/document_cost.rs`: the walks `check_rules` inlines, which pay a
//!   fragment's expansion at each spread, a field's arguments read again at each
//!   row of a list (`Context::get_param_value` and `var_value` cloning, the rows
//!   resolved together), and the parser's argument values in
//!   `async-graphql-value`'s `Value`, whose pin moves with this one.

#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

/// This crate's span target — schema execution, subscriptions, and federation entities.
pub const TARGET: &str = "nest_rs::graphql";

mod ambient;
mod carried;
mod config;
mod context;
mod document_cost;
mod endpoint;
mod error;
mod federation;
mod field_answer;
mod field_collection;
mod field_spellings;
mod filed_facts;
mod loader;
mod module;
mod null_propagation;
mod opaque;
mod operation;
mod operation_units;
mod own_key;
mod parent_probe;
mod redact;
mod request_extension;
mod resolver;
mod root_fields;
mod scope;
mod subscription;
#[cfg(test)]
mod testing;
pub mod unit;
mod view;

pub use config::GraphqlConfig;
pub use context::BoxFuture;
pub use context::{GraphqlContextSeed, SeedLifetime};
pub use error::{
    CODE_EXTENSION, FIELD_ERRORS_EXTENSION, denial_to_graphql_error, pipe_error, problem_error,
};
pub use loader::DataLoader;
pub use module::{GraphqlModule, GraphqlSetup};
pub use opaque::Opaque;
pub use view::{FieldRole, GraphqlView};

#[doc(hidden)]
pub mod __private {
    //! Called by this framework's macro expansions and sibling crates. Not API:
    //! may change in any release.

    pub use crate::ambient::ambient_parameter;
    pub use crate::carried::Carried;
    pub use crate::context::{ENDPOINT, connection_data};
    pub use crate::error::{ErrorReport, ErrorReportChain, ErrorReportDeliberate, FieldFailure};
    pub use crate::field_answer::{
        AliasedAnswer, AliasedAnswerFallback, AliasedAnswers, AliasedError, AnsweredStream,
        FieldAnswer, FieldAnswers, LentItem,
    };
    pub use crate::field_spellings::schema_field_spelling;
    pub use crate::filed_facts::first_in_operation;
    pub use crate::loader::{
        GraphqlLoaderRegistration, GraphqlRelationRegistration, GraphqlRootLoaderRegistration,
        LoaderOwner, data_loader, seeded_loader,
    };
    pub use crate::module::RUNTIME;
    pub use crate::operation::{
        FieldGuards, GraphqlSite, IsStreamReturn, ROOT_FIELD, answers_a_stream, field_guard_stage,
        field_name, run_field, run_nested, served_field,
    };
    pub use crate::parent_probe::{ParentProbe, ParentProbeFallback};
    pub use crate::resolver::{
        GraphqlFieldRegistration, GraphqlResolverKind, GraphqlResolverObject,
        GraphqlResolverRegistration, GraphqlRootMember, GraphqlSiteRegistration,
        GraphqlSubscriptionObject, ResolverDescriptor, ResolverHost,
    };
    pub use crate::root_fields::{file_below_root, root_site};
    pub use crate::scope::{scoped_parameter, unprovided};
    pub use crate::subscription::compose_schema;

    pub use inventory;
    // Every operation's tail validates its arguments, with no dependency of the
    // resolver's crate on nest-rs-pipes.
    pub use nest_rs_pipes::__private::{DeclaredRules, NoRules, ValidateProbe};
}

pub use async_graphql;

/// Generate a resolver's standard CRUD operations on its impl block, in place
/// of [`operations`]; each one delegates to the entity's `CrudService` and
/// declares `#[authorize(Action, Entity)]`, as a hand-written one would.
pub use nest_rs_graphql_macros::crud;

/// Turn a data-layer impl block into batched DataLoaders, one per method, each
/// named `{Owner}{PascalMethod}`.
///
/// ```
/// use std::collections::HashMap;
/// use std::convert::Infallible;
/// use nest_rs_core::injectable;
/// use nest_rs_graphql::async_graphql::dataloader::Loader;
/// use nest_rs_graphql::dataloader;
///
/// #[injectable]
/// #[derive(Default)]
/// struct UsersService;
///
/// #[dataloader]
/// impl UsersService {
///     async fn by_id(&self, keys: &[i32]) -> HashMap<i32, String> {
///         keys.iter().map(|id| (*id, format!("user {id}"))).collect()
///     }
/// }
///
/// fn implements<T: Loader<i32, Value = String, Error = Infallible>>() {}
/// implements::<UsersServiceById>();
/// ```
pub use nest_rs_graphql_macros::dataloader;

/// Declare a [`resolver`](macro@resolver)'s operations on its impl block. Each operation
/// declares its posture, `#[public]`, `#[public(Action, Entity)]` or
/// `#[authorize(Action, Entity)]`; the gate `#[authorize]` emits runs in
/// `nest_rs_authz::graphql`, and each wire row an operation answers was judged for
/// its caller where it was built.
///
/// ```
/// use nest_rs_core::Discoverable;
/// use nest_rs_graphql::async_graphql::{Result, SimpleObject};
/// use nest_rs_graphql::{operations, resolver};
/// # use nest_rs_core::module;
/// # use nest_rs_graphql::GraphqlModule;
///
/// #[derive(SimpleObject)]
/// struct User {
///     id: i32,
///     name: String,
/// }
///
/// #[resolver]
/// struct UsersResolver;
///
/// #[operations]
/// impl UsersResolver {
///     #[query]
///     #[public]
///     async fn user(&self, id: i32) -> Result<Option<User>> {
///         Ok(Some(User { id, name: "Ada".into() }))
///     }
/// }
///
/// fn implements<T: Discoverable>() {}
/// # #[module(imports = [GraphqlModule], providers = [UsersResolver])]
/// # struct AppModule;
/// #
/// # async fn query(app: &nest_rs_testing::TestApp, query: &str) -> serde_json::Value {
/// #     let resp = app.http().post("/graphql").body_json(&serde_json::json!({ "query": query })).send().await;
/// #     resp.json().await.value().deserialize()
/// # }
/// #
/// # #[nest_rs_core::main]
/// # async fn main() -> nest_rs_core::anyhow::Result<()> {
/// implements::<UsersResolver>();
/// # let app = nest_rs_testing::TestApp::for_module::<AppModule>().await?;
///
/// let reply = query(&app, "{ user(id: 1) { name } }").await;
/// assert_eq!(reply["data"]["user"]["name"], "Ada");
/// # Ok(())
/// # }
/// ```
pub use nest_rs_graphql_macros::operations;
/// Mark a GraphQL resolver struct: built from the container, its
/// `#[use_guards(...)]`, `#[use_interceptors(...)]` and
/// `#[use_exception_filters(...)]` the resolver-scope layers.
///
/// ```
/// use std::sync::Arc;
/// use nest_rs_core::{injectable, module};
/// use nest_rs_graphql::{operations, resolver};
///
/// #[injectable]
/// #[derive(Default)]
/// struct GreetingService;
///
/// impl GreetingService {
///     fn greet(&self) -> String {
///         "hello".into()
///     }
/// }
///
/// #[resolver]
/// struct GreetingResolver {
///     #[inject]
///     svc: Arc<GreetingService>,
/// }
///
/// #[operations]
/// impl GreetingResolver {
///     #[query]
///     #[public]
///     async fn greeting(&self) -> String {
///         self.svc.greet()
///     }
/// }
///
/// #[module(providers = [GreetingService, GreetingResolver])]
/// struct AppModule;
/// # #[nest_rs_core::main]
/// # async fn main() -> nest_rs_core::anyhow::Result<()> {
/// # let app = nest_rs_testing::TestApp::for_module::<AppModule>().await?;
///
/// let resp = app
///     .http()
///     .post("/graphql")
///     .body_json(&serde_json::json!({ "query": "{ greeting }" }))
///     .send()
///     .await;
/// resp.assert_json(serde_json::json!({ "data": { "greeting": "hello" } })).await;
/// # Ok(())
/// # }
/// ```
///
/// Its interceptors and exception filters wrap each of its root fields, inside
/// the app's own; a `#[field_resolver]` runs only those declared on it.
/// `#[use_filters(...)]` is refused at compile time: an exception filter
/// catching `dyn Error + Send + Sync` takes its place.
///
/// ```compile_fail
/// use nest_rs_graphql::resolver;
///
/// #[resolver]
/// #[use_filters(SomeFilter)]
/// struct BadResolver;
/// ```
pub use nest_rs_graphql_macros::resolver;
