//! GraphQL decorator macros, re-exported by `nest-rs-graphql`: `#[resolver]` on
//! the struct (construction), `#[operations]` on its impl (the operations).
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod crud;
mod dataloader;
mod resolver;

/// Declares a GraphQL resolver struct; its operations go under
/// [`macro@operations`] on the impl block.
///
/// `#[use_guards(...)]` here runs on every field of the impl, a field
/// resolver's included; `#[use_interceptors(...)]` and
/// `#[use_exception_filters(...)]` here wrap every root field. A method's own
/// stack inside them. A denial short-circuits as a GraphQL error. A
/// `#[meta(EXPR)]` here is declared for every root field, under a field's own
/// value of the same type.
///
/// # Expands to
///
/// The original struct, its hidden constructor and helpers, a hidden trait impl
/// `#[operations]` and `#[crud]` read the struct through — its layers, its
/// `#[meta]` values, how it is built and what that injects — and a
/// resolver-membership descriptor: a resolver listed in no reachable module's
/// `providers` is left out of the schema with a boot `warn`.
#[proc_macro_attribute]
pub fn resolver(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(resolver::resolver(args, input).into()).into()
}

/// `#[query]`/`#[mutation]` methods split into generated `#[Object]` roots and
/// `#[subscription]` methods into a generated `#[Subscription]` root, each
/// submitted to the link-time registry; `#[field_resolver]` methods become
/// `#[ComplexObject]` impls on the parent type.
///
/// The resolver's own `#[use_guards]`, `#[use_interceptors]` and
/// `#[use_exception_filters]` belong on the struct beside `#[resolver]`, not
/// here; a method binds its own beside its role.
///
/// Two parameters are no argument of the schema: the field's tail resolves
/// them once the guards and the gate passed. They are read by their type's
/// last segment, since no value tells a macro what to leave out of
/// async-graphql's argument list, and each through a function returning core's
/// type, so a namesake does not compile: `Scoped<T>` (`nest_rs_core::Scoped`), a
/// provider from the request's scope, and `Ambient<T>` (`nest_rs_core::Ambient`),
/// what a guard attached — a miss of either answers the opaque internal error,
/// the type filed at `error`.
///
/// A `&DataLoader<L>` parameter (`nest_rs_graphql::DataLoader`), read the same way,
/// on a root field as on a `#[field_resolver]`, is the request's loader, and no
/// argument of the schema.
/// It declares the need, as the method itself does for its resolver: the schema
/// build refuses a served field whose resolver, or whose loader's owner, the app
/// does not reach, naming the module to import.
///
/// **Every `#[query]`/`#[mutation]`/`#[subscription]` declares its access
/// posture** — forgetting one is a compile error, never a silently ungated
/// operation:
///
/// - `#[authorize(Action, Entity)]` — the macro emits the class gate
///   (`nest_rs_authz::class_gate`, run after the operation's guards) before the
///   call, and the operation reads under the caller's ability. What it answers
///   needs nothing more: each wire row was judged for that caller where
///   `#[expose]`'s conversion built it, whatever shape holds it.
/// - `#[public(Action, Entity)]` — a caller with no credential is admitted, with
///   `#[authorize]`'s arguments and gate on the ability that caller has.
/// - `#[public]` — a caller with no credential is admitted, and the operation
///   reads nothing a grant guards: no gate, the ability withheld from its reads.
///   Struct- and method-level `#[use_guards]` still run.
///
/// A `#[field_resolver]` takes neither: it inherits the operation's posture
/// (bind `#[use_guards]` beside it for an extra per-field gate).
///
/// `#[meta(EXPR)]` (repeatable) on a root field declares a value for it, read
/// over the resolver's of the same type; a `#[field_resolver]` declares none.
///
/// **A `#[subscription]` declares the same posture**, its layers and gate run
/// once, at subscribe; every item is a push, so a wire row its stream builds as
/// the socket polls it is judged for the subscriber, a rule only a read could
/// decide granting nothing, and a row built for another caller resolves for no
/// one. Carry the row (`Model`) on the event and build the wire row in the
/// stream. Each item is an answer of its own: a stream that reads the rows of several ahead of them
/// exposes them where it reads them, `page.expose()`. The method is a `fn` or an
/// `async fn` returning `impl Stream<Item = T>` or a stream a type names
/// (`BoxStream<'static, T>`), under any posture, optionally behind a
/// literally-spelled `Result<…>`; an aliased `Result` is a compile error that
/// names itself.
///
/// **One `#[ComplexObject]` per wire type** (an async-graphql limit): a
/// `#[field_resolver]` and an auto-resolved `#[expose]`d relation on the same
/// entity collide as `E0119` deep in the expansion. Pick one source per type.
///
/// # Expands to
///
/// `#[query]`/`#[mutation]` methods split into hidden
/// `__<Base>Query` / `__<Base>Mutation` `#[Object]` roots and `#[subscription]`
/// methods into a hidden `__<Base>Subscription` root (each registered with the
/// link-time registry), `#[field_resolver]` methods merge into one
/// `#[ComplexObject]` impl per parent type; each field declares its site,
/// submitted so the boot composes every one before any operation runs; plus an
/// `impl Discoverable` (with a no-op `register`) whose keys put each layer, each
/// `Scoped<T>` parameter's provider and each `bind = Service` inside the access
/// contract.
///
/// Each delegating method runs its field's pipeline, in order: the guards (the
/// app's pool on a root field, the resolver's and the method's), the posture's
/// class gate (`nest_rs_authz::class_gate`), the exception filters and
/// interceptors (on a root field the app's and the resolver's, then the
/// method's; on a field resolver its own alone), the
/// per-argument pipes, then the inherent method.
///
/// **A method keeps every attribute `#[operations]` does not consume**, as
/// written and in order, as a route's handler does: a `#[tracing::instrument]`
/// spans the inherent method's body and names its own `self` and parameters —
/// the arguments a pipe already converted, never those of a caller a guard or
/// the gate refused, and `err` records the method's own error — a
/// `#[resilient]`, under any name or any `#[cfg_attr]`, runs that body under
/// its policy, an app's own attribute named `resilient` is the app's, and a
/// `deny`, `warn` or `expect`, plain or under a `#[cfg_attr]`, holds that body.
/// The delegating method carries only what describes a field to
/// async-graphql, on the method as on each parameter: `#[graphql(…)]`, which
/// leaves the inherent method, the docs, each `#[cfg]` — one inside a
/// `#[cfg_attr]` unfolded — and each `#[allow]`, an `#[expect]` as an
/// `#[allow]` of the same lints, since it trips some of them and not others.
/// A `#[graphql(…)]` inside a `#[cfg_attr]` is refused: async-graphql would
/// never read it. Rust's `#[deprecated]` is refused, plain or under a
/// `#[cfg_attr]`, as on a route's handler: the field is the method's only
/// caller, and a client reads a field's deprecation off the schema, which
/// `#[graphql(deprecation = "…")]` writes.
///
/// What a field answers is read as async-graphql reads it: fallible when
/// spelled `Result<…>` or `FieldResult<…>`, its error then answered by its
/// type. A `Result` under another name is the field's GraphQL type whole,
/// refused where async-graphql cannot answer its error — a `#[resilient]`
/// operation's `ResilienceError<E>` among them, which is spelled out — by one
/// sentence at the return type, ahead of the bounds rustc then finds unmet.
#[proc_macro_attribute]
pub fn operations(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::__private::reroot_impl_half(args.into(), |args| {
        resolver::operations(args.into(), input).into()
    })
    .into()
}

