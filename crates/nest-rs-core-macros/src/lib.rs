//! Surface-agnostic nestrs decorators (`#[injectable]`, `#[interceptor]`,
//! `#[module]`, `#[hooks]`, `#[input]`, `#[instance]`, `#[main]`) and
//! `#[derive(Layer)]`, re-exported by `nest-rs-core`.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod entry;
mod hooks;
mod injectable;
mod input;
mod instance;
mod interceptor;
mod layer;
mod module;
mod output;
mod wire_enum;

/// Declares a struct as a provider: `#[inject]` fields resolve via
/// `container.get()` (or `get_dyn` for `Arc<dyn Trait>`), other fields are the
/// struct's own state and hold their `Default::default()`; with no `#[inject]`
/// field written, whatever its `#[cfg]`, the struct's own `Default` impl builds
/// it, and a struct with no field at all is built as written, with no `Default`.
///
/// A field the container provides is refused without `#[inject]`, never filled
/// with a `Default`: an `Arc<…>`, or a type stating `ProviderResidency` (a
/// provider, a `#[config]`, a type a framework module provides), bare or in an
/// `Option`.
///
/// Emits `impl Discoverable` (so the struct can sit in
/// `#[module(providers = [...])]`) and `impl ProviderResidency` (`true` for a
/// singleton, `false` for `request` and `transient`).
///
/// One key, `scope = singleton | request | transient` (default `singleton`):
///
/// - `request` builds once per request, resolved through a `RequestScope` (e.g.
///   a handler's `Scoped<T>` parameter); it may depend on singletons and on other
///   request-scoped providers, one instance each per request, and no singleton
///   may depend on it.
/// - `transient` builds a fresh instance on every resolution; it may depend on
///   singletons and request-scoped providers, and one depending (transitively)
///   on itself panics with a cycle diagnostic at resolution time.
#[proc_macro_attribute]
pub fn injectable(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(injectable::injectable(args, input).into()).into()
}

/// Declares a struct as an interceptor a module brings around the guards of
/// every unit it serves: a singleton provider, built like an `#[injectable]`
/// one, that each site composes from the container once.
///
/// `stage = unit` is required: it sees a denial too — an opening, written
/// in the source. An app-wide interceptor at the handler stage, after the guards
/// and the class gate, is the root's `GlobalInterceptors<(…)>`, and bare, or
/// `stage = handler`, is refused naming it.
///
/// One written for one edge's units names their view as its impl does,
/// `#[interceptor(stage = unit, view = HttpView)]` beside
/// `impl Interceptor<HttpView>`, and costs the other edges nothing.
///
/// Its order within its stage is its `Layer::priority`, then module import
/// order; a type the app also lists runs once.
#[proc_macro_attribute]
pub fn interceptor(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(interceptor::interceptor(args, input).into()).into()
}

/// Implements `Layer` for a guard, an interceptor, an exception filter or a
/// global pipe — the trait every layer family extends — so the type writes
/// only its family's trait.
///
/// One optional helper attribute, `#[layer(priority = …)]`, an `i8` ordering
/// the layer within one site of its stage (lower first, never ahead of a
/// broader site's); without it, declaration order decides.
#[proc_macro_derive(Layer, attributes(layer))]
pub fn derive_layer(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(layer::derive_layer(input).into()).into()
}

/// Registers a provider's lifecycle hooks; `App` invokes each method tagged
/// with a phase attribute:
///
/// - `#[on_module_init]` / `#[on_application_bootstrap]` — after wiring,
///   before serving. An error aborts boot.
/// - `#[on_module_destroy]` / `#[before_application_shutdown]` /
///   `#[on_application_shutdown]` — after transports stop, best-effort.
///
/// A hook is `async fn(&self)` returning `()` or
/// `Result<(), E: Into<anyhow::Error>>`; one phase per method, and the phase
/// attribute takes no argument. `#[hooks]` itself takes none.
#[proc_macro_attribute]
pub fn hooks(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(hooks::hooks(args, input).into()).into()
}

/// Declares a module, with two keys, each taking a list, each written once:
/// `imports` holds types (a static `Module`, e.g. `HttpModule` or
/// `RedisModule<Cache>`) or call expressions (a configured `DynamicModule`,
/// e.g. `HttpModule::for_root(cfg)`); `providers` holds
/// `Foo` (a `Discoverable` type) or `Foo as dyn Trait` (a trait-object binding).
///
/// A binding takes a singleton — an edge host, or a `scope = request` or
/// `scope = transient` provider, bound so is a compile error — and holds one
/// `Foo` under its own type and each trait it is listed with. A provider is
/// listed once: a bare `Foo` beside its binding, or an entry written twice, is
/// a compile error.
///
/// A provider an edge's decorator made a host brings what the edge runs on: the
/// module imports it bare (`HttpModule` for a `#[controller]`), so an adapter
/// writes its port and the module providing its guards.
///
/// A diamond import builds its providers once; a dynamic import is not
/// deduplicated, and its expression is evaluated once. Providers register in
/// dependency order, whatever their order in the list. A missing dependency
/// fails the boot with a `MissingDependencyError` / `AccessGraphError`, a
/// provider cycle with a `ProviderCycleError`, and a provider whose
/// dependency nothing had registered yet when its module built it — across an
/// import cycle, or registered later by a hand-written module — with an
/// `UnbuiltProviderError`.
///
/// Emits `impl Module` and a hidden link-time descriptor the boot's
/// access-graph check reads.
#[proc_macro_attribute]
pub fn module(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(module::module(args, input).into()).into()
}

