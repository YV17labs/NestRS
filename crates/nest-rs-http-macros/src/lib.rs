//! HTTP attribute macros, re-exported by `nest-rs-http`; the generated paths
//! (`::nest_rs_http::*`, `::nest_rs_core::*`) resolve at the call site.
#![warn(missing_docs)]
#![doc(test(attr(deny(warnings), allow(dead_code, unused_variables))))]

use proc_macro::TokenStream;

mod attr;
mod controller;
mod crud;
mod response;
mod routes;
mod trusted_proxy;
mod upload;

/// Generates `pub const PATH`, `pub const VERSIONS` (empty when unversioned)
/// and a hidden constructor the boot builds the controller with.
///
/// Class-level `#[use_guards(...)]` / `#[use_interceptors(...)]` /
/// `#[use_exception_filters(...)]` placed *below* `#[controller]` apply to
/// every route the controller mounts; they run *outside* any per-route binding
/// (first listed outermost), a controller's exception filters after the
/// route's own. A `#[meta(EXPR)]` below it is read by every route,
/// unless the route declares a value of the same type. An optional
/// `version = "1"` enables URI versioning.
/// The `Discoverable` impl is emitted by `#[routes]`.
///
/// # Expands to
///
/// The item unchanged, an inherent `impl` carrying the consts and the hidden
/// constructor and helpers, and a hidden trait impl `#[routes]` and `#[crud]` read
/// the struct through: its path, its versions, its layers, its `#[meta]` values,
/// how it is built and what that injects.
#[proc_macro_attribute]
pub fn controller(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(controller::controller(args, input).into()).into()
}

/// Applied to an `impl` block belonging to a `#[controller]`-marked struct.
/// Each method tagged with `#[get("/path")]`, `#[post]`, `#[put]`,
/// `#[delete]`, or `#[patch]` is wired as a route of the HTTP vocabulary:
/// every parameter a `nest_rs_http::FromRequest`, the return an
/// `IntoResponse` or a `Result` of one whose error is either a
/// `nest_rs_core::ToProblem` error — answered with the problem it describes,
/// or the opaque `500` when it describes none — or an error converting into
/// an `HttpError`. The error is read by its type, whatever the route's other
/// decorators: a response decorator shapes a success alone, and an `#[sse]`
/// route's `Result<SseStream, E>` opens the stream or answers the same way.
///
/// Per-method attributes (all consumed; no imports needed):
///
/// - `#[authorize(Action, Entity)]` — the route's authz posture: the class
///   gate (`nest_rs_authz::class_gate`), run right after the guards and before any
///   interceptor or filter the route declares, and its reads under the caller's
///   ability, each wire row the handler answers judged for that caller.
///   Mutually exclusive with `#[public]`. `#[authorize(Action, bind = Service)]`
///   also loads the row its path's one parameter names — the
///   controller's path included — into an `Authorized<Action, E>` parameter;
///   an entity written beside `bind` is the service's.
/// - `#[public]` — the route is reachable anonymously; global guards still run
///   and read the marker, and it reads nothing a grant guards.
/// - `#[public(Action, Entity)]` — the same opening with `#[authorize]`'s
///   arguments, `bind` included: the class gate and the reads, on the ability the
///   caller has (`define_visitor`'s for a visitor, `define`'s for a valid token).
/// - `#[use_guards(...)]` — container-resolved guards, first listed outermost.
/// - `#[use_exception_filters(...)]` — container-resolved
///   `nest_rs_core::ExceptionFilter`s, tried before the controller's and the
///   app's on a failure of the handler stage; a guard's refusal reaches none.
/// - `#[use_interceptors(...)]` — container-resolved `nest_rs_core::Interceptor`s,
///   after the guards and the class gate, inside the app's and the
///   controller's.
/// - `#[meta(EXPR)]` (repeatable) — typed metadata read back by a guard with
///   `nest_rs_http::Reflector`, over a value of the same type the controller
///   declares (value type: `Send + Sync + 'static`; evaluated once per process,
///   on the first read, so an expression reading runtime state reads it once).
/// - `#[api(summary, description, tags(...), response, multipart,
///   response_content_type, error(...), deprecated)]` — OpenAPI facets;
///   `deprecated = "YYYY-MM-DD"` also stamps the `Deprecation` header (RFC 9745)
///   on every answer. Rust's own `#[deprecated]` on a handler is refused, plain
///   or under a `#[cfg_attr]`.
///
/// The schema of a `Json<T>` request body is recorded into the route's
/// `HttpRouteMeta` (`T: nest_rs_http::schemars::JsonSchema`), and so is the
/// response's, read off the return type by its type — a `Json<T>`, bare,
/// inside a `Created` or a `Paginated`, inside a `Result`, an alias included,
/// or a typed answer naming its own body; raw `Response`/`String` returns
/// carry no schema unless `#[api(response = T)]` names one. The request's
/// parameters and body, unlike its answer, are read off the extractor's
/// spelling — `Json<T>`, `Form<T>`, `Query<T>`, `Header<T>`, `Path<…>`,
/// `Multipart`, bare or inside `Piped` or a `Result` — so one behind an alias
/// or a renamed import still extracts but is left out of the document; an
/// extractor reading a body of its own type documents it by that type. Two
/// parameters reading the body do not compile.
///
/// # Expands to
///
/// The impl block (verb/layer/response attrs stripped), one wrapper reading
/// the handler's parameters off the request it borrows and one `static`
/// pipeline site per route, and `impl nest_rs_core::Discoverable` attaching
/// the `HttpControllerMeta` route table the transport mounts — its mount
/// registering each route on the transport's `HttpRoutes`, its site's chains
/// composed against the container — and declaring, per parameter type, the
/// provider an extractor resolves per request (`Scoped<T>`, the service an
/// `#[authorize(A, bind = S)]` loads through),
/// which the boot's access graph checks.
#[proc_macro_attribute]
pub fn routes(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::__private::reroot_impl_half(args.into(), |args| {
        routes::routes(args.into(), input).into()
    })
    .into()
}