/// Generates the CRUD operations of a resolver; it stands in for
/// `#[operations]`, never beside it. Operation names derive from the resolver's
/// name without `Resolver`: the list's is that name, the others' its singular
/// (`CountriesResolver` → `countries`/`country`/`create_country`/…). A resolver
/// already in the singular lists under it and an `s` (`UserResolver` → `users`).
///
/// Where that name gives the wrong noun, the block writes it: `plural` names
/// the list and `singular` the four others, in snake_case, served in camelCase; one
/// left out keeps the name read off the resolver. A noun giving the list and
/// another operation one name is refused, and so is one whose operations `ops`
/// leaves out. A method overriding an operation is renamed with its noun: under
/// the old name it is served beside the generated one.
///
/// `#[crud(service = UsersService, singular = "user", plural = "users", ops =
/// [list, get, ...], paginate = cursor|none)]`, where `service` names the
/// entity's `CrudService`, which the resolver injects. Every type an operation
/// names is read off that service — the entity, the create and update inputs
/// (`Creatable::Create`, `Updatable::Update`) — and the entity's `#[expose]`d
/// wire type (`Exposed::Wire`); each operation reaches the service through the
/// resolver's `#[inject]` field of its type, so a service the resolver does
/// not inject is refused once, at the block. Write a matching operation
/// method to override it — the macro keeps yours and skips its own, and
/// refuses a `paginate` beside your list, which nothing generated reads.
///
/// `ops` selects which operations to generate (omit for all five). A write op
/// reads the service's trait — `create` `Creatable`, `update` `Updatable`,
/// `delete` `Deletable` — so one the service does not offer is refused naming
/// the trait to implement or the op to drop.
///
/// The generated list query is **keyset-paginated by default**
/// (`first: Int, after: ID` — `after` is the previous page's last `id`,
/// UUID-v7 keys being time-ordered); `paginate = none` opts out into the
/// full collection, backstopped by `CrudService::list`'s hard cap.
///
/// `api(…)`, which documents a controller's generated routes, is refused: an
/// operation that needs a description is one you write, with its doc comment.
///
/// # Expands to
///
/// A hidden alias of the service, read off the block's host so that one no
/// `#[resolver]` decorates is refused there; one per type the operations name,
/// read off that alias; a hidden function reaching the service through the
/// resolver's field; and the missing operation methods — each delegating to the
/// entity's `CrudService` and declaring `#[authorize(Action, Entity)]` —
/// prepended to the impl block, then the whole block re-emitted under
/// `#[operations]`.
#[proc_macro_attribute]
pub fn crud(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::__private::reroot_as("`#[crud]`", crud::entry(args, input).into()).into()
}