/// The wire-DTO shorthand: derives `Serialize`, `Deserialize`, `Validate` and
/// `JsonSchema` through the framework (the DTO's crate needs no `serde`,
/// `validator` or `schemars` line), plus `#[serde(deny_unknown_fields)]`, so an
/// unknown field on the wire (e.g. `is_admin: true`) is rejected at parse time.
///
/// Each field is held to its own `#[validate(…)]` rules, then to those its type declares, at any
/// depth through an `Option`, a list, a map, a pointer and a tuple, and the whole to its `schema`
/// once they passed: `nested` is refused, and `skip` runs neither. A type that declares rules is
/// refused where none of them would run, a map's key among others.
///
/// `#[pipe(Trim, Lowercase)]` on a field normalizes it as it is decoded, before its rules, on every
/// edge: each names a [`FieldPipe`]. An `InputObject` is derived beneath this decorator.
///
/// [`FieldPipe`]: https://docs.rs/nest-rs-pipes/latest/nest_rs_pipes/trait.FieldPipe.html
///
/// Each `#[validate(…)]` rule says what it refuses, quoting a bound the source writes and
/// never one it reads; `message = "…"` says it otherwise, and `message = t!("…")` in each
/// language of the app.
///
/// Takes no argument, and only a struct with named fields; an enum of unit
/// variants takes `#[wire_enum]`. Other derives (`Debug`, `Clone`) may be added
/// beside it; deriving one of the four again is a conflicting impl (`E0119`).
#[proc_macro_attribute]
pub fn input(args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(input::input(args, item).into()).into()
}

/// The reply-DTO shorthand: derives `Serialize` and `JsonSchema` through the
/// framework (the DTO's crate needs no `serde` or `schemars` line), for a value
/// an edge sends and never decodes — no `Deserialize`, no `Validate`, which
/// `#[input]` carries for what an edge reads.
///
/// Takes no argument, and a struct or an enum. Other derives (`Debug`,
/// `Clone`) and `#[serde(…)]` attributes may be added beside it.
#[proc_macro_attribute]
pub fn output(args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(output::output(args, item).into()).into()
}

/// The enum both decoded and sent: derives `Serialize`, `Deserialize` and
/// `JsonSchema` through the framework (its crate needs no `serde` or `schemars`
/// line), plus the value shape they and a column's derives require — `Clone`,
/// `Copy`, `Debug`, `PartialEq`, `Eq` — for a column's enum or a claims role.
///
/// Takes `graphql` alone, for `async_graphql::Enum` too, through the umbrella's
/// `graphql` feature, explicit because features unify across a workspace, and
/// refuses anything but an enum of unit variants. It emits nothing from SeaORM:
/// `EnumIter`, `DeriveActiveEnum` and their attributes stay the developer's. An
/// enum only sent takes `#[output]`.
#[proc_macro_attribute]
pub fn wire_enum(args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(wire_enum::wire_enum(args.into(), item.into())).into()
}

/// Declares a unit struct as an `Instance` marker: one instance of a resource
/// an app opens more than once, told apart by this type.
///
/// Its name is the ident in snake case (`ReadReplica` reads `read_replica`),
/// inserted after its config's vendor (`<PREFIX>_REDIS__READ_REPLICA__*`).
/// Takes no argument; refuses a struct with fields or generics, `Unnamed`, a
/// name holding `__` and the layout's reserved words. Emits the `Instance`
/// impl and a link-time declaration, so two markers reading one name are
/// refused at first use.
#[proc_macro_attribute]
pub fn instance(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(instance::instance(args.into(), input.into())).into()
}

/// The binary's entry point, on an `async fn`: runs the body on tokio's
/// multi-threaded runtime (every driver enabled, sized by
/// `TOKIO_WORKER_THREADS`), then shuts the runtime down within what is left of
/// the shutdown hooks' budget, abandoning and logging a blocking task still
/// running rather than waiting on it.
///
/// It installs the `SIGINT` / `SIGTERM` handlers before the body runs, so the
/// first signal stops the boot at its next await or drains the serving app,
/// and one received before any app exists exits at once with 130 / 143, unless
/// a command the body runs in place of an app took it.
///
/// It captures the binary's name, version and description from its package's
/// manifest as the process's `AppIdentity`, before the body runs.
///
/// Takes no argument. The app's manifest needs no `tokio` line for it.
#[proc_macro_attribute]
pub fn main(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(entry::main(args, input).into()).into()
}

/// The sentences the decorators write into a validation rule, as `nest-rs-core` lists
/// them.
#[doc(hidden)]
#[proc_macro]
pub fn rule_sentences(_: TokenStream) -> TokenStream {
    let sentences = ::nest_rs_codegen::__private::RULE_SENTENCES;
    ::quote::quote!(&[#(#sentences),*]).into()
}