/// Grammar: `#[crud(service = UsersService, singular = "user", plural =
/// "users", ops = [list, get, ...], paginate = cursor|none, api(get(summary =
/// "…", description = "…"), ...))]`, where `service` names the entity's
/// `CrudService`, which the controller injects.
///
/// Every type a generated route names is read off that service: the entity
/// off `CrudService::Entity`, the create and update bodies off
/// `Creatable::Create` and `Updatable::Update`, and the answer off the
/// entity's `#[expose]`d wire type (`Exposed::Wire`). Each route reaches the
/// service through the controller's `#[inject]` field of its type, which
/// `#[controller]` declares by type, so the block may name its host through an
/// alias, an import or another module, and a service the controller does not
/// inject is refused once, at the block.
///
/// `api` gives a generated route the OpenAPI text a hand-written one carries in
/// `#[api]`; an operation it does not name keeps its default summary, worded
/// off the controller's name (`UsersController` → `List Users`), or off the
/// nouns the block writes, in snake_case: `plural` words the list's and
/// `singular` the four others' (`plural = "countries"` → `List Countries`).
/// They change no path.
///
/// `ops` selects which operations to generate; omit it for all five. A write
/// op reads the service's trait — `create` `Creatable`, `update`
/// `Updatable`, `delete` `Deletable` — so one the service does not offer is
/// refused naming the trait to implement or the op to drop.
///
/// The generated list is **keyset-paginated by default** (`?first=&after=`,
/// the next page linked by `Link: <…>; rel="next"`, body a plain array of wire rows);
/// `paginate = none` opts out into the full collection, backstopped by
/// `CrudService::list`'s hard cap.
///
/// Guards are declared once on the controller (`#[use_guards(...)]` on the
/// struct) and every generated route inherits them. A hand-written
/// `list`/`get`/`create`/`update`/`delete` method overrides its generated
/// counterpart, and `api(<op>(…))` or `paginate` beside it is refused, since
/// nothing generated reads it, as is a noun no generated default summary reads.
/// The generated `get`, `update` and `delete` read the id from their route's
/// one path parameter, so a controller whose path names one of its own refuses
/// them at compile time.
///
/// # Expands to
///
/// A hidden alias of the service, read off the block's host so that one no
/// `#[controller]` decorates is refused there; one per type the generated methods
/// name, read off that alias; a hidden function reaching the service through the
/// controller's field; and the missing CRUD methods synthesized onto the impl
/// block (each delegating to `CrudService` behind `#[authorize(Action, Entity)]`,
/// with its own verb and `#[api]` attrs — the create answering
/// `Created<Json<T>>`, the cursor list `Paginated<Json<Vec<T>>>`), the whole
/// block re-emitted under `#[routes]`. A write failure maps to 409/403/404; any
/// other `RepoError` is logged and answers an empty-bodied 500.
#[proc_macro_attribute]
pub fn crud(args: TokenStream, input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::__private::reroot_as("`#[crud]`", crud::entry(args, input).into()).into()
}

