//! `#[resolver]`: construction on the struct. `#[operations]`: the
//! orchestration of the `#[query]` / `#[mutation]` / `#[subscription]` /
//! `#[field_resolver]` methods on its impl block.

use nest_rs_codegen::__private::pair;
use proc_macro::TokenStream;
use proc_macro2::{TokenStream as TokenStream2, TokenTree};
use quote::{ToTokens as _, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned as _;
use syn::{
    Attribute, FnArg, GenericArgument, Ident, ImplItem, ItemImpl, ItemStruct, LitStr, Path,
    PathArguments, Signature, Token, Type, TypeImplTrait, TypeParamBound, parse_quote,
};

use nest_rs_codegen::__private::layers::{LayerScope, Layers, take_layers};
use nest_rs_codegen::__private::{
    AUTHORIZED_NEEDS_BIND, BIND_NEEDS_AUTHORIZED, BIND_TAKES, Conditional, DispatchKeys,
    HandlerSite, HostBorrow, HostFns, HostMeta, HostMount, InjectableBody, SiteGuards, SiteItems,
    SitePosture, TailParam, VersionedEdge, ambient_type_ids, answer_span, authorized_entity,
    await_if_async, build_injectable_body, camel_case, cfg_attrs, cfg_predicate,
    concrete_signature, delegated_attrs, exception_filter_specs, force_guard_typeids,
    forwarded_arg_idents, forwarded_idents, from_container_method, guard_capability_bounds,
    handler_const, host_meta_fn, host_runtime_entry, host_trait_fns, impl_self_ident,
    injected_keys_with_layers, injected_methods_with_layers, injected_names_with_layers,
    injected_optional_fns, injected_remedies_fn, injects_impls, interceptor_specs,
    joined_predicates, key_as_written, layer_deps, mixed_site_ident, no_row_answered,
    no_tail_decoded, normalize_forwarded_args, nth_generic_type, one_role_per_method, piped_input,
    reject_meta_on_operations, return_type, scoped_specs, shared_receiver, site_items, site_ref,
    spelled, tail_param, take_posture, takes_value, type_label, unit_of_work_required,
    unknown_argument, validate_argument, withheld,
};

pub(crate) fn resolver(args: TokenStream, input: TokenStream) -> TokenStream {
    let args = TokenStream2::from(args);
    // Before the blanket refusal, so `version = "…"` gets its own sentence.
    if let Err(err) = VersionedEdge::Graphql.reject_version(&args) {
        return err.to_compile_error().into();
    }
    if let Err(err) = reject_resolver_args(&args) {
        return err.to_compile_error().into();
    }

    match pair::GRAPHQL.parse_host(input.into()) {
        Ok(item) => resolver_struct(item),
        Err(err) => err.to_compile_error().into(),
    }
}

pub(crate) fn operations(args: TokenStream, input: TokenStream) -> TokenStream {
    // Refused through the kept item: dropping the `impl` buries the real error
    // under `no method found` at every caller.
    let written = TokenStream2::from(input.clone());
    let expansion: TokenStream = match pair::GRAPHQL
        .reject_args(
            &TokenStream2::from(args),
            "a resolver's construction and provider-scope layers are declared by",
        )
        .and_then(|()| pair::GRAPHQL.parse_operations(input.into()))
    {
        Ok(item) => resolver_impl(item),
        Err(err) => err.to_compile_error().into(),
    };
    pair::GRAPHQL
        .keep_item_on_refusal(written, expansion.into(), &OPERATIONS_HELPERS, |item| {
            let self_ty = &item.self_ty;
            quote! {
                impl ::nest_rs_core::Discoverable for #self_ty {
                    fn register(
                        builder: ::nest_rs_core::ContainerBuilder,
                    ) -> ::nest_rs_core::ContainerBuilder {
                        builder
                    }
                }
            }
        })
        .into()
}

/// What `#[operations]` consumes off a method beside the layers and the posture.
const OPERATIONS_HELPERS: [&str; 6] = [
    "query",
    "mutation",
    "subscription",
    "entity",
    "field_resolver",
    "graphql",
];

fn reject_resolver_args(args: &TokenStream2) -> syn::Result<()> {
    if args.is_empty() {
        return Ok(());
    }
    Err(syn::Error::new_spanned(
        args,
        format!(
            "{} takes no arguments; tag methods with {} under {}",
            pair::GRAPHQL.host(),
            pair::GRAPHQL.collects(),
            pair::GRAPHQL.operations()
        ),
    ))
}

/// `#[resolver]` on the struct: construction + provider-scope layer
/// declarations, read back by `#[operations]` through `ResolverHost`.
fn resolver_struct(mut item: ItemStruct) -> TokenStream {
    let Layers {
        guards,
        interceptors,
        exception_filters,
        meta,
        ..
    } = match take_layers(&pair::GRAPHQL, LayerScope::Host, &mut item.attrs) {
        Ok(layers) => layers,
        Err(err) => return err.to_compile_error().into(),
    };
    let host_meta = host_meta_fn(&meta);

    // Read before the body strips `#[inject]`: `#[crud]` reaches its service
    // through the field of its type.
    let injected_fields = match injects_impls(&item, "resolver") {
        Ok(impls) => impls,
        Err(err) => return err.to_compile_error().into(),
    };
    let InjectableBody {
        ctor,
        dep_keys,
        dep_names,
        opt_keys,
        opt_names,
        remedies,
    } = match build_injectable_body(&mut item) {
        Ok(body) => body,
        Err(err) => return err.to_compile_error().into(),
    };

    let name = item.ident.clone();
    let name_str = name.to_string();
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    let from_container = from_container_method(&ctor);
    // Keys and index-aligned labels from one walk, so a missing layer is named at boot.
    let layers = layer_deps(guards.iter().chain(&interceptors).chain(&exception_filters));
    let injected_keys = injected_keys_with_layers(&dep_keys, &layers);
    let injected_names = injected_names_with_layers(&dep_names, &layers);
    let injected_optional = injected_optional_fns(&opt_keys, &opt_names);
    let injected_remedies = injected_remedies_fn(&remedies);
    let guard_specs = scoped_specs(&guards, quote!(dyn ::nest_rs_guards::Guard));
    let interceptor_specs = interceptor_specs(&interceptors);
    let exception_filter_specs = exception_filter_specs(&exception_filters);
    let capability_bounds = guard_capability_bounds(
        guards.iter(),
        quote!(::nest_rs_guards::GuardFor<::nest_rs_graphql::GraphqlView>),
    );

    // A generic resolver has no single `TypeId`, so it cannot be a `providers` entry.
    let descriptor = if item.generics.params.is_empty() {
        quote! {
            ::nest_rs_graphql::__private::inventory::submit! {
                ::nest_rs_graphql::__private::ResolverDescriptor {
                    resolver: || ::core::any::TypeId::of::<#name>(),
                    name: #name_str,
                }
            }
        }
    } else {
        quote!()
    };

    let residency = pair::GRAPHQL.host_residency(&name, &item.generics);
    let host_fns = host_trait_fns();

    quote! {
        #item

        #capability_bounds

        #residency

        #injected_fields

        impl #impl_generics #name #ty_generics #where_clause {
            #from_container

            #host_meta

            #[doc(hidden)]
            pub fn __nestrs_injected() -> ::std::vec::Vec<::core::any::TypeId> {
                #injected_keys
            }

            #[doc(hidden)]
            pub fn __nestrs_injected_names() -> ::std::vec::Vec<&'static str> {
                #injected_names
            }

            #injected_optional

            #injected_remedies
        }

        #[diagnostic::do_not_recommend]
        impl #impl_generics ::nest_rs_graphql::__private::ResolverHost for #name #ty_generics
        #where_clause
        {
            fn guard_specs() -> ::std::vec::Vec<::nest_rs_guards::__private::GuardSpec> {
                #guard_specs
            }

            fn interceptor_specs() -> ::std::vec::Vec<::nest_rs_core::__private::InterceptorSpec> {
                #interceptor_specs
            }

            fn exception_filter_specs()
                -> ::std::vec::Vec<::nest_rs_core::__private::ExceptionFilterSpec>
            {
                #exception_filter_specs
            }

            #host_fns
        }

        #descriptor
    }
    .into()
}