/// Each method `async fn name(&self, keys: &[K]) -> HashMap<K, V>` (or
/// `Result<HashMap<K, V>, E>`) generates a hidden `Loader` named
/// `<Owner><Name>` and registers it with the link-time registry — no
/// `#[module(providers = [...])]` entry. The loader is
/// **request-scoped**, seeded into the GraphQL context and read by a root field
/// or a `#[field_resolver]` through a `&DataLoader<…>` parameter, which also
/// declares the need: the schema build refuses a served field whose loader's
/// owner the app does not reach, naming the module to import.
///
/// # Generated loader names
///
/// The loader type is named **`{Owner}{PascalMethod}`** — the owning struct's
/// name followed by the method name in PascalCase.
///
/// | Owner struct | `#[dataloader]` method | Generated loader |
/// |---|---|---|
/// | `UsersService` | `by_id` | `UsersServiceById` |
/// | `UsersService` | `by_org_id` | `UsersServiceByOrgId` |
/// | `PostsService` | `author` | `PostsServiceAuthor` |
///
/// Name the loader exactly that from the field that reads it:
/// `author: &DataLoader<UsersServiceById>`, `nest_rs::graphql::DataLoader`. The
/// method runs once for the keys asked under each ability, and the wire rows a
/// generated loader answers are judged under it.
///
/// # Expands to
///
/// Per method, a `<Owner><Name>` newtype implementing async-graphql's
/// `Loader<K>`, plus a link-time registration that builds the request's
/// `DataLoader` from the assembled container. The loader's `Error` is the method's `E`, or
/// `std::convert::Infallible` when the method returns a bare `HashMap`.
#[proc_macro_attribute]
pub fn dataloader(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(dataloader::dataloader(args, input).into()).into()
}