/// `#[http_code(N)]` — override the response status (`200..=999`). A marker
/// consumed by `#[routes]`, written bare or path-qualified. Mutually exclusive
/// with `#[redirect]`.
///
/// # Expands to
///
/// On its own, a compile error: a marker reaching this entry sits outside a
/// `#[routes]` impl or under an alias. Under `#[routes]`, the handler's success
/// path sets the status; the `Err` path keeps its own.
#[proc_macro_attribute]
pub fn http_code(_args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(response::unread("http_code", item).into()).into()
}

/// `#[response_header("name", "value")]` — append a header to the response.
/// Stacks with `#[http_code]` and `#[redirect]`; repeatable. A marker consumed
/// by `#[routes]`, written bare or path-qualified.
///
/// # Expands to
///
/// On its own, a compile error naming `#[routes]`. Under `#[routes]`, a header
/// insert on the handler's success path; `set-cookie` appends instead.
#[proc_macro_attribute]
pub fn response_header(_args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(response::unread("response_header", item).into()).into()
}

/// `#[redirect("url"[, code])]` — discard the handler's payload and return a
/// redirect. Status defaults to `307` and must be in `300..=399`. Mutually
/// exclusive with `#[http_code]`. The decorated method's body must be empty
/// — `#[routes]` does not call it. A marker consumed by `#[routes]`, written
/// bare or path-qualified.
///
/// # Expands to
///
/// On its own, a compile error naming `#[routes]`. Under `#[routes]`, a handler
/// that never calls the method and answers the redirect, with any stacked
/// `#[response_header]` applied.
#[proc_macro_attribute]
pub fn redirect(_args: TokenStream, item: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(response::unread("redirect", item).into()).into()
}

/// `trusted_proxy!("10.42.0.0/16")` — a `TrustedProxy` from a literal, an
/// address or a CIDR range, checked as the program compiles.
///
/// # Expands to
///
/// A block evaluating a constant `TrustedProxy`, so an entry the type refuses —
/// neither form, a `/0`, a prefix past its address, bits set past the prefix —
/// is a compile error in the words the boot would have used. Anything but a
/// string literal is a compile error naming `.parse()?`.
#[proc_macro]
pub fn trusted_proxy(input: TokenStream) -> TokenStream {
    ::nest_rs_codegen::reroot(trusted_proxy::expand(input.into())).into()
}

/// `#[upload]` — a `multipart/form-data` body declared by a struct: its text
/// fields, each as an `#[input]` field is, then the file.
///
/// # Expands to
///
/// The struct, its text fields' attributes taken off, a hidden `#[input]` of its
/// form, and the impls of `nest_rs_core::Upload`, which a declaration refused
/// fails as it compiles, and of `nest_rs_http::FromRequest`, with the body the
/// route documents.
#[proc_macro_attribute]
pub fn upload(args: TokenStream, input: TokenStream) -> TokenStream {
    let expanded = upload::expand(args.into(), input.into());
    ::nest_rs_codegen::reroot(expanded.unwrap_or_else(|refused| refused.to_compile_error())).into()
}