/// `self_ty`, an impl block's own tokens, read through the trait `#[resolver]`
/// implements on it: a host that is no resolver is refused at the type written.
pub(crate) fn resolver_host(self_ty: &Type) -> TokenStream2 {
    quote!(<#self_ty as ::nest_rs_graphql::__private::ResolverHost>)
}

/// `#[authorize(Action, Subject)]` or `#[public(Action, Subject)]` parsed off an
/// operation: what its declared access posture gates on.
struct AuthorizeSpec {
    action: Path,
    /// `None` when derived from `<Service as CrudService>::Entity` under `bind`.
    entity: Option<Path>,
    /// `bind = Service`: a by-id argument loaded into the `Authorized<Action, E>` parameter.
    bind: Option<Path>,
    /// The synthesized id argument's snake_case name (async-graphql camelCases
    /// it); `None` is `id`.
    id_arg: Option<Ident>,
}

/// One token in a posture's arguments; a keyed one keeps its key, where a repeat is spanned.
enum AuthorizeArg {
    Positional(Path),
    Bind(Ident, Path),
    IdArg(Ident, Ident),
}

/// The keys an operation's posture takes beside its action and subject.
const POSTURE_KEYS: &[&str] = &["bind", "id_arg"];

/// One token of `#[word(...)]`.
fn posture_arg(input: syn::parse::ParseStream, word: &'static str) -> syn::Result<AuthorizeArg> {
    if input.peek(Ident) && input.peek2(Token![=]) {
        let name: Ident = input.parse()?;
        input.parse::<Token![=]>()?;
        if name == "bind" {
            input
                .parse()
                .map(|p| AuthorizeArg::Bind(name, p))
                .map_err(refused(word, "bind", BIND_TAKES))
        } else if name == "id_arg" {
            input
                .parse()
                .map(|i| AuthorizeArg::IdArg(name, i))
                .map_err(refused(
                    word,
                    "id_arg",
                    "the id argument's name as a snake_case identifier, e.g. `id_arg = file_id`",
                ))
        } else {
            let spelled = name.to_string();
            Err(syn::Error::new_spanned(
                name,
                unknown_argument(word, &spelled, POSTURE_KEYS),
            ))
        }
    } else {
        input
            .parse()
            .map(AuthorizeArg::Positional)
            .map_err(|stopped| syn::Error::new(stopped.span(), posture_shape(word)))
    }
}

fn refused(
    word: &'static str,
    key: &'static str,
    takes: &'static str,
) -> impl Fn(syn::Error) -> syn::Error {
    move |stopped| syn::Error::new(stopped.span(), takes_value(word, Some(key), takes))
}

/// The posture's shape refusal, in the words of the attribute `word` names.
fn posture_shape(word: &str) -> String {
    format!(
        "expected `#[{word}(Action, Subject)]` — e.g. `#[{word}(Read, users::Entity)]`. \
         `bind = Service` (optionally `id_arg = ident`) binds the subject from an id argument, \
         and lets the entity be omitted (derived from `Service::Entity`): \
         `#[{word}(Update, bind = ArtworksService)]`"
    )
}

/// What an operation with no posture at all is told.
const POSTURE_REQUIRED: &str = "every `#[query]`/`#[mutation]`/`#[subscription]`/`#[entity]` \
     declares its access posture: `#[authorize(Action, Subject)]` (class-level gate, and the \
     reads it opens — e.g. `#[authorize(Read, users::Entity)]`) for a caller a principal backs, \
     `#[public(Action, Subject)]` for the same on what any caller may read, or a bare `#[public]` \
     (a caller with no credential is admitted, and the operation reads nothing a grant guards — \
     `#[use_guards]` guards still run)";

/// Read `#[word(Action, Subject)]` or `#[word(Action, bind = Service)]`.
fn gate_of(attr: &Attribute, word: &'static str) -> syn::Result<AuthorizeSpec> {
    let shape_err = || syn::Error::new_spanned(attr, posture_shape(word));
    if !matches!(attr.meta, syn::Meta::List(_)) {
        return Err(shape_err());
    }
    let args: Vec<AuthorizeArg> = attr.parse_args_with(|input: syn::parse::ParseStream| {
        let mut args = Vec::new();
        while !input.is_empty() {
            args.push(posture_arg(input, word)?);
            if !input.is_empty() {
                input
                    .parse::<Token![,]>()
                    .map_err(|stopped| syn::Error::new(stopped.span(), posture_shape(word)))?;
            }
        }
        Ok(args)
    })?;
    let mut positional: Vec<Path> = Vec::new();
    let mut bind: Option<Path> = None;
    let mut id_arg: Option<Ident> = None;
    // A repeated key is refused, never last-write-wins: `bind` picks the loading service.
    let mut keys: Vec<Ident> = Vec::new();
    for arg in args {
        match arg {
            AuthorizeArg::Positional(p) => positional.push(p),
            AuthorizeArg::Bind(key, p) => {
                keys.push(key);
                bind = Some(p);
            }
            AuthorizeArg::IdArg(key, i) => {
                keys.push(key);
                id_arg = Some(i);
            }
        }
    }
    nest_rs_codegen::Grammar::new(word, POSTURE_KEYS).take_all(&keys)?;
    if id_arg.is_some() && bind.is_none() {
        return Err(syn::Error::new_spanned(
            attr,
            "`id_arg` only applies with `bind = Service`",
        ));
    }
    if let Some(unmasked) = positional.iter().find(|p| p.is_ident("unmasked")) {
        return Err(syn::Error::new_spanned(
            unmasked,
            nest_rs_codegen::__private::unmasked_refused(),
        ));
    }
    let mut subject = positional;
    let (action, entity) = match (subject.len(), bind.is_some()) {
        (2, _) => {
            let entity = subject.remove(1);
            (subject.remove(0), Some(entity))
        }
        (1, true) => (subject.remove(0), None),
        _ => return Err(shape_err()),
    };
    Ok(AuthorizeSpec {
        action,
        entity,
        bind,
        id_arg,
    })
}

/// The parameter typed `Authorized<A, E>`, matched on the last path segment.
fn authorized_param(sig: &Signature) -> Option<&FnArg> {
    sig.inputs.iter().find(|arg| spelled(arg, "Authorized"))
}

/// The ident of the parameter typed `Authorized<A, E>`, matched on the last path segment.
fn authorized_param_ident(sig: &Signature) -> Option<Ident> {
    let FnArg::Typed(pt) = authorized_param(sig)? else {
        return None;
    };
    match &*pt.pat {
        syn::Pat::Ident(pi) => Some(pi.ident.clone()),
        _ => None,
    }
}

/// Grouping key for a `#[field_resolver]`'s parent type — its **last path
/// segment**, so `User` and `crate::wire::User` share one `#[ComplexObject]`
/// rather than colliding as `E0119`.
fn field_parent_key(ty: &Type) -> String {
    match ty {
        Type::Path(tp) => tp
            .path
            .segments
            .last()
            .map(|seg| seg.ident.to_string())
            .unwrap_or_else(|| quote!(#ty).to_string()),
        _ => quote!(#ty).to_string(),
    }
}

/// An operation parameter typed `Piped<P>`: the wrapper exposes the pipe's
/// input in its place and hands the operation the carrier.
struct PipedArg {
    ident: Ident,
    /// The carrier as the method spells it.
    carrier: Type,
    /// What the wire carries: the pipe's `In`.
    value_ty: Type,
}

fn piped_args(sig: &Signature) -> Vec<PipedArg> {
    sig.inputs
        .iter()
        .filter_map(|arg| {
            let FnArg::Typed(pt) = arg else { return None };
            let syn::Pat::Ident(pi) = &*pt.pat else {
                return None;
            };
            Some(PipedArg {
                value_ty: piped_input(&pt.ty)?,
                ident: pi.ident.clone(),
                carrier: (*pt.ty).clone(),
            })
        })
        .collect()
}

/// Each decoded argument `args` binds, held to the rules of every value it carries
/// and refused as a field error: every typed argument but a borrow (the
/// `Context`, a provider) and the names `skip`. On the wrapper's signature a
/// pipe's argument is still its wire value.
fn validate_args<'a>(
    args: impl IntoIterator<Item = &'a FnArg>,
    skip: &[&Ident],
) -> Vec<TokenStream2> {
    args.into_iter()
        .filter_map(|arg| {
            let FnArg::Typed(pt) = arg else { return None };
            let syn::Pat::Ident(pi) = &*pt.pat else {
                return None;
            };
            if matches!(&*pt.ty, Type::Reference(_)) || skip.contains(&&pi.ident) {
                return None;
            }
            let ident = &pi.ident;
            let check = validate_argument(&quote!(::nest_rs_graphql), &quote!(&#ident));
            Some(quote! {
                #check.map_err(::nest_rs_graphql::__private::FieldFailure::from)?;
            })
        })
        .collect()
}

/// What a method's return type is, read the way async-graphql reads it.
///
/// Fallible when its last segment is exactly `Result` or `FieldResult` with a
/// type argument, mirroring `async-graphql-derive`'s `OutputType::parse`. A
/// renamed `Result` reads as a value and is split by `nest_rs_core::__private::Answer`
/// ([`call_as_result`]).
enum Returned<'a> {
    Fallible(&'a Type),
    /// `()` for a method that declares no return type.
    Value(Box<Type>),
}

impl Returned<'_> {
    fn value(&self) -> Type {
        match self {
            Self::Fallible(ty) => (*ty).clone(),
            Self::Value(ty) => (**ty).clone(),
        }
    }
}

/// Whether `ty` holds an `impl Trait` anywhere but as the whole of itself.
fn nests_impl_trait(ty: &Type) -> bool {
    fn inside(ty: &Type) -> bool {
        match ty {
            Type::ImplTrait(_) => true,
            Type::Path(tp) => tp.path.segments.iter().any(|segment| {
                matches!(&segment.arguments, PathArguments::AngleBracketed(args)
                    if args.args.iter().any(|arg| matches!(arg, GenericArgument::Type(ty) if inside(ty))))
            }),
            Type::Reference(r) => inside(&r.elem),
            Type::Paren(p) => inside(&p.elem),
            Type::Group(g) => inside(&g.elem),
            Type::Tuple(t) => t.elems.iter().any(inside),
            Type::Array(a) => inside(&a.elem),
            Type::Slice(sl) => inside(&sl.elem),
            _ => false,
        }
    }
    !matches!(ty, Type::ImplTrait(_)) && inside(ty)
}

fn returned(sig: &Signature) -> Returned<'_> {
    let ty = match &sig.output {
        syn::ReturnType::Default => return Returned::Value(Box::new(parse_quote!(()))),
        syn::ReturnType::Type(_, ty) => &**ty,
    };
    if let Type::Path(tp) = ty
        && let Some(last) = tp.path.segments.last()
        && (last.ident == "Result" || last.ident == "FieldResult")
        && let PathArguments::AngleBracketed(args) = &last.arguments
        && let Some(value) = args.args.iter().find_map(|arg| match arg {
            GenericArgument::Type(value) => Some(value),
            _ => None,
        })
    {
        return Returned::Fallible(value);
    }
    Returned::Value(Box::new(ty.clone()))
}

pub(crate) fn ctx_param_ident(sig: &Signature) -> Option<Ident> {
    sig.inputs.iter().find_map(ctx_ident_of)
}

fn ctx_ident_of(arg: &FnArg) -> Option<Ident> {
    let FnArg::Typed(pt) = arg else { return None };
    let Type::Reference(reference) = &*pt.ty else {
        return None;
    };
    let Type::Path(tp) = &*reference.elem else {
        return None;
    };
    if tp.path.segments.last()?.ident != "Context" {
        return None;
    }
    match &*pt.pat {
        syn::Pat::Ident(pi) => Some(pi.ident.clone()),
        _ => None,
    }
}

/// Refuse a `&Context` that is not the operation's **first** parameter after
/// the receiver: async-graphql reads a later one as a schema argument.
fn reject_misplaced_ctx(sig: &Signature) -> syn::Result<()> {
    let expected = usize::from(matches!(sig.inputs.first(), Some(FnArg::Receiver(_))));
    for (index, arg) in sig.inputs.iter().enumerate() {
        if index == expected || ctx_ident_of(arg).is_none() {
            continue;
        }
        return Err(syn::Error::new_spanned(
            arg,
            "a `&Context` parameter comes first, directly after `&self` — async-graphql\'s \
             `#[Object]` recognises it only there and reads a later one as a schema argument, \
             which fails as an `InputType` bound on a type you never wrote. On an `#[entity]` \
             it also joins the `@key` the router matches on. Move it up, or drop it: the \
             decorator inserts one when the operation needs it",
        ));
    }
    Ok(())
}

/// Ensure the delegating signature has a `&Context`, inserted directly after
/// `&self`, the only place async-graphql recognises it.
fn ensure_ctx_param(sig: &Signature) -> (Signature, Ident) {
    if let Some(ident) = ctx_param_ident(sig) {
        return (sig.clone(), ident);
    }
    let ident = format_ident!("__guard_ctx");
    let mut sig = sig.clone();
    sig.inputs.insert(
        1,
        parse_quote!(#ident: &::nest_rs_graphql::async_graphql::Context<'_>),
    );
    (sig, ident)
}

#[derive(Clone, Copy)]
enum ChainSite {
    /// A root field: the app-wide pool folds in.
    Operation,
    /// An `#[entity]`: the federation site at `_entities` ran the pool.
    Entity,
    /// A `#[field_resolver]`: the root field it resolves under ran the pool.
    Field,
}

impl ChainSite {
    fn path(self) -> TokenStream2 {
        match self {
            Self::Operation => quote!(::nest_rs_graphql::__private::GraphqlSite::Operation),
            Self::Entity => quote!(::nest_rs_graphql::__private::GraphqlSite::Entity),
            Self::Field => quote!(::nest_rs_graphql::__private::GraphqlSite::Field),
        }
    }
}

/// One field's site as `#[operations]` declares it.
struct FieldSite<'a> {
    self_ty: &'a Type,
    method: &'a Ident,
    cfgs: &'a [TokenStream2],
    site: ChainSite,
    /// The field as a chain's log line and a refusal name it.
    label: &'a str,
    guards: &'a [Path],
    force_guards: &'a [Path],
    interceptors: &'a [Path],
    exception_filters: &'a [Path],
    /// The class gate the posture declares, a `ClassGate` expression.
    gate: Option<TokenStream2>,
    /// Whether the posture withholds the ability from the field's reads, a
    /// `bool` expression.
    withheld: TokenStream2,
    /// What the field's `Ambient<T>` parameters read, a `Vec<TypeId>` expression.
    ambient: TokenStream2,
}

/// The hidden items declaring a field's site beside its handler, as
/// `site_items` writes every site's, its guard stage included. A root field
/// folds its resolver's interceptors and exception filters and the app's; a
/// field resolver, no unit, only those declared on it.
fn field_site(site: &FieldSite<'_>) -> TokenStream2 {
    let FieldSite {
        self_ty,
        method,
        cfgs,
        site: kind,
        label,
        guards,
        force_guards,
        interceptors,
        exception_filters,
        gate,
        withheld,
        ambient,
    } = site;
    let class_gated = gate.is_some();
    let host = resolver_host(self_ty);
    let (host_interceptors, host_exception_filters, global) = match kind {
        ChainSite::Field => (
            quote!(::std::vec::Vec::new()),
            quote!(::std::vec::Vec::new()),
            quote!(::nest_rs_core::__private::GlobalLayers::NONE),
        ),
        ChainSite::Operation | ChainSite::Entity => (
            quote!(#host::interceptor_specs()),
            quote!(#host::exception_filter_specs()),
            quote!(::nest_rs_graphql::__private::ROOT_FIELD),
        ),
    };
    let method_guards = scoped_specs(guards, quote!(dyn ::nest_rs_guards::Guard));
    let force = force_guard_typeids(force_guards);
    let site_kind = kind.path();
    let label = LitStr::new(label, proc_macro2::Span::call_site());
    site_items(&SiteItems {
        self_ty,
        method,
        cfgs,
        host_interceptors,
        host_exception_filters,
        interceptors,
        exception_filters,
        global,
        guards: Some(SiteGuards {
            build: quote!(::nest_rs_graphql::__private::field_guard_stage),
            declaration: quote! {
                ::nest_rs_graphql::__private::FieldGuards {
                    host: #host::guard_specs(),
                    method: #method_guards,
                    force: #force,
                    site: #site_kind,
                    label: #label,
                    withheld: #withheld,
                    class_gated: #class_gated,
                    ambient: #ambient,
                }
            },
        }),
        class_gate: gate.clone(),
    })
}

/// What a field's wrapper answers: its value as a `FieldAnswer`, resolved
/// under the unit that built it, a `#[subscription]` each item it streams. A
/// stream a type names is wrapped as it is, `FieldAnswers<S>`: its item read
/// through `Stream` here, a type that is no stream would fail this signature,
/// ahead of the body's refusal saying why (`answers_a_stream`).
fn root_output(sig: &Signature, root: RootKind) -> syn::ReturnType {
    let value = returned(sig).value();
    match (root, &value) {
        (RootKind::Subscription, Type::ImplTrait(stream)) => {
            let item = stream_item(stream);
            parse_quote!(
                -> ::nest_rs_graphql::async_graphql::Result<
                    impl ::nest_rs_graphql::async_graphql::futures_util::Stream<
                        Item = ::nest_rs_graphql::__private::FieldAnswer<#item>,
                    >,
                >
            )
        }
        (RootKind::Subscription, _) => parse_quote!(
            -> ::nest_rs_graphql::async_graphql::Result<
                ::nest_rs_graphql::__private::FieldAnswers<#value>,
            >
        ),
        (RootKind::Query | RootKind::Mutation, _) => {
            let (value, _) = held_answer(&value, TokenStream2::new());
            parse_quote!(
                -> ::nest_rs_graphql::async_graphql::Result<
                    ::nest_rs_graphql::__private::FieldAnswer<#value>,
                >
            )
        }
    }
}

/// The item of `value`, a stream a type names, read through `AnsweredStream`.
fn answered_item(value: &Type) -> Type {
    syn::parse_quote_spanned! {value.span()=>
        <#value as ::nest_rs_graphql::__private::AnsweredStream>::Item
    }
}

/// The item a `#[subscription]` returning the `impl` type `stream` yields, read
/// as async-graphql reads it: the `Item` its last trait bound names, else that
/// bound's `Stream::Item`.
fn stream_item(stream: &TypeImplTrait) -> Type {
    let Some(bound) = stream
        .bounds
        .iter()
        .filter_map(|bound| match bound {
            TypeParamBound::Trait(bound) => Some(bound),
            _ => None,
        })
        .next_back()
    else {
        return Type::ImplTrait(stream.clone());
    };
    let named = bound
        .path
        .segments
        .last()
        .and_then(|last| match &last.arguments {
            PathArguments::AngleBracketed(args) => args.args.iter().find_map(|arg| match arg {
                GenericArgument::AssocType(assoc) if assoc.ident == "Item" => {
                    Some(assoc.ty.clone())
                }
                _ => None,
            }),
            _ => None,
        });
    named.unwrap_or_else(|| {
        parse_quote!(
            <dyn #bound as ::nest_rs_graphql::async_graphql::futures_util::Stream>::Item
        )
    })
}

/// The developer's call as the tail's `Result<T, FieldFailure>`. A value
/// return goes through `nest_rs_core::__private::Answer`, which knows a
/// `Result` by its type; a `#[subscription]`'s is refused there at compile
/// time instead.
fn call_as_result(sig: &Signature, call: TokenStream2, root: RootKind) -> TokenStream2 {
    if let Returned::Fallible(_) = returned(sig) {
        // By type, never `Into`: an error nobody meant for the client answers
        // opaquely, its chain logged (`nest_rs_graphql`'s error tiers). The
        // report is built by its constructor, never by a call here: on a
        // `Result<T, !>` that call would be unreachable code.
        return quote! {
            ::core::result::Result::map_err(
                ::core::result::Result::map_err(#call, ::nest_rs_graphql::__private::ErrorReport),
                |__nestrs_report| {
                    #[allow(unused_imports)]
                    use ::nest_rs_graphql::__private::{ErrorReportChain as _, ErrorReportDeliberate as _};
                    __nestrs_report.into_failure()
                },
            )
        };
    }
    if root == RootKind::Subscription {
        let probe = quote_spanned! {answer_span(sig)=>
            ::nest_rs_graphql::__private::answers_a_stream(::nest_rs_core::__private::Answer(&__answer).kind());
        };
        return quote! {{
            use ::nest_rs_core::__private::AnswerFallback as _;
            let __answer = #call;
            #probe
            ::core::result::Result::<_, ::nest_rs_graphql::__private::FieldFailure>::Ok(__answer)
        }};
    }
    quote! {{
        use ::nest_rs_core::__private::AnswerFallback as _;
        let __answer = #call;
        ::core::result::Result::map_err(
            ::nest_rs_core::__private::Answer(&__answer)
                .split::<::nest_rs_graphql::async_graphql::Error>()(__answer),
            ::nest_rs_graphql::__private::FieldFailure::from,
        )
    }}
}

/// The parameters of `sig` the tail resolves, each with its type.
fn tail_args(sig: &Signature) -> Vec<(Ident, Type, TailParam)> {
    sig.inputs
        .iter()
        .filter_map(|arg| {
            let FnArg::Typed(pt) = arg else { return None };
            let syn::Pat::Ident(pi) = &*pt.pat else {
                return None;
            };
            tail_param(&pt.ty).map(|kind| (pi.ident.clone(), (*pt.ty).clone(), kind))
        })
        .collect()
}

/// The `Scoped<T>` types among `tail`, whose providers the access graph checks.
fn scoped_types(tail: &[(Ident, Type, TailParam)]) -> impl Iterator<Item = Type> + '_ {
    tail.iter()
        .filter(|(_, _, kind)| *kind == TailParam::Scoped)
        .map(|(_, ty, _)| ty.clone())
}

/// The tail statements resolving each of `tail`'s parameters.
fn tail_bindings(tail: &[(Ident, Type, TailParam)]) -> Vec<TokenStream2> {
    tail.iter()
        .map(|(ident, ty, kind)| match kind {
            TailParam::Scoped => quote! {
                let #ident: #ty = ::nest_rs_graphql::__private::scoped_parameter()?;
            },
            TailParam::Ambient => quote! {
                let #ident: #ty = ::nest_rs_graphql::__private::ambient_parameter()?;
            },
        })
        .collect()
}

const ROLE_ATTRS: [&str; 5] = [
    "query",
    "mutation",
    "subscription",
    "entity",
    "field_resolver",
];

/// What an `#[entity]` owes beyond what a `#[query]` owes, refused at its own
/// span rather than inside async-graphql's derive:
///
/// 1. no `#[entity(...)]` arguments — the `@key` is read off the method's own;
/// 2. no `#[graphql(...)]` of the method's own;
/// 3. at least one argument, since those arguments *are* the key.
fn entity_refusals(attr: &Attribute, other: &[Attribute], sig: &Signature) -> syn::Result<()> {
    if !matches!(attr.meta, syn::Meta::Path(_)) {
        return Err(syn::Error::new_spanned(
            attr,
            "`#[entity]` takes no arguments — the `@key` is inferred from this method's own \
             arguments, so an entity resolved by `id` is one taking `id`. Add or rename a \
             parameter to change the key",
        ));
    }
    // async-graphql's derive reads only the first `graphql` attribute on a method.
    if let Some(attr) = other.iter().find(|a| a.path().is_ident("graphql")) {
        return Err(syn::Error::new_spanned(
            attr,
            "an `#[entity]` takes no `#[graphql(...)]` of its own: async-graphql reads the \
             first one on a method and this decorator has to emit `#[graphql(entity)]` there, \
             so yours would silently take its place and the method would stop being an entity \
             resolver. Rename the method itself, or move what you were configuring to the \
             type's own `#[graphql(...)]`",
        ));
    }
    let ctx = ctx_param_ident(sig);
    let keys = sig.inputs.iter().filter(|arg| match arg {
        FnArg::Receiver(_) => false,
        FnArg::Typed(pt) if tail_param(&pt.ty).is_some() || loader_read_by(&pt.ty).is_some() => {
            false
        }
        FnArg::Typed(pt) => match &*pt.pat {
            syn::Pat::Ident(pi) => Some(&pi.ident) != ctx.as_ref(),
            _ => true,
        },
    });
    if keys.count() == 0 {
        return Err(syn::Error::new_spanned(
            &sig.ident,
            "an `#[entity]` method needs at least one argument — those arguments *are* the \
             `@key` the router matches a reference against, so an entity resolver with none \
             is a type no router can address",
        ));
    }
    Ok(())
}

/// async-graphql's `#[graphql(entity)]` on any role but `#[entity]`: it keys
/// the returned type, so the schema serves `_service` and `_entities` from a
/// method no entity posture, federation site or boot check reads.
fn refuse_entity_by_hand(role: &Attribute, attrs: &[Attribute]) -> syn::Result<()> {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("graphql")) {
        let Ok(list) = attr.meta.require_list() else {
            continue;
        };
        let metas = list.parse_args_with(
            syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        )?;
        if let Some(entity) = metas.iter().find(|meta| meta.path().is_ident("entity")) {
            let role = key_as_written(role.path());
            return Err(syn::Error::new_spanned(
                entity,
                format!(
                    "`#[graphql(entity)]` beside `#[{role}]` keys its type behind the \
                     decorator's back: async-graphql then serves `_service` and `_entities` \
                     whatever `GraphqlConfig::federation` says, outside the guard pool the \
                     federation fields run and the boot's subgraph check. Write the method as \
                     an `#[entity]`, which declares its posture and is served only by a subgraph"
                ),
            ));
        }
    }
    Ok(())
}

/// `#[operations]` on the impl: split `#[query]`/`#[mutation]` methods into
/// generated `#[Object]` roots and register them.
fn resolver_impl(item: ItemImpl) -> TokenStream {
    match resolver_impl_inner(item) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// The `#[operations]` expansion, unit-testable without the `proc_macro` bridge.
/// The mandatory-posture check is security-load-bearing.
fn resolver_impl_inner(mut item: ItemImpl) -> syn::Result<TokenStream2> {
    let self_ty = item.self_ty.clone();

    let base = impl_self_ident(&self_ty, "#[operations]")?;
    let resolver = HostFns::Edge(resolver_host(&self_ty));

    if !item.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &item.generics,
            "`#[operations] impl` must be on a concrete, `'static` self type — \
             generic and lifetime parameters are not supported (the resolver's \
             `TypeId` is its container key, which requires `'static`)",
        ));
    }

    pair::GRAPHQL.reject_host_layers(&item.attrs)?;
    reject_meta_on_operations(&pair::GRAPHQL, &item.attrs)?;

    let query_obj = format_ident!("__{}Query", base);
    let mutation_obj = format_ident!("__{}Mutation", base);
    let subscription_obj = format_ident!("__{}Subscription", base);

    let mut query_methods: Vec<TokenStream2> = Vec::new();
    let mut mutation_methods: Vec<TokenStream2> = Vec::new();
    let mut subscription_methods: Vec<TokenStream2> = Vec::new();
    let mut entity_claims: Vec<TokenStream2> = Vec::new();
    // One per operation writing an entity beside `bind`: the service's own.
    let mut bound_entities: Vec<TokenStream2> = Vec::new();
    // One per bound operation: the unit of work its subject loads in.
    let mut unit_requirements: Vec<TokenStream2> = Vec::new();
    // Each field's handler and site, and the sites the boot composes.
    let mut sites: Vec<TokenStream2> = Vec::new();
    let mut site_refs: Vec<(Vec<TokenStream2>, TokenStream2)> = Vec::new();
    // async-graphql allows one `#[ComplexObject]` per parent type.
    let mut field_groups: Vec<(Type, Vec<TokenStream2>)> = Vec::new();
    let mut all_guard_paths: Vec<(Vec<TokenStream2>, Path)> = Vec::new();
    let mut all_layer_paths: Vec<(Vec<TokenStream2>, Path)> = Vec::new();
    let mut field_dep_types: Vec<(Vec<TokenStream2>, Type)> = Vec::new();
    // One per field resolver and per `&DataLoader<L>` parameter: what the schema
    // build reads a served field's needs off.
    let mut field_needs: Vec<TokenStream2> = Vec::new();
    let mut scoped_params: Vec<(Vec<TokenStream2>, Type)> = Vec::new();
    // async-graphql does not refuse two methods on one field: its registry keeps
    // the last, its dispatch the first.
    let mut declared = DispatchKeys::new(
        "#[operations]",
        "a schema resolves each field of a type with one method, so the SDL would document \
         one and the dispatch run the other — give one a distinct name",
    );

    // The builds each operation is compiled in, `None` for all of them.
    let mut served: Vec<Option<TokenStream2>> = Vec::new();

    for impl_item in item.items.iter_mut() {
        let ImplItem::Fn(method) = impl_item else {
            continue;
        };

        let written: Vec<String> = method
            .attrs
            .iter()
            .filter(|a| ROLE_ATTRS.iter().any(|name| a.path().is_ident(name)))
            .map(|a| key_as_written(a.path()))
            .collect();
        let why = if written.iter().any(|role| role == "entity")
            && written.iter().any(|role| role != "entity")
        {
            " An entity resolver is a `Query`-root field — the router reaches it through \
              `_entities`, which the `Mutation` and `Subscription` roots do not have."
        } else {
            ""
        };
        let Some(idx) = one_role_per_method("role", &method.attrs, &ROLE_ATTRS, why)? else {
            continue;
        };
        shared_receiver(method, "#[operations]", &base, HostBorrow::Host)?;
        concrete_signature(method, "#[operations]")?;
        let cfgs = cfg_attrs(&method.attrs);
        served.push(cfg_predicate(&method.attrs));

        let verb_attr = method.attrs.remove(idx);
        // A `#[field_resolver]`'s position 1 is the parent; its `&Context` comes second.
        if !verb_attr.path().is_ident("field_resolver") {
            reject_misplaced_ctx(&method.sig)?;
        }
        if let Some(version) = method.attrs.iter().find(|a| a.path().is_ident("version")) {
            return Err(VersionedEdge::Graphql.refuse_version(version));
        }
        let is_entity = verb_attr.path().is_ident("entity");
        if is_entity {
            entity_refusals(&verb_attr, &method.attrs, &method.sig)?;
        } else {
            refuse_entity_by_hand(&verb_attr, &method.attrs)?;
        }

        let Layers {
            guards: method_guards,
            force_guards: force_method_guards,
            interceptors: method_interceptors,
            exception_filters: method_exception_filters,
            meta: metas,
            ..
        } = take_layers(&pair::GRAPHQL, LayerScope::Method, &mut method.attrs)?;
        let (authorize_spec, is_public) =
            take_posture(&mut method.attrs, &method.sig.ident, "operation", gate_of)?;
        all_guard_paths.extend(
            method_guards
                .iter()
                .map(|guard| (cfgs.clone(), guard.clone())),
        );
        all_layer_paths.extend(
            method_guards
                .iter()
                .chain(&method_interceptors)
                .chain(&method_exception_filters)
                .map(|layer| (cfgs.clone(), layer.clone())),
        );
        let is_field = verb_attr.path().is_ident("field_resolver");
        if is_field && !metas.is_empty() {
            return Err(syn::Error::new_spanned(
                &method.sig.ident,
                "a `#[field_resolver]` runs under the root field that produced its parent, and \
                 declares no `#[meta]` of its own — declare it on that root field, or on the \
                 resolver struct",
            ));
        }

        // Unfolded: async-graphql reads a plain `#[cfg]`, never one inside `#[cfg_attr]`.
        let mut deleg_attrs = delegated_attrs(&method.attrs);
        let root = (!is_field).then(|| verb_attr.path());
        let lent = unlent(&returned(&method.sig).value()).is_some();
        let derived = take_derived(&mut deleg_attrs, root, lent)?;
        let mut field = camel_case(&method.sig.ident.unraw().to_string());
        if !is_entity {
            match graphql_name(&method.attrs)? {
                Some(name) => field = name,
                None => name_the_field(&mut deleg_attrs, &field)?,
            }
            let (identity, key) = if is_field {
                let parent = field_parent_label(&method.sig);
                (
                    format!("{parent} {field}"),
                    format!("#[field_resolver] {parent}.{field}"),
                )
            } else {
                let root = key_as_written(verb_attr.path());
                (format!("{root} {field}"), format!("#[{root}] {field}"))
            };
            declared.declare(
                "field",
                &identity,
                &key,
                &method.sig.ident,
                &cfgs,
                &verb_attr,
            )?;
            for DerivedField { ident, field, .. } in &derived {
                let parent = field_parent_label(&method.sig);
                declared.declare(
                    "field",
                    &format!("{parent} {field}"),
                    &format!("#[field_resolver] {parent}.{field}"),
                    ident,
                    &cfgs,
                    &verb_attr,
                )?;
            }
        }
        let mut sig = method.sig.clone();
        // A plain binding name per argument: the wrapper's parameter names are the SDL's.
        normalize_forwarded_args(sig.inputs.iter_mut())?;
        let sig = sig;
        let method_name = method.sig.ident.clone();
        // Off the normalized signature, the one the wrapper resolves them from:
        // `Scoped(x): Scoped<T>` is a `Scoped<T>` whatever its pattern.
        let tail = tail_args(&sig);
        scoped_params.extend(scoped_types(&tail).map(|ty| (cfgs.clone(), ty)));
        let ambient = ambient_type_ids(tail.iter().map(|(_, ty, _)| ty));
        let value = returned(&method.sig).value();
        // An `impl Stream`'s own bound spells its item.
        let item = (verb_attr.path().is_ident("subscription")
            && !matches!(value, Type::ImplTrait(_)))
        .then(|| answered_item(&value));
        let answers: Vec<&Type> = return_type(&method.sig.output)
            .into_iter()
            .chain(derived.iter().map(|field| &field.into))
            .chain(&item)
            .collect();
        sites.push(no_row_answered(
            &method_name,
            &cfgs,
            &answers,
            &quote!(::nest_rs_graphql::GraphqlView),
        ));
        sites.push(no_tail_decoded(&method_name, &cfgs, &method.sig.inputs));

        if is_field {
            if authorize_spec.is_some() || is_public {
                return Err(syn::Error::new_spanned(
                    &method.sig.ident,
                    "a `#[field_resolver]` inherits the operation's access posture — \
                     `#[authorize(...)]`/`#[public]` belong on the root `#[query]`/`#[mutation]`; \
                     for an extra per-field gate bind `#[use_guards(...)]` here",
                ));
            }
            let field_label = format!("{}.{}", type_label(&self_ty), method_name);
            sites.push(handler_const(&HandlerSite {
                unit: quote!(::nest_rs_graphql::unit::FIELD),
                self_ty: &self_ty,
                host_name: &base,
                method: &method_name,
                address: quote!(#field),
                posture: SitePosture::Gated,
                host_meta: HostMeta::Struct(&resolver),
                method_meta: &[],
                cfgs: &cfgs,
            }));
            sites.push(field_site(&FieldSite {
                self_ty: &self_ty,
                method: &method_name,
                cfgs: &cfgs,
                site: ChainSite::Field,
                label: &field_label,
                guards: &method_guards,
                force_guards: &force_method_guards,
                interceptors: &method_interceptors,
                exception_filters: &method_exception_filters,
                gate: None,
                withheld: quote!(false),
                ambient,
            }));
            site_refs.push((cfgs.clone(), site_ref(&self_ty, &method_name)));
            let FieldMethod {
                parent: parent_ty,
                method: deleg,
                injected,
                loaders,
            } = field_method(&self_ty, &resolver, &deleg_attrs, &sig, &derived)?;
            field_dep_types.extend(injected.into_iter().map(|dep| (cfgs.clone(), dep)));
            field_needs.push(field_served(&self_ty, &parent_ty, &field, &cfgs));
            field_needs.extend(
                loaders
                    .iter()
                    .map(|loader| loader_read(&parent_ty, &field, loader, &cfgs)),
            );
            let key = field_parent_key(&parent_ty);
            match field_groups
                .iter_mut()
                .find(|(ty, _)| field_parent_key(ty) == key)
            {
                Some((_, methods)) => methods.push(deleg),
                None => field_groups.push((parent_ty, vec![deleg])),
            }
        } else {
            // Posture is mandatory and fail-secure.
            match (&authorize_spec, is_public) {
                (None, false) if is_entity => {
                    return Err(syn::Error::new_spanned(
                        &method.sig.ident,
                        "an `#[entity]` declares its access posture, and it is the one role where \
                         forgetting is invisible: the router calls `_entities` with a *reference* \
                         — `{__typename, <key fields>}` — for an entity the client never named, so \
                         an ungated one is readable from outside every `#[authorize]` in the \
                         schema. Write `#[authorize(Action, Subject)]` (class gate, and the \
                         reads it opens) or `#[public(Action, Subject)]`, or a bare `#[public]` for an \
                         entity reading nothing a grant guards",
                    ));
                }
                (None, false) => {
                    return Err(syn::Error::new_spanned(&method.sig.ident, POSTURE_REQUIRED));
                }
                _ => {}
            }
            let root_kind = if verb_attr.path().is_ident("query") || is_entity {
                // An entity resolver is a `Query`-root field, moved behind `_entities`.
                RootKind::Query
            } else if verb_attr.path().is_ident("mutation") {
                RootKind::Mutation
            } else {
                RootKind::Subscription
            };
            sites.push(handler_const(&HandlerSite {
                unit: match root_kind {
                    RootKind::Subscription => quote!(::nest_rs_graphql::unit::SUBSCRIPTION),
                    RootKind::Query | RootKind::Mutation => {
                        quote!(::nest_rs_graphql::unit::FIELD)
                    }
                },
                self_ty: &self_ty,
                host_name: &base,
                method: &method_name,
                address: quote!(#field),
                posture: if is_public {
                    SitePosture::Public
                } else {
                    SitePosture::Gated
                },
                host_meta: HostMeta::Struct(&resolver),
                method_meta: &metas,
                cfgs: &cfgs,
            }));
            // async-graphql's subscription derive builds paths out of the return
            // type, and Rust refuses an `impl Trait` inside a path (E0562).
            if root_kind == RootKind::Subscription
                && let Returned::Value(ty) = returned(&sig)
                && nests_impl_trait(&ty)
            {
                return Err(syn::Error::new_spanned(
                    &method.sig.output,
                    "a `#[subscription]` returns `impl Stream<Item = T>`, a stream type, or one \
                     of those inside `Result<…>` / `FieldResult<…>`. This return nests an `impl \
                     Trait` inside another path, and async-graphql's derive builds paths from \
                     the return type, where Rust refuses one (E0562): if it is a `Result` under \
                     another name, spell it `Result<…>`",
                ));
            }
            if is_entity
                && let Some(spec) = authorize_spec.as_ref()
                && let Some(bind) = spec.bind.as_ref()
            {
                return Err(syn::Error::new_spanned(
                    bind,
                    "`bind = Service` cannot arm an `#[entity]`: it answers `NOT_FOUND` for a row \
                     that is absent and `FORBIDDEN` for one the ability withholds, which on a \
                     field the router addresses **by key** is an existence oracle — a caller \
                     learns which keys exist by asking for them. That distinction is right on a \
                     mutation, whose subject the caller already named. Load the row in the body \
                     instead (`CrudService::access`) and answer `None` for both, so a reference \
                     the caller may not resolve is indistinguishable from one that resolves to \
                     nothing",
                ));
            }
            let bind_info = match authorize_spec
                .as_ref()
                .and_then(|s| s.bind.as_ref().map(|b| (s, b)))
            {
                Some((spec, service)) => {
                    let Some(subject_ident) = authorized_param_ident(&sig) else {
                        return Err(syn::Error::new_spanned(&method_name, BIND_NEEDS_AUTHORIZED));
                    };
                    let id_ident = spec.id_arg.clone().unwrap_or_else(|| format_ident!("id"));
                    Some((
                        service.clone(),
                        subject_ident,
                        id_ident,
                        spec.action.clone(),
                    ))
                }
                None => {
                    if let Some(param) = authorized_param(&sig) {
                        return Err(syn::Error::new_spanned(param, AUTHORIZED_NEEDS_BIND));
                    }
                    None
                }
            };
            // The bound service resolves per call, so the boot checks its
            // provider as it checks a `Scoped<T>` parameter's.
            if let Some((service, ..)) = &bind_info {
                scoped_params.push((cfgs.clone(), parse_quote!(::nest_rs_core::Scoped<#service>)));
                unit_requirements.push(unit_of_work_required(&self_ty, &cfgs));
            }
            // Under `bind` with no entity written, the posture reads the `E` of
            // the `Authorized<Action, E>` parameter, asserted the service's once
            // rather than projected off the service at every use.
            let subject_entity: Option<TokenStream2> =
                authorize_spec
                    .as_ref()
                    .and_then(|spec| match (&spec.entity, &spec.bind) {
                        (Some(entity), _) => Some(quote!(#entity)),
                        (None, Some(_)) => {
                            authorized_entity(&sig.inputs).map(|entity| quote!(#entity))
                        }
                        (None, None) => None,
                    });
            if let (
                Some(entity),
                Some(AuthorizeSpec {
                    bind: Some(service),
                    ..
                }),
            ) = (&subject_entity, &authorize_spec)
            {
                bound_entities.push(quote_spanned! {entity.span()=>
                    #(#cfgs)*
                    const _: () = ::nest_rs_seaorm::__private::bound_entity::<#service, #entity>();
                });
            }
            let piped = piped_args(&sig);
            // On the wire, the bound subject becomes its `id` string and each pipe its
            // `T`; a `Scoped<T>`, an `Ambient<T>` or a `&DataLoader<L>` is no argument
            // at all.
            let wrapper_sig = {
                let mut s = sig.clone();
                s.inputs = s
                    .inputs
                    .into_iter()
                    .filter(|input| {
                        !matches!(
                            input,
                            FnArg::Typed(pt)
                                if tail_param(&pt.ty).is_some()
                                    || loader_read_by(&pt.ty).is_some()
                        )
                    })
                    .collect();
                for input in s.inputs.iter_mut() {
                    let FnArg::Typed(pt) = input else { continue };
                    let Some(arg_ident) = (match &*pt.pat {
                        syn::Pat::Ident(pi) => Some(pi.ident.clone()),
                        _ => None,
                    }) else {
                        continue;
                    };
                    if let Some((_, subject_ident, id_ident, _)) = &bind_info
                        && arg_ident == *subject_ident
                    {
                        *input = parse_quote!(#id_ident: ::nest_rs_graphql::async_graphql::ID);
                        continue;
                    }
                    if let Some(pa) = piped.iter().find(|pa| pa.ident == arg_ident) {
                        let ty = &pa.value_ty;
                        *input = parse_quote!(#arg_ident: #ty);
                    }
                }
                s
            };
            let arg_idents = forwarded_arg_idents(&sig)?;
            let call_args: Vec<TokenStream2> = arg_idents
                .iter()
                .map(|ident| match &bind_info {
                    Some((_, subject_ident, _, _)) if ident == subject_ident => {
                        quote!(__subject)
                    }
                    _ => quote!(#ident),
                })
                .collect();
            // By path, never `self.0.method(..)`: method lookup tries the `Arc` first, so
            // a same-named trait method on `Arc<T>` would run instead.
            let call = call_as_result(
                &sig,
                await_if_async(
                    &sig,
                    quote! { <#self_ty>::#method_name(&*self.0, #(#call_args),*) },
                ),
                root_kind,
            );
            let role_label = if is_entity {
                ENTITY_ROLE
            } else {
                root_kind.label()
            };
            let route_label = format!("{role_label} {method_name}");
            let (mut gsig, gctx) = ensure_ctx_param(&wrapper_sig);
            gsig.output = root_output(&sig, root_kind);
            let authz_entity = |spec: &AuthorizeSpec| match &subject_entity {
                Some(entity) => entity.clone(),
                None => {
                    #[expect(
                        clippy::expect_used,
                        reason = "a compile-time invariant of the parse above; a panic in a proc macro is a compile error"
                    )]
                    let service = spec
                        .bind
                        .as_ref()
                        .expect("entity-less authorize requires bind");
                    quote!(<#service as ::nest_rs_seaorm::CrudService>::Entity)
                }
            };
            let gate = authorize_spec.as_ref().map(|spec| {
                let action = &spec.action;
                let entity = authz_entity(spec);
                quote!(::nest_rs_authz::class_gate::<#action, #entity>)
            });
            let withheld = withheld(authorize_spec.is_some());
            let chain_site = if is_entity {
                ChainSite::Entity
            } else {
                ChainSite::Operation
            };
            sites.push(field_site(&FieldSite {
                self_ty: &self_ty,
                method: &method_name,
                cfgs: &cfgs,
                site: chain_site,
                label: &route_label,
                guards: &method_guards,
                force_guards: &force_method_guards,
                interceptors: &method_interceptors,
                exception_filters: &method_exception_filters,
                gate,
                withheld,
                ambient,
            }));
            let site = site_ref(&self_ty, &method_name);
            site_refs.push((cfgs.clone(), site.clone()));
            // After the class gate, so a class-denied caller never reaches the database.
            let bind_prelude = bind_info.as_ref().map(|(service, _, id_ident, action)| {
                quote! {
                    let __subject = ::nest_rs_seaorm::__private::graphql_bind::<#action, #service>(
                        #gctx, &#id_ident,
                    )
                    .await
                    .map_err(::nest_rs_graphql::__private::FieldFailure::from)?;
                }
            });
            // Under a posture naming a subject, an item whose rows refuse leaves the
            // stream — a row, a list's, one inside an `Option` or a `Result` — so a
            // subscriber learns no key of a push it may not read; every item is a
            // push, judged where the socket polls the stream.
            let body = match (root_kind, authorize_spec.is_some()) {
                (RootKind::Subscription, true) => quote! {
                    match #call {
                        ::core::result::Result::Ok(__stream) => ::core::result::Result::Ok(
                            ::nest_rs_graphql::async_graphql::futures_util::StreamExt::filter_map(
                                __stream,
                                |__item| ::core::future::ready({
                                    #[allow(unused_imports)]
                                    use ::nest_rs_authz::__private::PushedItemFallback as _;
                                    ::nest_rs_authz::__private::PushedItem(__item).kept(#site)
                                }),
                            ),
                        ),
                        ::core::result::Result::Err(__err) => ::core::result::Result::Err(__err),
                    }
                },
                _ => call,
            };
            // Captured inside the unit: what its guards attached judged the rows the
            // answer holds, and async-graphql resolves that answer once the unit ended.
            let (wrapper, answer) = match root_kind {
                RootKind::Subscription => (quote!(FieldAnswers), quote!(__answer)),
                RootKind::Query | RootKind::Mutation => (
                    quote!(FieldAnswer),
                    held_answer(&returned(&sig).value(), quote!(__answer)).1,
                ),
            };
            let body = quote! {
                ::core::result::Result::map(#body, |__answer| {
                    ::nest_rs_graphql::__private::#wrapper::new(#answer)
                })
            };
            let pipe_prelude = piped.iter().map(|pa| {
                let ident = &pa.ident;
                let carrier = &pa.carrier;
                quote! {
                    let #ident = <#carrier>::apply(#ident)
                        .map_err(::nest_rs_graphql::__private::FieldFailure::from)?;
                }
            });
            // The wire values, before a pipe runs over one and before a bound
            // subject is read.
            let bound_id = bind_info.as_ref().map(|(_, _, id_ident, _)| id_ident);
            let validate_prelude = validate_args(&wrapper_sig.inputs, bound_id.as_slice());
            let tail_prelude = tail_bindings(&tail);
            let loaders = loader_args(&sig);
            field_needs.extend(
                loaders.iter().map(|(_, loader)| {
                    root_loader_read(&self_ty, &base, &route_label, loader, &cfgs)
                }),
            );
            // Read inside the unit, so what its own guards attached judges the
            // rows its batches build.
            let loader_prelude = loaders.iter().map(|(ident, loader)| {
                quote!(let #ident = ::nest_rs_graphql::__private::seeded_loader::<#loader>(#gctx)?;)
            });
            // Bare on purpose: `graphql` is an inert helper the `#[Object]` derive
            // strips, not a path to resolve.
            let entity_attr = is_entity.then(|| quote!(#[graphql(entity)]));
            // Checked at boot: `add_keys` returns silently for anything not an object
            // or an interface (a `Vec<T>`).
            if is_entity && matches!(sig.output, syn::ReturnType::Type(..)) {
                let claimed = LitStr::new(&method_name.to_string(), method_name.span());
                let value = returned(&sig).value();
                entity_claims.push(quote! {
                    #(#cfgs)*
                    (
                        #claimed,
                        <#value as ::nest_rs_graphql::async_graphql::OutputType>::type_name()
                            .into_owned(),
                    )
                });
            }
            // A subscription's unit is its connection: its opening runs the
            // site, its items run nothing.
            let run = match root_kind {
                RootKind::Subscription => quote!(::nest_rs_graphql::__private::run_nested),
                RootKind::Query | RootKind::Mutation => {
                    quote!(::nest_rs_graphql::__private::run_field)
                }
            };
            let site_kind = chain_site.path();
            // async-graphql's `#[Subscription]` awaits the method it is given.
            gsig.asyncness = Some(syn::token::Async(proc_macro2::Span::call_site()));
            let delegating = quote! {
                #(#deleg_attrs)*
                #entity_attr
                #gsig {
                    #run(#site, #gctx, #site_kind, move || async move {
                        #(#tail_prelude)*
                        #(#validate_prelude)*
                        #(#loader_prelude)*
                        #bind_prelude
                        #(#pipe_prelude)*
                        #body
                    })
                    .await
                }
            };
            match root_kind {
                RootKind::Query => query_methods.push(delegating),
                RootKind::Mutation => mutation_methods.push(delegating),
                RootKind::Subscription => subscription_methods.push(delegating),
            }
        }

        // The developer's method keeps its docs, lint levels and `#[cfg]`s.
        method.attrs.retain(|a| {
            a.path().is_ident("doc") || a.path().is_ident("allow") || a.path().is_ident("expect")
        });
        for condition in &cfgs {
            method.attrs.extend(syn::parse::Parser::parse2(
                Attribute::parse_outer,
                condition.clone(),
            )?);
        }
        for input in method.sig.inputs.iter_mut() {
            if let FnArg::Typed(pt) = input {
                pt.attrs.clear();
            }
        }
    }

    let host = block_host(&self_ty, served);

    let query_block = root_object(
        &query_obj,
        &self_ty,
        &host,
        &query_methods,
        RootKind::Query,
        &entity_claims,
    );
    let mutation_block = root_object(
        &mutation_obj,
        &self_ty,
        &host,
        &mutation_methods,
        RootKind::Mutation,
        &[],
    );
    let subscription_block = root_object(
        &subscription_obj,
        &self_ty,
        &host,
        &subscription_methods,
        RootKind::Subscription,
        &[],
    );
    let field_blocks = field_groups.iter().map(|(parent_ty, methods)| {
        let root = async_graphql_root();
        let root_str = async_graphql_root_str();
        quote! {
            #[#root::ComplexObject(crate = #root_str)]
            impl #parent_ty {
                #(#methods)*
            }
        }
    });

    // Two walks over two token types; appending keeps keys and labels aligned.
    let mut layers = layer_deps(
        all_layer_paths
            .iter()
            .map(|(cfgs, item)| Conditional { cfgs, item }),
    );
    let field_layers = layer_deps(
        field_dep_types
            .iter()
            .map(|(cfgs, item)| Conditional { cfgs, item }),
    );
    layers.keys.extend(field_layers.keys);
    layers.labels.extend(field_layers.labels);
    // A provider a `Scoped<T>` parameter resolves per request is checked like
    // an `#[inject]`ed one.
    let injected_methods = injected_methods_with_layers(
        &host,
        &layers,
        scoped_params
            .iter()
            .map(|(cfgs, item)| Conditional { cfgs, item }),
        field_dep_types
            .iter()
            .map(|(cfgs, item)| Conditional { cfgs, item }),
    );
    let site_pushes = site_refs.iter().map(|(cfgs, site)| {
        quote! {
            #(#cfgs)*
            __nestrs_sites.push(#site);
        }
    });
    let capability_bounds = guard_capability_bounds(
        all_guard_paths
            .iter()
            .map(|(cfgs, item)| Conditional { cfgs, item }),
        quote!(::nest_rs_guards::GuardFor<::nest_rs_graphql::GraphqlView>),
    );

    let crossings = declared.crossings();
    let host_runtime = host_runtime_entry(
        &self_ty,
        &quote!(::nest_rs_graphql::__private::RUNTIME),
        HostMount::Linked,
        &[],
    );

    Ok(quote! {
        #item

        impl #self_ty {
            #(#sites)*

            #[doc(hidden)]
            fn __nestrs_sites() -> ::std::vec::Vec<&'static ::nest_rs_core::__private::Site> {
                #[allow(unused_mut, reason = "a resolver may declare no field")]
                let mut __nestrs_sites = ::std::vec::Vec::new();
                #(#site_pushes)*
                __nestrs_sites
            }
        }

        ::nest_rs_graphql::__private::inventory::submit! {
            ::nest_rs_graphql::__private::GraphqlSiteRegistration {
                resolver: || ::core::any::TypeId::of::<#self_ty>(),
                sites: <#self_ty>::__nestrs_sites,
            }
        }

        #capability_bounds

        #crossings

        #(#bound_entities)*

        #(#unit_requirements)*

        #(#field_needs)*

        #query_block
        #mutation_block
        #subscription_block
        #(#field_blocks)*

        #host_runtime

        impl ::nest_rs_core::Discoverable for #self_ty {
            #injected_methods

            fn register(
                builder: ::nest_rs_core::ContainerBuilder,
            ) -> ::nest_rs_core::ContainerBuilder {
                builder.attach_meta::<#self_ty, ::nest_rs_core::__private::RegisteredHost>(
                    ::nest_rs_core::__private::RegisteredHost,
                )
            }
        }
    })
}

/// Where what every block emits calls its host, over the builds each operation is
/// `served` in: a build compiling none in asks for no resolver, which another edge's
/// struct under such a block is not.
fn block_host(self_ty: &Type, served: Vec<Option<TokenStream2>>) -> HostFns {
    let edge = resolver_host(self_ty);
    let own = quote!(<#self_ty>);
    let Some(gated) = served.into_iter().collect::<Option<Vec<_>>>() else {
        return HostFns::Edge(edge);
    };
    match joined_predicates("any", gated) {
        Some(predicate) => HostFns::EdgeWhere {
            predicate,
            edge,
            own,
        },
        None => HostFns::Own(own),
    }
}

/// A field resolver's `#[ComplexObject]` method, and what it reads.
struct FieldMethod {
    /// The object the field is served on.
    parent: Type,
    method: TokenStream2,
    /// Each provider a `&T` parameter reads off the container.
    injected: Vec<Type>,
    /// Each loader a `&DataLoader<L>` parameter reads off the request.
    loaders: Vec<Type>,
}

/// The need every `#[field_resolver]` declares: `#[ComplexObject]` serves it with
/// its parent, so the schema build refuses it when the app does not reach its
/// resolver.
fn field_served(self_ty: &Type, parent: &Type, field: &str, cfgs: &[TokenStream2]) -> TokenStream2 {
    quote! {
        #(#cfgs)*
        ::nest_rs_graphql::__private::inventory::submit! {
            ::nest_rs_graphql::__private::GraphqlFieldRegistration {
                parent: ::core::any::type_name::<#parent>,
                field: #field,
                resolver: || (
                    ::core::any::TypeId::of::<#self_ty>(),
                    ::core::any::type_name::<#self_ty>(),
                ),
                origin: ::core::module_path!(),
            }
        }
    }
}

/// The need a `&DataLoader<loader>` parameter declares on `parent.field`: the
/// schema build refuses it, as an exposed relation's, when the schema serves
/// the field and the app does not reach the loader's owner.
fn loader_read(parent: &Type, field: &str, loader: &Type, cfgs: &[TokenStream2]) -> TokenStream2 {
    quote! {
        #(#cfgs)*
        ::nest_rs_graphql::__private::inventory::submit! {
            ::nest_rs_graphql::__private::GraphqlRelationRegistration {
                parent: ::core::any::type_name::<#parent>,
                field: #field,
                entity: ::core::any::type_name::<#parent>,
                owner: <#loader as ::nest_rs_graphql::__private::LoaderOwner>::owner,
                origin: ::core::module_path!(),
            }
        }
    }
}

/// The need a root field's `&DataLoader<loader>` parameter declares: the schema
/// build refuses it when the app reaches `self_ty` and not the loader's owner.
fn root_loader_read(
    self_ty: &Type,
    resolver: &Ident,
    field: &str,
    loader: &Type,
    cfgs: &[TokenStream2],
) -> TokenStream2 {
    let resolver = resolver.to_string();
    quote! {
        #(#cfgs)*
        ::nest_rs_graphql::__private::inventory::submit! {
            ::nest_rs_graphql::__private::GraphqlRootLoaderRegistration {
                resolver: || (::core::any::TypeId::of::<#self_ty>(), #resolver),
                field: #field,
                owner: <#loader as ::nest_rs_graphql::__private::LoaderOwner>::owner,
                origin: ::core::module_path!(),
            }
        }
    }
}

/// The `L` of a `&DataLoader<L>` parameter, which reads the request's loader
/// rather than a schema argument.
fn loader_read_by(ty: &Type) -> Option<&Type> {
    let Type::Reference(reference) = ty else {
        return None;
    };
    nth_generic_type(&reference.elem, "DataLoader", 0)
}

/// Each `&DataLoader<L>` parameter of a root field, by its binding name, off
/// the normalized signature.
fn loader_args(sig: &Signature) -> Vec<(Ident, Type)> {
    sig.inputs
        .iter()
        .filter_map(|arg| {
            let FnArg::Typed(pt) = arg else { return None };
            let syn::Pat::Ident(pi) = &*pt.pat else {
                return None;
            };
            loader_read_by(&pt.ty).map(|loader| (pi.ident.clone(), loader.clone()))
        })
        .collect()
}

/// What a field answers in place of a `&'static [_]` whose items name a lifetime, which rustc
/// proves no `Send` future of behind a wrapper (E0477): the list of its items, each still lent.
struct Unlent {
    ty: Type,
    /// Makes it of the value the method answers, a closure.
    by: TokenStream2,
}

/// `ty` with each such slice it holds listed, or `None` where it holds none this reads: a slice
/// itself, one in an `Option` or a `Vec`, or one in such a slice.
fn unlent(ty: &Type) -> Option<Unlent> {
    match ty {
        Type::Reference(lent)
            if lent
                .lifetime
                .as_ref()
                .is_some_and(|of| of.ident == "static") =>
        {
            let Type::Slice(slice) = &*lent.elem else {
                return None;
            };
            let item = &*slice.elem;
            if let Some(Unlent { ty: inner, by }) = copied(item).then(|| unlent(item)).flatten() {
                return Some(Unlent {
                    ty: parse_quote!(::std::vec::Vec<#inner>),
                    by: quote!(|__lent: #ty| ::std::vec::Vec::from_iter(__lent.iter().copied().map(#by))),
                });
            }
            borrows(item.to_token_stream()).then(|| Unlent {
                ty: parse_quote!(::std::vec::Vec<::nest_rs_graphql::__private::LentItem<#item>>),
                by: quote!(|__lent: #ty| ::std::vec::Vec::from_iter(
                    __lent.iter().map(::nest_rs_graphql::__private::LentItem)
                )),
            })
        }
        Type::Path(_) => {
            if let Some(Unlent { ty: inner, by }) =
                nth_generic_type(ty, "Option", 0).and_then(unlent)
            {
                return Some(Unlent {
                    ty: parse_quote!(::core::option::Option<#inner>),
                    by: quote!(|__held: #ty| __held.map(#by)),
                });
            }
            let Unlent { ty: inner, by } = nth_generic_type(ty, "Vec", 0).and_then(unlent)?;
            Some(Unlent {
                ty: parse_quote!(::std::vec::Vec<#inner>),
                by: quote!(|__held: #ty| ::std::vec::Vec::from_iter(__held.into_iter().map(#by))),
            })
        }
        _ => None,
    }
}

/// Whether a type is a reference, or an `Option` of one: what a lent slice hands out by copy.
fn copied(ty: &Type) -> bool {
    matches!(ty, Type::Reference(_)) || nth_generic_type(ty, "Option", 0).is_some_and(copied)
}

/// The type a field answers `ty` as, and `answer`, a value of `ty`, made one.
fn held_answer(ty: &Type, answer: TokenStream2) -> (Type, TokenStream2) {
    match unlent(ty) {
        Some(Unlent { ty, by }) => (ty, quote!((#by)(#answer))),
        None => (ty.clone(), answer),
    }
}

/// Whether a type spells a reference or a lifetime, at any depth.
fn borrows(ty: TokenStream2) -> bool {
    ty.into_iter().any(|token| match token {
        TokenTree::Group(group) => borrows(group.stream()),
        TokenTree::Punct(punct) => matches!(punct.as_char(), '&' | '\''),
        _ => false,
    })
}

/// A field `#[graphql(derived(…))]` serves beside the one it is written on, off that
/// one's answer.
struct DerivedField {
    ident: Ident,
    /// Its GraphQL name.
    field: String,
    into: Type,
    /// What converts the answer; `None` for `Into`.
    with: Option<syn::Path>,
    /// The field's own `#[graphql(…)]`, under this name.
    attrs: Vec<Attribute>,
}

/// What a `derived(…)` naming a field and its type states.
struct Derived {
    ident: Ident,
    into: Type,
    with: Option<syn::Path>,
    /// Whether it is `owned`, as a `SimpleObject`'s may be.
    owned: bool,
}

/// The [`Derived`] of a `derived(…)`, `None` for one async-graphql reads: it serves none
/// lacking a name or a type, and refuses a key it does not know.
fn stated(derived: &syn::Meta) -> Option<Derived> {
    let pairs = derived
        .require_list()
        .ok()?
        .parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
        .ok()?;
    let (mut name, mut into, mut with, mut owned) = (None, None, None, false);
    for pair in &pairs {
        if pair.path().is_ident("owned") {
            owned = true;
            continue;
        }
        let syn::Meta::NameValue(syn::MetaNameValue {
            path,
            value:
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(written),
                    ..
                }),
            ..
        }) = pair
        else {
            return None;
        };
        let held = match path.get_ident()?.to_string().as_str() {
            "name" => &mut name,
            "into" => &mut into,
            "with" => &mut with,
            _ => return None,
        };
        if held.replace(written).is_some() {
            return None;
        }
    }
    Some(Derived {
        ident: name?.parse().ok()?,
        into: into?.parse().ok()?,
        with: with.map(LitStr::parse).transpose().ok()?,
        owned,
    })
}

/// Take each `derived(…)` naming a field off a field's `attrs`. async-graphql would serve one
/// by copying the field's method, under the name that method states and over the answer its
/// wrapper holds, so [`field_method`] writes it.
///
/// One on the operation `root` names, and one `owned`, stay async-graphql's, which hands the
/// copy that wrapper: only a `with` generic over it compiles, so each without one is refused.
/// Over a slice `lent`, [`unlent`], `owned` adds nothing and is read as if it were not there.
fn take_derived(
    attrs: &mut [Attribute],
    root: Option<&syn::Path>,
    lent: bool,
) -> syn::Result<Vec<DerivedField>> {
    let Some(at) = attrs
        .iter()
        .position(|attr| attr.path().is_ident("graphql"))
    else {
        return Ok(Vec::new());
    };
    let Ok(list) = attrs[at].meta.require_list() else {
        return Ok(Vec::new());
    };
    let path = list.path.clone();
    let mut fields = Vec::new();
    let mut kept = Vec::new();
    for meta in list.parse_args_with(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
    )? {
        let is_derived = meta.path().is_ident("derived");
        match is_derived.then(|| stated(&meta)).flatten() {
            Some(Derived {
                ident, with: None, ..
            }) if let Some(root) = root => {
                return Err(syn::Error::new_spanned(
                    &ident,
                    format!(
                        "`derived` serves a second field off a `#[field_resolver]`'s answer, \
                         and a `#[{}]` is an operation with a posture of its own: write \
                         `{ident}` as a method of its own",
                        key_as_written(root),
                    ),
                ));
            }
            Some(Derived {
                owned: true,
                with: None,
                ..
            }) if !lent => {
                return Err(syn::Error::new_spanned(
                    &meta,
                    "`owned` is `#[derive(SimpleObject)]`'s: a field derived off a \
                     `#[field_resolver]` takes its answer already, so drop it",
                ));
            }
            Some(field) if root.is_none() && (lent || !field.owned) => fields.push(field),
            _ => kept.push(meta),
        }
    }
    if fields.is_empty() {
        return Ok(Vec::new());
    }
    let shared = kept
        .iter()
        .filter(|meta| !meta.path().is_ident("name") && !meta.path().is_ident("derived"));
    attrs[at] = parse_quote!(#[#path(#(#shared),*)]);
    let derived = fields
        .into_iter()
        .map(
            |Derived {
                 ident, into, with, ..
             }| {
                let field = camel_case(&ident.unraw().to_string());
                let mut attrs = attrs.to_vec();
                name_the_field(&mut attrs, &field)?;
                Ok(DerivedField {
                    ident,
                    field,
                    into,
                    with,
                    attrs,
                })
            },
        )
        .collect::<syn::Result<_>>()?;
    attrs[at] = parse_quote!(#[#path(#(#kept),*)]);
    Ok(derived)
}

/// Build a field resolver's `#[ComplexObject]` method, the parent as `&self`,
/// run through its site. Owned args become GraphQL field arguments,
/// `&`-reference args are injected, a `&DataLoader<L>` reads the request's
/// loader, a `Scoped<T>` resolves per request and a `Ambient<T>` from what a
/// guard attached. Each `derived` field beside it converts its answer, inside the unit
/// that built it.
fn field_method(
    self_ty: &Type,
    host: &HostFns,
    deleg_attrs: &[Attribute],
    sig: &Signature,
    derived: &[DerivedField],
) -> syn::Result<FieldMethod> {
    let owned_sig = {
        let mut s = sig.clone();
        normalize_forwarded_args(s.inputs.iter_mut())?;
        s
    };
    let sig = &owned_sig;

    let mut inputs = sig.inputs.iter();
    inputs.next();

    let parent = inputs.next().ok_or_else(|| {
        syn::Error::new_spanned(
            sig,
            "#[field_resolver] method needs a parent argument `parent: &ParentType` — the object being resolved",
        )
    })?;
    let FnArg::Typed(parent) = parent else {
        return Err(syn::Error::new_spanned(
            parent,
            "#[field_resolver] parent argument must be typed",
        ));
    };
    let Type::Reference(parent_ref) = &*parent.ty else {
        return Err(syn::Error::new_spanned(
            &parent.ty,
            "#[field_resolver] parent argument must be a reference `&ParentType`",
        ));
    };
    let parent_ty = (*parent_ref.elem).clone();

    let rest: Vec<&FnArg> = inputs.collect();
    let rest_idents = forwarded_idents(rest.iter().copied())?;

    let method_name = &sig.ident;

    let mut gql_args: Vec<&FnArg> = Vec::new();
    let mut gql_idents: Vec<&Ident> = Vec::new();
    let mut call_args: Vec<TokenStream2> = Vec::new();
    let mut dep_bindings: Vec<TokenStream2> = Vec::new();
    let mut tail: Vec<(Ident, Type, TailParam)> = Vec::new();
    let mut injected: Vec<Type> = Vec::new();
    let mut loaders: Vec<Type> = Vec::new();
    for (position, (arg, ident)) in rest.iter().copied().zip(&rest_idents).enumerate() {
        let FnArg::Typed(pt) = arg else { continue };
        // Before the injected-dep arm, which would ask the container for a `Context`.
        if ctx_ident_of(arg).is_some() {
            call_args.push(quote! { __ctx });
            continue;
        }
        if let Some(kind) = tail_param(&pt.ty) {
            tail.push((ident.clone(), (*pt.ty).clone(), kind));
            call_args.push(quote! { #ident });
            continue;
        }
        if let Type::Reference(reference) = &*pt.ty {
            let dep_ty = &*reference.elem;
            // By position: a parameter's own name may lead with `_`, which
            // `__nestrs_dep_` would join into a name the developer's build warns on.
            let dep = mixed_site_ident(&format!("__nestrs_dep_{position}"));
            if let Some(loader) = loader_read_by(&pt.ty) {
                dep_bindings.push(quote! {
                    let #dep = ::nest_rs_graphql::__private::seeded_loader::<#loader>(__ctx)?;
                });
                call_args.push(quote! { #dep });
                loaders.push(loader.clone());
            } else {
                dep_bindings.push(quote! {
                    let #dep = __container
                        .get::<#dep_ty>()
                        .ok_or_else(::nest_rs_graphql::__private::unprovided::<#dep_ty>)?;
                });
                call_args.push(quote! { &#dep });
                injected.push(dep_ty.clone());
            }
        } else {
            call_args.push(quote! { #ident });
            gql_args.push(arg);
            gql_idents.push(ident);
        }
    }

    let generics = &sig.generics;
    let where_clause = &sig.generics.where_clause;
    let value = returned(sig).value();
    let site = site_ref(self_ty, method_name);
    let resolver = host.call("from_container", Some(quote!(__container)));
    let site_kind = ChainSite::Field.path();
    let tail_prelude = tail_bindings(&tail);
    let validate_prelude = validate_args(gql_args.iter().copied(), &[]);
    // By path: method lookup on a value tries a trait method taking `self` first.
    let call = call_as_result(
        sig,
        await_if_async(
            sig,
            quote! {
                <#self_ty>::#method_name(&__resolver, self #(, #call_args)*)
            },
        ),
        RootKind::Query,
    );
    let served = |attrs: &[Attribute], name: &Ident, ty: &Type, answer: TokenStream2| {
        let (held, answer) = held_answer(ty, answer);
        quote! {
            #(#attrs)*
            async fn #name #generics (
                &self,
                __ctx: &::nest_rs_graphql::async_graphql::Context<'_>
                #(, #gql_args)*
            ) -> ::nest_rs_graphql::async_graphql::Result<
                ::nest_rs_graphql::__private::FieldAnswer<#held>,
            > #where_clause {
                {
                    #[allow(unused_imports)]
                    use ::nest_rs_graphql::__private::ParentProbeFallback as _;
                    ::nest_rs_graphql::__private::ParentProbe(self).judged(__ctx, #site)?;
                }
                ::nest_rs_graphql::__private::run_nested(#site, __ctx, #site_kind, move || async move {
                    let __container = __ctx.data_unchecked::<::nest_rs_core::Container>();
                    #(#tail_prelude)*
                    #(#validate_prelude)*
                    #(#dep_bindings)*
                    let __resolver = #resolver;
                    ::core::result::Result::map(#call, |__answer| {
                        ::nest_rs_graphql::__private::FieldAnswer::new(#answer)
                    })
                })
                .await
            }
        }
    };
    let method = served(deleg_attrs, method_name, &value, quote!(__answer));
    let beside = derived.iter().map(|field| {
        let DerivedField {
            ident,
            into,
            with,
            attrs,
            ..
        } = field;
        let converted = match with {
            Some(with) => quote!(#with(__answer)),
            None => quote!(::core::convert::Into::<#into>::into(__answer)),
        };
        served(attrs, ident, into, converted)
    });
    let method = quote!(#method #(#beside)*);
    Ok(FieldMethod {
        parent: parent_ty,
        method,
        injected,
        loaders,
    })
}

fn field_parent_label(sig: &Signature) -> String {
    match sig.inputs.iter().nth(1) {
        Some(FnArg::Typed(typed)) => field_parent_key(match &*typed.ty {
            Type::Reference(reference) => &reference.elem,
            other => other,
        }),
        _ => String::new(),
    }
}

fn graphql_name(attrs: &[Attribute]) -> syn::Result<Option<String>> {
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("graphql")) {
        let Ok(list) = attr.meta.require_list() else {
            continue;
        };
        let metas = list.parse_args_with(
            syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
        )?;
        for meta in metas {
            if let syn::Meta::NameValue(value) = meta
                && value.path.is_ident("name")
                && let syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(name),
                    ..
                }) = &value.value
            {
                return Ok(Some(name.value()));
            }
        }
    }
    Ok(None)
}

/// State `field` as the name async-graphql serves a method under. It joins the
/// developer's `#[graphql(...)]`: async-graphql strips only the first.
fn name_the_field(attrs: &mut Vec<Attribute>, field: &str) -> syn::Result<()> {
    let name = LitStr::new(field, proc_macro2::Span::call_site());
    match attrs
        .iter_mut()
        .find(|attr| attr.path().is_ident("graphql"))
    {
        Some(attr) => {
            let list = attr.meta.require_list()?;
            let path = &list.path;
            let tokens = &list.tokens;
            let comma = (!tokens.is_empty()).then(|| quote!(,));
            *attr = parse_quote!(#[#path(#tokens #comma name = #name)]);
        }
        None => attrs.push(parse_quote!(#[graphql(name = #name)])),
    }
    Ok(())
}

fn async_graphql_root() -> TokenStream2 {
    quote!(::nest_rs_graphql::async_graphql)
}

/// The same root as the string a `crate = ` argument takes, built from the
/// tokens: a stale string would parse and fall back to the call site's prelude.
fn async_graphql_root_str() -> String {
    async_graphql_root()
        .into_iter()
        .map(|t| t.to_string())
        .collect()
}

/// Which async-graphql root a set of operations becomes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RootKind {
    Query,
    Mutation,
    Subscription,
}

impl RootKind {
    fn variant(self) -> TokenStream2 {
        match self {
            Self::Query => quote!(Query),
            Self::Mutation => quote!(Mutation),
            Self::Subscription => quote!(Subscription),
        }
    }

    fn derive(self) -> Ident {
        match self {
            Self::Query | Self::Mutation => format_ident!("Object"),
            Self::Subscription => format_ident!("Subscription"),
        }
    }

    fn fake_type(self) -> Ident {
        match self {
            Self::Query | Self::Mutation => format_ident!("create_fake_output_type"),
            Self::Subscription => format_ident!("create_fake_subscription_type"),
        }
    }

    fn member(self) -> TokenStream2 {
        match self {
            Self::Query | Self::Mutation => quote!(Object),
            Self::Subscription => quote!(Subscription),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Mutation => "mutation",
            Self::Subscription => "subscription",
        }
    }
}

const ENTITY_ROLE: &str = "entity";

fn root_object(
    obj: &Ident,
    self_ty: &Type,
    host: &HostFns,
    methods: &[TokenStream2],
    kind: RootKind,
    entity_claims: &[TokenStream2],
) -> TokenStream2 {
    if methods.is_empty() {
        return quote!();
    }
    let resolver_name = impl_self_ident(self_ty, "#[operations]")
        .map(|i| i.to_string())
        .unwrap_or_else(|_| "resolver".to_string());
    let resolver_name = LitStr::new(&resolver_name, proc_macro2::Span::call_site());
    let root = async_graphql_root();
    let root_str = async_graphql_root_str();
    let derive = kind.derive();
    let variant = kind.variant();
    let fake_type = kind.fake_type();
    let member = kind.member();
    let resolver = host.call("from_container", Some(quote!(__c)));
    quote! {
        #[allow(non_camel_case_types)]
        pub struct #obj(::std::sync::Arc<#self_ty>);

        // Without `crate = `, the derive falls back to the call site's bare `::async_graphql`.
        #[#root::#derive(crate = #root_str)]
        impl #obj {
            #(#methods)*
        }

        ::nest_rs_graphql::__private::inventory::submit! {
            ::nest_rs_graphql::__private::GraphqlResolverRegistration {
                kind: ::nest_rs_graphql::__private::GraphqlResolverKind::#variant,
                resolver_name: #resolver_name,
                resolver_type_id: || ::core::any::TypeId::of::<#self_ty>(),
                entities: || ::std::vec![#(#entity_claims),*],
                type_info: |__r| __r.#fake_type::<#obj>(),
                build: |__c| ::nest_rs_graphql::__private::GraphqlRootMember::#member(
                    ::std::boxed::Box::new(
                        #obj(::std::sync::Arc::new(#resolver))
                    ),
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn query_without_posture_fails_to_expand() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[query]
                async fn things(&self) -> ::std::vec::Vec<Thing> {
                    ::std::vec::Vec::new()
                }
            }
        };
        let err = resolver_impl_inner(item)
            .expect_err("a query with neither #[authorize] nor #[public] must fail to expand");
        let msg = err.to_string();
        assert!(
            msg.contains("posture"),
            "diagnostic names the posture rule: {msg}"
        );
        assert!(
            msg.contains("#[authorize"),
            "diagnostic points at #[authorize]: {msg}"
        );
        assert!(
            msg.contains("#[public]"),
            "diagnostic points at #[public]: {msg}"
        );
    }

    #[test]
    fn mutation_without_posture_fails_to_expand() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[mutation]
                async fn make_thing(&self) -> ::nest_rs_graphql::async_graphql::Result<Thing> {
                    ::core::result::Result::Ok(Thing)
                }
            }
        };
        let err = resolver_impl_inner(item)
            .expect_err("a mutation with no declared posture must fail to expand");
        assert!(err.to_string().contains("posture"), "{}", err);
    }

    #[test]
    fn public_query_expands() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[query]
                #[public]
                async fn ping(&self) -> i32 {
                    0
                }
            }
        };
        resolver_impl_inner(item).expect("a #[public] query expands");
    }

    /// It compiles on any host, and a patch refuses nothing that compiled
    /// (`decisions/semver-7x.md`).
    #[test]
    fn a_block_declaring_no_operation_asks_its_struct_nothing() {
        let empty = resolver_impl_inner(parse_quote! { impl DemoController {} })
            .expect("a block declaring no operation expands")
            .to_string();
        assert!(!empty.contains("ResolverHost"), "{empty}");

        let compiled_out = resolver_impl_inner(parse_quote! {
            impl DemoController {
                #[cfg(any())]
                #[query]
                #[public]
                async fn ping(&self) -> i32 {
                    0
                }
            }
        })
        .expect("a #[public] query expands")
        .to_string();
        for item in ["injected", "from_container"] {
            let inherent = format!("< DemoController > :: __nestrs_{item} (");
            assert!(
                compiled_out.contains(&inherent),
                "{item}, outside every method: {compiled_out}"
            );
        }

        let declaring = resolver_impl_inner(parse_quote! {
            impl DemoController {
                #[query]
                #[public]
                async fn ping(&self) -> i32 {
                    0
                }
            }
        })
        .expect("a #[public] query expands")
        .to_string();
        assert!(
            declaring.contains(
                "< DemoController as :: nest_rs_graphql :: __private :: ResolverHost > :: \
                 guard_specs"
            ),
            "an operation asks the struct: {declaring}"
        );
    }

    #[test]
    fn authorized_query_expands() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[query]
                #[authorize(::nest_rs_authz::Read, Thing)]
                async fn thing(&self) -> ::nest_rs_graphql::async_graphql::Result<Thing> {
                    ::core::result::Result::Ok(Thing)
                }
            }
        };
        resolver_impl_inner(item).expect("an #[authorize(...)] query expands");
    }

    #[test]
    fn authorize_and_public_together_fail_to_expand() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[query]
                #[authorize(::nest_rs_authz::Read, Thing)]
                #[public]
                async fn thing(&self) -> ::nest_rs_graphql::async_graphql::Result<Thing> {
                    ::core::result::Result::Ok(Thing)
                }
            }
        };
        let err = resolver_impl_inner(item)
            .expect_err("#[authorize] and #[public] together must fail to expand");
        assert!(err.to_string().contains("contradict"), "{}", err);
    }

    #[test]
    fn a_bare_return_operation_runs_its_site_through_a_result_wrapper() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[query]
                #[public]
                async fn count(&self) -> i32 { 0 }

                #[query]
                #[authorize(::nest_rs_authz::Read, Thing)]
                async fn thing(&self) -> Thing { Thing }

                #[subscription]
                #[public]
                async fn ticks(&self) -> impl Stream<Item = i32> { stream() }

                #[field_resolver]
                async fn label(&self, parent: &Thing) -> String { String::new() }
            }
        };
        let expanded = resolver_impl_inner(item)
            .expect("a bare-return operation expands under either posture")
            .to_string();
        assert_eq!(
            expanded.matches("declare_site").count(),
            4,
            "one site per field: {expanded}",
        );
        assert_eq!(
            expanded.matches("__private :: run_field").count(),
            2,
            "a root field runs as a unit: {expanded}",
        );
        assert_eq!(
            expanded.matches("__private :: run_nested").count(),
            2,
            "a subscription's opening and a field resolver run inside theirs: {expanded}",
        );
        for wrapped in [
            "async_graphql :: Result < :: nest_rs_graphql :: __private :: FieldAnswer < i32 > , >",
            "async_graphql :: Result < :: nest_rs_graphql :: __private :: FieldAnswer < Thing > , >",
            "async_graphql :: Result < impl :: nest_rs_graphql :: async_graphql :: futures_util :: \
             Stream < Item = :: nest_rs_graphql :: __private :: FieldAnswer < i32 > , > , >",
            "async_graphql :: Result < :: nest_rs_graphql :: __private :: FieldAnswer < String > , >",
        ] {
            assert!(
                expanded.contains(wrapped),
                "missing `{wrapped}`: {expanded}"
            );
        }
        assert!(
            expanded.contains("GraphqlSite :: Field"),
            "a field resolver names its own site: {expanded}",
        );
        assert!(
            !expanded.contains(". expect ("),
            "no request-path panic in a wrapper: {expanded}",
        );
    }

    #[test]
    fn a_derived_field_is_taken_where_it_names_one_and_left_to_async_graphql_otherwise() {
        let left = [
            quote!(derived(name = "total")),
            quote!(derived(into = "i64")),
            quote!(derived(
                name = "total",
                into = "i64",
                owned,
                with = "sum_of"
            )),
            quote!(derived(name = "total", name = "sum", into = "i64")),
            quote!(derived(name = "total", into = "i64", whit = "sum_of")),
        ];
        let mut attrs: Vec<Attribute> = vec![parse_quote! {
            #[graphql(
                name = "count",
                #(#left,)*
                derived(name = "grand_total", into = "i64", with = "sum_of"),
                deprecation = "gone"
            )]
        }];

        let taken = take_derived(&mut attrs, None, false).expect("each reads as a key");

        let [
            DerivedField {
                field,
                attrs: beside,
                ..
            },
        ] = &taken[..]
        else {
            panic!("the one naming a field and its type");
        };
        assert_eq!(field, "grandTotal");
        let expected: Attribute =
            parse_quote!(#[graphql(deprecation = "gone", name = "grandTotal")]);
        assert_eq!(beside[..], [expected]);
        let kept: Attribute =
            parse_quote!(#[graphql(name = "count", #(#left,)* deprecation = "gone")]);
        assert_eq!(attrs, [kept]);
    }

    /// Each refused here failed to compile already, on a type of the expansion; what compiles,
    /// a `with` generic over the answer it converts, is left as it was.
    #[test]
    fn a_derived_that_never_compiles_is_refused_in_a_sentence() {
        let refused = |item| {
            resolver_impl_inner(item)
                .map(|_| ())
                .map_err(|refused| refused.to_string())
        };
        for (kind, answer) in [
            (quote!(#[query]), quote!(i32)),
            (quote!(#[mutation]), quote!(i32)),
            (quote!(#[subscription]), quote!(BoxStream<'static, i32>)),
        ] {
            let derived = |derived: TokenStream2| -> ItemImpl {
                parse_quote! {
                    impl DemoResolver {
                        #kind
                        #[public]
                        #[graphql(#derived)]
                        async fn count(&self, id: i32) -> #answer { todo!() }
                    }
                }
            };
            let kind = kind.to_string().replace(' ', "");
            let sentence = format!(
                "`derived` serves a second field off a `#[field_resolver]`'s answer, and a \
                 `{kind}` is an operation with a posture of its own: write `total` as a method \
                 of its own"
            );

            for written in [
                quote!(derived(name = "total", into = "i64")),
                quote!(derived(name = "total", into = "i64", owned)),
            ] {
                assert_eq!(refused(derived(written)), Err(sentence.clone()));
            }
            assert_eq!(
                refused(derived(quote!(derived(
                    name = "total",
                    into = "i64",
                    with = "sum_of"
                )))),
                Ok(())
            );
        }

        let field = |derived: TokenStream2| -> ItemImpl {
            parse_quote! {
                impl DemoResolver {
                    #[field_resolver]
                    #[graphql(#derived)]
                    async fn count(&self, parent: &Thing) -> i32 { 0 }
                }
            }
        };
        let owned = refused(field(quote!(derived(name = "total", into = "i64", owned))));
        assert_eq!(
            owned,
            Err(
                "`owned` is `#[derive(SimpleObject)]`'s: a field derived off a \
                 `#[field_resolver]` takes its answer already, so drop it"
                    .into()
            )
        );
        let converted = quote!(derived(
            name = "total",
            into = "i64",
            owned,
            with = "sum_of"
        ));
        assert_eq!(refused(field(converted)), Ok(()));
    }

    #[test]
    fn a_derived_field_named_as_another_is_refused_as_a_field_written_twice() {
        let item: ItemImpl = parse_quote! {
            impl DemoResolver {
                #[field_resolver]
                #[graphql(derived(name = "total", into = "i64"))]
                async fn count(&self, parent: &Thing) -> i32 { 0 }

                #[field_resolver]
                async fn total(&self, parent: &Thing) -> i32 { 0 }
            }
        };

        let refused = resolver_impl_inner(item)
            .map(|_| ())
            .expect_err("one field")
            .to_string();

        assert!(refused.contains("Thing.total"), "{refused}");
    }

    /// The item a subscription's answer wraps is the one async-graphql registers,
    /// and a stream a type names is wrapped whole: its item is read in no signature.
    #[test]
    fn a_streams_item_is_read_as_async_graphql_reads_it() {
        for (stream, item) in [
            (parse_quote!(impl Stream<Item = i32>), "i32"),
            (parse_quote!(impl Send + Stream<Item = Row>), "Row"),
            (
                parse_quote!(impl RowStream),
                "< dyn RowStream as :: nest_rs_graphql :: async_graphql :: futures_util :: \
                 Stream > :: Item",
            ),
        ] {
            let stream: TypeImplTrait = stream;
            let read = stream_item(&stream);
            assert_eq!(quote!(#read).to_string(), item);
        }
        let sig: Signature =
            parse_quote!(async fn ticks(&self) -> Fallible<BoxStream<'static, i32>>);
        let output = root_output(&sig, RootKind::Subscription);
        let output = quote!(#output).to_string();
        assert!(
            output.contains(
                "Result < :: nest_rs_graphql :: __private :: FieldAnswers < Fallible < \
                 BoxStream < 'static , i32 > > > , >"
            ),
            "{output}"
        );
    }
}
