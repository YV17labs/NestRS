//! `#[injectable]`-style construction: build a struct's hidden
//! `__nestrs_from_container` constructor from its `#[inject]` fields, plus the
//! `Discoverable` method bodies every decorator emits.

use std::collections::HashSet;

use proc_macro2::{Group, Spacing, Span, TokenStream as TokenStream2, TokenTree};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::{
    Attribute, Fields, FnArg, GenericParam, Generics, Ident, ItemStruct, Pat, Signature, Type,
};

use crate::attrs::{Conditional, cfg_attrs};
use crate::ty::{arc_inner, nth_generic_type, type_label, type_span};
use crate::ungrouped::ungrouped_type;

/// The constructor expression plus, per `#[inject]` dependency, its `TypeId`
/// expression and a human-readable label, each under its field's `#[cfg]`s.
pub struct InjectableBody {
    /// The struct-literal constructor expression that builds `Self` from the
    /// resolved `#[inject]` fields.
    pub ctor: TokenStream2,
    /// `TypeId` expression for each required `#[inject]` dependency.
    pub dep_keys: Vec<TokenStream2>,
    /// Human-readable label for each entry in `dep_keys`, in the same order.
    pub dep_names: Vec<TokenStream2>,
    /// `TypeId` of each `#[inject] Option<Arc<…>>`. Kept apart from `dep_keys`
    /// — an optional gates the register fixpoint only while a provider of the
    /// same module would supply it, and the access graph lets one no reached
    /// module provides be absent.
    pub opt_keys: Vec<TokenStream2>,
    /// Human-readable label for each entry in `opt_keys`, in the same order.
    pub opt_names: Vec<TokenStream2>,
    /// Per `#[inject]` field, required or optional, the remedy its type
    /// carries beside its key, asked of `RemedyProbe` — an
    /// `Option<nest_rs_core::InjectedRemedy>` expression.
    pub remedies: Vec<FieldRemedy>,
}

/// The remedy one `#[inject]` field asks for, under the field's `#[cfg]`s.
pub struct FieldRemedy {
    cfgs: Vec<TokenStream2>,
    ask: TokenStream2,
}

/// Strip `#[inject]` attributes from `item`'s fields and build its
/// `__nestrs_from_container` constructor. `Arc<dyn Trait>` resolves via `get_dyn`,
/// `Arc<Concrete>` via `get`. `Option<Arc<…>>` is an optional dependency,
/// reported apart from `dependencies`/`injected`. An `#[inject]` field
/// that is neither errors. Any other field is the host's own state and holds its
/// `Default`: one the container provides is refused, an `Arc<…>` by its spelling
/// and any other type by asking the compiler (`FieldProbe`), beside the
/// constructor, so the struct stays defined. A struct with no field — unit or
/// braced — is built as written, with no `Default`.
pub fn build_injectable_body(item: &mut ItemStruct) -> syn::Result<InjectableBody> {
    match &mut item.fields {
        Fields::Unit => Ok(InjectableBody {
            ctor: quote! { Self },
            dep_keys: Vec::new(),
            dep_names: Vec::new(),
            opt_keys: Vec::new(),
            opt_names: Vec::new(),
            remedies: Vec::new(),
        }),
        Fields::Named(fields) => {
            let mut has_inject = false;
            let mut field_inits = Vec::new();
            let mut dep_keys = Vec::new();
            let mut dep_names = Vec::new();
            let mut opt_keys = Vec::new();
            let mut opt_names = Vec::new();
            let mut remedies = Vec::new();
            let mut own_fields = Vec::new();
            let params = parameters(&item.generics);

            for field in fields.named.iter_mut() {
                #[expect(
                    clippy::expect_used,
                    reason = "a compile-time invariant of the parse above; a panic in a proc macro is a compile error"
                )]
                let field_name = field.ident.clone().expect("named field has an ident");
                let Some(inject_attr) = crate::take_single_attr(&mut field.attrs, "inject")? else {
                    let own = OwnField::read(&field_name, &field.ty, &field.attrs, &params);
                    let default = quote_spanned!(own.at=> ::core::default::Default::default());
                    let filled = own.filled(&default);
                    let cfgs = &own.cfgs;
                    field_inits.push(quote! { #(#cfgs)* #field_name: #filled });
                    own_fields.push(own);
                    continue;
                };
                has_inject = true;
                if !matches!(inject_attr.meta, syn::Meta::Path(_)) {
                    INJECT.parse_attr(&inject_attr, |_| Ok(()))?;
                }

                let field_ty = &field.ty;
                let cfgs = cfg_attrs(&field.attrs);

                // Optional `#[inject] Option<Arc<…>>`: lenient resolution,
                // out of `dependencies`/`injected` so a provider no reached
                // module supplies neither stalls the register fixpoint nor
                // fails the access check.
                if let Some(opt_inner) = nth_generic_type(field_ty, "Option", 0) {
                    let Some(arc_inner_ty) = arc_inner(opt_inner) else {
                        return Err(syn::Error::new_spanned(
                            field_ty,
                            "#[inject] `Option<…>` must wrap an `Arc<T>` or `Arc<dyn Trait>` \
                             (the optional-dependency form)",
                        ));
                    };
                    let label = type_label(arc_inner_ty);
                    opt_names.push(quote! { #(#cfgs)* #label });
                    let key = if matches!(arc_inner_ty, syn::Type::TraitObject(_)) {
                        field_inits.push(quote! {
                            #(#cfgs)* #field_name: container.get_dyn::<#arc_inner_ty>()
                        });
                        // `provide_dyn` keys by `Arc<dyn Trait>` = `opt_inner`.
                        quote! { ::core::any::TypeId::of::<#opt_inner>() }
                    } else {
                        field_inits.push(quote! { #(#cfgs)* #field_name: container.get() });
                        quote! { ::core::any::TypeId::of::<#arc_inner_ty>() }
                    };
                    let ask = carried_remedy(arc_inner_ty, &key);
                    opt_keys.push(quote! { #(#cfgs)* #key });
                    remedies.push(FieldRemedy { cfgs, ask });
                    continue;
                }

                let Some(inner_ty) = arc_inner(field_ty) else {
                    return Err(syn::Error::new_spanned(
                        field_ty,
                        "#[inject] requires an `Arc<T>` or `Arc<dyn Trait>` field — a \
                         dependency is resolved from the container as a shared `Arc`",
                    ));
                };
                let msg = format!(
                    "{}.{}: no provider registered for this dependency",
                    item.ident, field_name
                );
                let label = type_label(inner_ty);
                dep_names.push(quote! { #(#cfgs)* #label });

                let key = if matches!(inner_ty, syn::Type::TraitObject(_)) {
                    field_inits.push(quote! {
                        #(#cfgs)* #field_name: container.get_dyn::<#inner_ty>().expect(#msg)
                    });
                    // `provide_dyn` keys by `Arc<dyn Trait>` = `field_ty`.
                    quote! { ::core::any::TypeId::of::<#field_ty>() }
                } else {
                    field_inits.push(quote! {
                        #(#cfgs)* #field_name: container.get().expect(#msg)
                    });
                    // `get()` keys by the type inside `Arc<…>`.
                    quote! { ::core::any::TypeId::of::<#inner_ty>() }
                };
                let ask = carried_remedy(inner_ty, &key);
                dep_keys.push(quote! { #(#cfgs)* #key });
                remedies.push(FieldRemedy { cfgs, ask });
            }

            // A struct with no field is built as written, never asked for a
            // `Default` it has nothing to default.
            let built = if has_inject || fields.named.is_empty() {
                quote! { Self { #(#field_inits),* } }
            } else {
                // One refused field leaves no `Default` to ask of the host; one under
                // a `#[cfg]`, which no expression takes, is refused beside it alone.
                own_fields
                    .iter()
                    .filter(|own| own.cfgs.is_empty())
                    .fold(quote!(::core::default::Default::default()), |built, own| {
                        own.filled(&built)
                    })
            };
            let refusals = own_fields.iter().map(|own| &own.refusal);
            let ctor = quote!({
                #[allow(unused_imports, reason = "read where a field's type is its host's own")]
                use ::nest_rs_core::__private::OwnField as _;
                #(#refusals)*
                #built
            });
            Ok(InjectableBody {
                ctor,
                dep_keys,
                dep_names,
                opt_keys,
                opt_names,
                remedies,
            })
        }
        Fields::Unnamed(_) => Err(syn::Error::new_spanned(
            &item.fields,
            "#[injectable] does not support tuple structs",
        )),
    }
}

/// A field no `#[inject]` stands on.
struct OwnField {
    /// Where a sentence about the field points: its type.
    at: Span,
    cfgs: Vec<TokenStream2>,
    /// The `FieldProbe` of its type; `None` for an `Arc<…>`, refused by its
    /// spelling.
    probe: Option<TokenStream2>,
    /// The statement refusing the field where the container provides its type.
    refusal: TokenStream2,
}

impl OwnField {
    fn read(name: &Ident, ty: &Type, attrs: &[Attribute], params: &HashSet<String>) -> Self {
        let at = Span::call_site().located_at(type_span(ty));
        let cfgs = cfg_attrs(attrs);
        let bare = ungrouped_type(ty);
        let held = nth_generic_type(bare, "Option", 0).map_or(bare, ungrouped_type);
        if let Some(shared) = arc_inner(held) {
            let refused =
                syn::Error::new_spanned(ty, held_by_default(name, shared)).to_compile_error();
            return Self {
                at,
                refusal: quote!(#(#cfgs)* #refused;),
                cfgs,
                probe: None,
            };
        }
        let sentence = held_by_default(name, held);
        let probe = quote_spanned!(at=> ::nest_rs_core::__private::FieldProbe::<#ty>);
        let refused = quote_spanned! {at=>
            ::core::assert!(!<#probe>::__NESTRS_PROVIDED, "{}", #sentence)
        };
        // An item names no parameter of its host: such a field is asked once the
        // host is built with a type for each.
        let refusal = if names_a_parameter(ty.to_token_stream(), params) {
            quote_spanned!(at=> #(#cfgs)* let () = const { #refused };)
        } else {
            quote_spanned!(at=> #(#cfgs)* const _: () = #refused;)
        };
        Self {
            at,
            cfgs,
            probe: Some(probe),
            refusal,
        }
    }

    /// `seat`, evaluated as the value wanted where the field is its host's own and
    /// as `()` where it is refused, which has a `Default` whatever is wanted.
    fn filled(&self, seat: &TokenStream2) -> TokenStream2 {
        let at = self.at;
        match &self.probe {
            Some(probe) => quote_spanned! {at=>
                #probe(::core::marker::PhantomData).__nestrs_filled(#seat)
            },
            None => quote_spanned!(at=> ::core::unreachable!()),
        }
    }
}

/// The one refusal of a field left to a `Default` the container provides, with
/// the line to write for the `held` type: never the `Option` one, which holds
/// `None` for good where the type's name hides an `Arc` or an edge's host.
fn held_by_default(name: &Ident, held: &Type) -> String {
    let held = held
        .to_token_stream()
        .to_string()
        .replace(" :: ", "::")
        .replace(" < ", "<")
        .replace(" >", ">")
        .replace(" ,", ",");
    format!(
        "`{name}` would silently hold a `Default` (an empty config, a guard with an empty list), \
         never what the container provides — write `#[inject]` over `{name}: Arc<{held}>`; what \
         the struct makes itself, wrap it in a struct of your own"
    )
}

/// The remedy the dependency `ty`, held under `key`, carries — asked of
/// `RemedyProbe` at the autoref depth its unit tests pin, so a type carrying
/// none answers `None`.
fn carried_remedy(ty: &impl ToTokens, key: &TokenStream2) -> TokenStream2 {
    quote! {
        (&&::nest_rs_core::__private::RemedyProbe::<#ty>::new())
            .carried_remedy()
            .map(|__remedy| (#key, __remedy))
    }
}

/// `#[inject]` takes no argument: a dependency is found by its type alone.
const INJECT: crate::Grammar = crate::Grammar::new("inject", &[]).elsewhere(removed_key);

/// 6.x's `key`, answered with what replaced it rather than as unknown.
fn removed_key(key: &str) -> Option<String> {
    (key == "key").then(|| {
        "#[inject] takes no `key`: string-keyed injection was removed in 7.0, since two \
         instances of one type are two types — inject the instance's type \
         (`Arc<RedisConnection<Cache>>`), or wrap your own value in a newtype"
            .to_owned()
    })
}

/// `impl Injects<S> for Host` per `#[inject] Arc<S>` field of `item`, compiled
/// out with the field: what `#[crud(service = S)]` reaches the field through,
/// whatever path its block names the host by. Keyed by the service's type, so
/// the impl is no more visible than it and a public host may inject a
/// crate-private service. A field whose type names one of the host's type
/// parameters gets none, since two such impls could overlap; a type injected
/// twice is refused at the second field, as the container holds one. Read
/// before [`build_injectable_body`] strips the attribute; `decorator` names the
/// struct half in the refusal.
pub fn injects_impls(item: &ItemStruct, decorator: &str) -> syn::Result<TokenStream2> {
    let Fields::Named(fields) = &item.fields else {
        return Ok(TokenStream2::new());
    };
    let name = &item.ident;
    let params: HashSet<String> = item
        .generics
        .type_params()
        .map(|param| param.ident.to_string())
        .collect();
    let (impl_generics, ty_generics, where_clause) = item.generics.split_for_impl();
    let mut seen: Vec<(String, &Ident)> = Vec::new();
    let mut impls = TokenStream2::new();
    for field in &fields.named {
        if !field
            .attrs
            .iter()
            .any(|attr| attr.path().is_ident("inject"))
        {
            continue;
        }
        let (Some(ident), Some(service)) = (&field.ident, arc_inner(&field.ty)) else {
            continue;
        };
        if names_a_parameter(service.to_token_stream(), &params) {
            continue;
        }
        let cfgs = crate::attrs::cfg_attrs(&field.attrs);
        let key = format!("{} {}", quote!(#(#cfgs)*), service.to_token_stream());
        if let Some((_, first)) = seen.iter().find(|(seen, _)| *seen == key) {
            return Err(syn::Error::new_spanned(
                &field.ty,
                format!(
                    "{} `{ident}` injects `{}`, which `{first}` already injects — the \
                     container holds one: inject it once",
                    crate::args::site(decorator, None),
                    type_label(service),
                ),
            ));
        }
        seen.push((key, ident));
        impls.extend(quote! {
            #(#cfgs)*
            impl #impl_generics ::nest_rs_core::__private::Injects<#service> for #name #ty_generics
                #where_clause
            {
                fn injected(&self) -> &::std::sync::Arc<#service> {
                    &self.#ident
                }
            }
        });
    }
    Ok(impls)
}

/// What only an item of the host itself may name: each generic parameter, and
/// `Self`.
fn parameters(generics: &Generics) -> HashSet<String> {
    let named = generics.params.iter().map(|param| match param {
        GenericParam::Type(param) => param.ident.to_string(),
        GenericParam::Const(param) => param.ident.to_string(),
        GenericParam::Lifetime(param) => param.lifetime.ident.to_string(),
    });
    named.chain(["Self".to_owned()]).collect()
}

/// Whether `tokens` name one of `params`, at any depth.
pub(crate) fn names_a_parameter(tokens: TokenStream2, params: &HashSet<String>) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => params.contains(&ident.to_string()),
        TokenTree::Group(group) => names_a_parameter(group.stream(), params),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

/// The hidden `__nestrs_from_container` constructor emitted by every decorator
/// macro: the macro ABI its own expansions call, never an API of the type.
pub fn from_container_method(ctor: &TokenStream2) -> TokenStream2 {
    let allowed = fields_lints_allowed();
    quote! {
        #allowed
        #[doc(hidden)]
        pub fn __nestrs_from_container(container: &::nest_rs_core::Container) -> Self {
            let _ = container;
            #ctor
        }
    }
}

/// The hidden `__nestrs_from_scope` constructor emitted by
/// `#[injectable(scope = request)]` and `(scope = transient)`:
/// [`from_container_method`] over a `&RequestScope`, still bound as
/// `container` so the shared `ctor` tokens compile unchanged.
pub fn from_scope_method(ctor: &TokenStream2) -> TokenStream2 {
    let allowed = fields_lints_allowed();
    quote! {
        #allowed
        #[doc(hidden)]
        pub fn __nestrs_from_scope(container: &::nest_rs_core::RequestScope) -> Self {
            let _ = container;
            #ctor
        }
    }
}

/// A constructor names each un-injected field's type again and calls std's
/// macros: what an app's lints say of either, they say at the field.
fn fields_lints_allowed() -> TokenStream2 {
    quote! {
        #[allow(
            deprecated,
            clippy::disallowed_types,
            clippy::disallowed_macros,
            reason = "said where the field is declared"
        )]
    }
}

/// Binding identifiers of a method's value arguments (receiver skipped) for
/// forwarding a call by name. A destructuring pattern forwards under the
/// identifier it binds — see [`forwarded_idents`].
pub fn forwarded_arg_idents(sig: &Signature) -> syn::Result<Vec<Ident>> {
    forwarded_idents(&sig.inputs)
}

/// [`forwarded_arg_idents`] over an arbitrary argument sequence — used when
/// `#[resolver]`'s `#[field_resolver]` path drops the parent before forwarding.
///
/// A **destructuring pattern** resolves to the identifier it binds:
/// `Path(name): Path<String>` forwards as `name`. Only the wrapper's parameter
/// list is rewritten ([`normalize_forwarded_args`]), so the method still
/// receives the extractor.
///
/// A pattern binding no name or several is an error: on GraphQL the wrapper's
/// parameter name is the SDL argument name, so a synthesized one would leak.
pub fn forwarded_idents<'a>(
    inputs: impl IntoIterator<Item = &'a FnArg>,
) -> syn::Result<Vec<Ident>> {
    let mut idents = Vec::new();
    for arg in inputs {
        let FnArg::Typed(pat_type) = arg else {
            continue;
        };
        idents.push(binder_of(&pat_type.pat)?);
    }
    Ok(idents)
}

/// An identifier for a local **the expansion binds for itself**, on
/// `Span::mixed_site()` — the span that resolves local variables at the macro's
/// *definition* site instead of the call site.
///
/// Use it for every `let` a wrapper introduces: a call-site `body` beside a
/// developer's parameter named `body` silently masks one with the other.
/// Struct fields and method names are matched by spelling — keep those on
/// `Span::call_site()`.
pub fn mixed_site_ident(name: &str) -> Ident {
    Ident::new(name, proc_macro2::Span::mixed_site())
}

/// Rewrite each value argument's pattern to the plain identifier it forwards
/// under, so the sequence can serve as a generated wrapper's parameter list.
/// Returns those identifiers in order, index-aligned with the value arguments.
///
/// Types are untouched: `Path(name): Path<String>` becomes `name:
/// Path<String>` (see [`forwarded_idents`]).
pub fn normalize_forwarded_args<'a>(
    inputs: impl IntoIterator<Item = &'a mut FnArg>,
) -> syn::Result<Vec<Ident>> {
    let mut idents = Vec::new();
    for arg in inputs {
        let FnArg::Typed(pat_type) = arg else {
            continue;
        };
        let ident = binder_of(&pat_type.pat)?;
        // Keep the span of the pattern it replaces, so a later error about this
        // parameter still points at the developer's own code.
        *pat_type.pat = Pat::Ident(syn::PatIdent {
            attrs: Vec::new(),
            by_ref: None,
            mutability: None,
            ident: ident.clone(),
            subpat: None,
        });
        idents.push(ident);
    }
    Ok(idents)
}

/// The single identifier a parameter pattern binds — the name a generated
/// wrapper declares it under and forwards it by.
fn binder_of(pat: &Pat) -> syn::Result<Ident> {
    if let Pat::Ident(pat_ident) = pat
        && pat_ident.subpat.is_none()
    {
        return Ok(pat_ident.ident.clone());
    }
    let mut found = Vec::new();
    collect_binders(pat, &mut found);
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(syn::Error::new_spanned(
            pat,
            "this handler argument binds no name, so the generated wrapper has \
             nothing to forward — give it one (`arg: Path<String>`, or \
             `Path(name): Path<String>`)",
        )),
        n => Err(syn::Error::new_spanned(
            pat,
            format!(
                "this handler argument binds {n} names, so the generated wrapper \
                 cannot tell which one to forward — bind the whole extractor \
                 under one name (`arg: Path<(String, u32)>`) and destructure in \
                 the body, or destructure to a single binding \
                 (`Path(name): Path<String>`)"
            ),
        )),
    }
}

/// Every identifier a pattern binds, in source order.
fn collect_binders(pat: &Pat, out: &mut Vec<Ident>) {
    match pat {
        Pat::Ident(pi) => {
            out.push(pi.ident.clone());
            if let Some((_, sub)) = &pi.subpat {
                collect_binders(sub, out);
            }
        }
        Pat::TupleStruct(ts) => ts.elems.iter().for_each(|p| collect_binders(p, out)),
        Pat::Tuple(t) => t.elems.iter().for_each(|p| collect_binders(p, out)),
        Pat::Paren(p) => collect_binders(&p.pat, out),
        Pat::Struct(s) => s.fields.iter().for_each(|f| collect_binders(&f.pat, out)),
        Pat::Reference(r) => collect_binders(&r.pat, out),
        Pat::Slice(s) => s.elems.iter().for_each(|p| collect_binders(p, out)),
        Pat::Or(o) => o.cases.iter().for_each(|p| collect_binders(p, out)),
        Pat::Type(t) => collect_binders(&t.pat, out),
        // `_`, a literal, a path constant: binds nothing.
        _ => {}
    }
}

/// The `TypeId` **and** the diagnostic label of each type a provider resolves
/// from the container outside its `#[inject]` fields — guards, filters,
/// interceptors, resolver `#[field_resolver]` `&Service` deps.
///
/// One walk, so the halves are index-aligned: the access graph pairs
/// `injected()[i]` with `injected_names()[i]`, and a misalignment would name
/// the wrong type silently.
pub struct LayerDeps {
    /// `TypeId::of::<P>()` per layer, for `Discoverable::injected`.
    pub keys: Vec<TokenStream2>,
    /// The matching label per layer, for `Discoverable::injected_names`.
    pub labels: Vec<TokenStream2>,
}

/// Walk `items` once, yielding [`LayerDeps`]. Feeding its `keys` into
/// `Discoverable::injected` is what puts a layer under the access contract.
///
/// An item on a `#[cfg]`-gated method is emitted under its [`Conditional`]
/// conditions, unless it is also declared unconditionally.
pub fn layer_deps<'a, T: ToTokens + 'a>(
    items: impl IntoIterator<Item = impl Into<Conditional<'a, T>>>,
) -> LayerDeps {
    let items: Vec<Conditional<'a, T>> = items.into_iter().map(Into::into).collect();
    let unconditional: HashSet<String> = items
        .iter()
        .filter(|entry| entry.cfgs.is_empty())
        .map(|entry| entry.item.to_token_stream().to_string())
        .collect();
    let mut seen = HashSet::new();
    let mut keys = Vec::new();
    let mut labels = Vec::new();
    for Conditional { cfgs, item } in items {
        let rendered = item.to_token_stream().to_string();
        if !cfgs.is_empty() && unconditional.contains(&rendered) {
            continue;
        }
        if !seen.insert(format!("{} {rendered}", quote!(#(#cfgs)*))) {
            continue;
        }
        keys.push(quote! { #(#cfgs)* ::core::any::TypeId::of::<#item>() });
        let label = layer_label(item);
        labels.push(quote! { #(#cfgs)* #label });
    }
    LayerDeps { keys, labels }
}

/// Short diagnostic name for a layer, read as a `Type` so `Arc<dyn Trait>`
/// reads as `dyn Trait`.
fn layer_label(item: &impl ToTokens) -> String {
    match syn::parse2::<syn::Type>(item.to_token_stream()) {
        Ok(ty) => type_label(&ty),
        Err(_) => quote!(#item).to_string(),
    }
}

/// `::std::vec![...]` of `#[inject]` dependency `TypeId`s — body for
/// [`dependencies_method`]/[`injected_method`] and for the inherent
/// `__nestrs_injected()` a struct decorator emits.
fn injected_keys_expr(dep_keys: &[TokenStream2]) -> TokenStream2 {
    quote! { ::std::vec![ #(#dep_keys),* ] }
}

/// `injected_keys_expr` extended with the dedup'd struct-level guard/filter/
/// interceptor `TypeId`s; the companion impl-block macro appends per-route/
/// per-message layers on top via [`injected_methods_with_layers`].
pub fn injected_keys_with_layers(dep_keys: &[TokenStream2], layers: &LayerDeps) -> TokenStream2 {
    let mut keys = dep_keys.to_vec();
    keys.extend(layers.keys.iter().cloned());
    injected_keys_expr(&keys)
}

/// The name half of [`injected_keys_with_layers`], index-aligned with it —
/// body for the inherent `__nestrs_injected_names()` a struct decorator emits.
pub fn injected_names_with_layers(dep_names: &[TokenStream2], layers: &LayerDeps) -> TokenStream2 {
    let mut names = dep_names.to_vec();
    names.extend(layers.labels.iter().cloned());
    injected_keys_expr(&names)
}

/// The inherent `__nestrs_injected_optional()` and
/// `__nestrs_injected_optional_names()` an edge's struct half emits beside
/// `__nestrs_injected()`, read back by its impl half through
/// [`injected_methods_with_layers`].
pub fn injected_optional_fns(
    opt_keys: &[TokenStream2],
    opt_names: &[TokenStream2],
) -> TokenStream2 {
    quote! {
        #[doc(hidden)]
        pub fn __nestrs_injected_optional() -> ::std::vec::Vec<::core::any::TypeId> {
            ::std::vec![ #(#opt_keys),* ]
        }

        #[doc(hidden)]
        pub fn __nestrs_injected_optional_names() -> ::std::vec::Vec<&'static str> {
            ::std::vec![ #(#opt_names),* ]
        }
    }
}

/// `Discoverable::injected` **and** `injected_names` for an impl-block macro:
/// take the struct's `__nestrs_injected()` / `__nestrs_injected_names()` and
/// extend each with the per-route / per-message layers; the optional
/// dependencies come from the struct's [`injected_optional_fns`] as they are.
/// Beside them, `injected_per_request`, the provider each of the handlers'
/// `params` resolves per request, and `injected_remedies`: the struct's
/// [`injected_remedies_fn`], then the remedy each parameter carries and each
/// of `resolved` — the services a method takes by reference from the
/// container, a GraphQL field resolver's — is asked for.
///
/// One function over one [`LayerDeps`], so a key never goes without its label.
pub fn injected_methods_with_layers<'a>(
    host: &HostFns,
    layers: &LayerDeps,
    params: impl IntoIterator<Item = Conditional<'a, Type>>,
    resolved: impl IntoIterator<Item = Conditional<'a, Type>>,
) -> TokenStream2 {
    let keys = &layers.keys;
    let labels = &layers.labels;
    let params = per_request_params(params);
    let injected_per_request = injected_per_request_method(&params);
    let param_asks = params
        .iter()
        .map(|(cfgs, ty)| (*cfgs, per_request_remedy(ty)));
    let resolved_asks = resolved.into_iter().map(|Conditional { cfgs, item }| {
        let key = quote! { ::core::any::TypeId::of::<#item>() };
        (cfgs, carried_remedy(item, &key))
    });
    let remedies = remedies_body(
        host.call("injected_remedies", None),
        param_asks.chain(resolved_asks),
    );
    let injected = host.call("injected", None);
    let injected_names = host.call("injected_names", None);
    let injected_optional = host.call("injected_optional", None);
    let injected_optional_names = host.call("injected_optional_names", None);
    quote! {
        fn injected() -> ::std::vec::Vec<::core::any::TypeId> {
            let mut __keys = #injected;
            let __layers: ::std::vec::Vec<::core::any::TypeId> = ::std::vec![ #(#keys),* ];
            __keys.extend(__layers);
            __keys
        }

        fn injected_names() -> ::std::vec::Vec<&'static str> {
            let mut __names = #injected_names;
            let __layers: ::std::vec::Vec<&'static str> = ::std::vec![ #(#labels),* ];
            __names.extend(__layers);
            __names
        }

        fn injected_optional() -> ::std::vec::Vec<::core::any::TypeId> {
            #injected_optional
        }

        fn injected_optional_names() -> ::std::vec::Vec<&'static str> {
            #injected_optional_names
        }

        #injected_per_request

        fn injected_remedies() -> ::std::vec::Vec<::nest_rs_core::InjectedRemedy> {
            #remedies
        }
    }
}

/// The inherent `__nestrs_injected_remedies()` an edge's struct half emits
/// beside `__nestrs_injected()`: the remedy each `#[inject]` field's type
/// carries ([`InjectableBody::remedies`]), read back by its impl half through
/// [`injected_methods_with_layers`].
pub fn injected_remedies_fn(remedies: &[FieldRemedy]) -> TokenStream2 {
    let body = field_remedies_body(remedies);
    quote! {
        #[doc(hidden)]
        pub fn __nestrs_injected_remedies() -> ::std::vec::Vec<::nest_rs_core::InjectedRemedy> {
            #body
        }
    }
}

/// The hidden functions an edge's struct half emits on its host, repeated in its
/// impl of the edge's host trait (`ControllerHost`, `ResolverHost`): an impl half
/// calling them through that trait is refused once on a struct it does not build.
/// The trait names each without its `__nestrs_`: rustc offers a trait declaring the
/// name a call misses, and an edge calling the struct's own is no reason to name one.
pub fn host_trait_fns() -> TokenStream2 {
    quote! {
        fn from_container(container: &::nest_rs_core::Container) -> Self {
            Self::__nestrs_from_container(container)
        }

        fn host_meta() -> ::std::vec::Vec<::nest_rs_core::__private::MetaValue> {
            Self::__nestrs_host_meta()
        }

        fn injected() -> ::std::vec::Vec<::core::any::TypeId> {
            Self::__nestrs_injected()
        }

        fn injected_names() -> ::std::vec::Vec<&'static str> {
            Self::__nestrs_injected_names()
        }

        fn injected_optional() -> ::std::vec::Vec<::core::any::TypeId> {
            Self::__nestrs_injected_optional()
        }

        fn injected_optional_names() -> ::std::vec::Vec<&'static str> {
            Self::__nestrs_injected_optional_names()
        }

        fn injected_remedies() -> ::std::vec::Vec<::nest_rs_core::InjectedRemedy> {
            Self::__nestrs_injected_remedies()
        }
    }
}

/// Where an impl half calls the functions its struct half generates on the host.
#[non_exhaustive]
pub enum HostFns {
    /// On the struct, `<Host>`: its own hidden functions.
    Own(TokenStream2),
    /// Through its edge's host trait, `<Host as ControllerHost>` ([`host_trait_fns`]).
    Edge(TokenStream2),
}

impl HostFns {
    /// The call of `function`, named without its `__nestrs_`, on `argument`.
    pub fn call(&self, function: &str, argument: Option<TokenStream2>) -> TokenStream2 {
        let (host, function) = match self {
            Self::Own(host) => (host, format_ident!("__nestrs_{function}")),
            Self::Edge(host) => (host, format_ident!("{function}")),
        };
        quote!(#host::#function(#argument))
    }
}

/// `Discoverable::injected_remedies` for a provider whose own decorator emits
/// the trait: the remedy each `#[inject]` field's type carries. Nothing is
/// emitted for a provider injecting nothing, which keeps the trait's empty
/// default.
pub fn injected_remedies_method(remedies: &[FieldRemedy]) -> TokenStream2 {
    if remedies.is_empty() {
        return quote! {};
    }
    let body = field_remedies_body(remedies);
    quote! {
        fn injected_remedies() -> ::std::vec::Vec<::nest_rs_core::InjectedRemedy> {
            #body
        }
    }
}

/// The body collecting what each `#[inject]` field's type carries.
fn field_remedies_body(remedies: &[FieldRemedy]) -> TokenStream2 {
    remedies_body(
        quote! { ::std::vec::Vec::new() },
        remedies
            .iter()
            .map(|FieldRemedy { cfgs, ask }| (cfgs.as_slice(), ask)),
    )
}

/// The body collecting the remedy each of `params` carries for the provider
/// it resolves per request, each under its method's `#[cfg]`s — for an impl
/// half listing them itself, as `#[tools]` does.
pub fn per_request_remedies<'a>(
    params: impl IntoIterator<Item = Conditional<'a, Type>>,
) -> TokenStream2 {
    remedies_body(
        quote! { ::std::vec::Vec::new() },
        params
            .into_iter()
            .map(|Conditional { cfgs, item }| (cfgs, per_request_remedy(item))),
    )
}

/// An `injected_remedies` body: `start`, then what each of `asks` extends it
/// with, each a statement so its `#[cfg]`s can sit on it.
fn remedies_body<'a>(
    start: TokenStream2,
    asks: impl IntoIterator<Item = (&'a [TokenStream2], impl ToTokens)>,
) -> TokenStream2 {
    let asks = asks.into_iter().map(|(cfgs, remedy)| {
        quote! {
            #(#cfgs)*
            let () = __nestrs_remedies.extend(#remedy);
        }
    });
    quote! {
        #[allow(
            unused_imports,
            reason = "the probes' arms are in scope for autoref, which no lint sees"
        )]
        use ::nest_rs_core::__private::{
            ParamProbeFallback as _, ParamProbeResolves as _, RemedyProbeCarries as _,
            RemedyProbeFallback as _,
        };
        #[allow(unused_mut, reason = "a host may declare no dependency carrying a remedy")]
        let mut __nestrs_remedies: ::std::vec::Vec<::nest_rs_core::InjectedRemedy> = #start;
        #(#asks)*
        __nestrs_remedies
    }
}

/// The remedy a handler's parameter of type `ty` carries for the provider it
/// resolves per request, beside that provider's key — `None` for a parameter
/// resolving none or carrying none. A `Scoped<T>` carries `T`'s.
fn per_request_remedy(ty: &impl ToTokens) -> TokenStream2 {
    let carried = carried_remedy(ty, &quote!(__key));
    quote! {
        (&&::nest_rs_core::__private::ParamProbe::<#ty>::new())
            .resolved_provider()
            .and_then(|(__key, _)| #carried)
    }
}

/// Each parameter type once per set of `#[cfg]`s, its lifetimes read as
/// `'static` ([`lifetimes_static`]).
fn per_request_params<'a>(
    params: impl IntoIterator<Item = Conditional<'a, Type>>,
) -> Vec<(&'a [TokenStream2], TokenStream2)> {
    let mut seen = HashSet::new();
    params
        .into_iter()
        .filter_map(|Conditional { cfgs, item }| {
            let ty = lifetimes_static(item.to_token_stream());
            seen.insert(format!("{} {ty}", quote!(#(#cfgs)*)))
                .then_some((cfgs, ty))
        })
        .collect()
}

/// `Discoverable::injected_per_request` for an impl half whose dispatched
/// methods take extractors: each parameter type asked of
/// `nest_rs_core::__private::ParamProbe`, on `&&ParamProbe<T>` — the autoref
/// depth its unit tests pin — so the providers they resolve per request join
/// the access graph, each under its method's `#[cfg]`s. Nothing is emitted when
/// no method takes a parameter, which keeps the trait's empty default.
fn injected_per_request_method(params: &[(&[TokenStream2], TokenStream2)]) -> TokenStream2 {
    if params.is_empty() {
        return quote! {};
    }
    let probes = params.iter().map(|(cfgs, ty)| {
        quote! {
            #(#cfgs)*
            let () = __nestrs_resolved.extend(
                (&&::nest_rs_core::__private::ParamProbe::<#ty>::new())
                    .resolved_provider(),
            );
        }
    });
    quote! {
        fn injected_per_request() -> ::std::vec::Vec<(::core::any::TypeId, &'static str)> {
            #[allow(
                unused_imports,
                reason = "the probe's two arms are in scope for autoref, which no lint sees"
            )]
            use ::nest_rs_core::__private::{ParamProbeFallback as _, ParamProbeResolves as _};
            let mut __nestrs_resolved = ::std::vec::Vec::new();
            #(#probes)*
            __nestrs_resolved
        }
    }
}

/// `tokens` with every named lifetime read as `'static`: a probe in a method
/// body names no lifetime of the signature it was read off, and a provider's
/// key is `'static` anyway.
pub(crate) fn lifetimes_static(tokens: TokenStream2) -> TokenStream2 {
    let mut out = Vec::new();
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Punct(tick)
                if tick.as_char() == '\'' && tick.spacing() == Spacing::Joint =>
            {
                out.push(TokenTree::Punct(tick));
                if let Some(name) = tokens.next_if(|next| matches!(next, TokenTree::Ident(_))) {
                    out.push(TokenTree::Ident(Ident::new("static", name.span())));
                }
            }
            TokenTree::Group(group) => {
                let mut read = Group::new(group.delimiter(), lifetimes_static(group.stream()));
                read.set_span(group.span());
                out.push(TokenTree::Group(read));
            }
            other => out.push(other),
        }
    }
    out.into_iter().collect()
}

/// `Discoverable::dependencies` for eagerly-built providers — drives
/// register-phase ordering.
pub fn dependencies_method(dep_keys: &[TokenStream2]) -> TokenStream2 {
    let body = injected_keys_expr(dep_keys);
    quote! {
        fn dependencies() -> ::std::vec::Vec<::core::any::TypeId> {
            #body
        }
    }
}

/// `Discoverable::dependency_names` — index-aligned with
/// [`dependencies_method`]; only eager providers emit it (only they can stall
/// the fixpoint).
pub fn dependency_names_method(dep_names: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn dependency_names() -> ::std::vec::Vec<&'static str> {
            ::std::vec![ #(#dep_names),* ]
        }
    }
}

/// `Discoverable::injected_optional` — each `#[inject] Option<Arc<…>>` field,
/// emitted for every scope, as [`injected_method`] is.
pub fn injected_optional_method(opt_keys: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn injected_optional() -> ::std::vec::Vec<::core::any::TypeId> {
            ::std::vec![ #(#opt_keys),* ]
        }
    }
}

/// `Discoverable::injected_optional_names` — index-aligned with
/// [`injected_optional_method`], so the access graph can name an optional
/// dependency it refuses.
pub fn injected_optional_names_method(opt_names: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn injected_optional_names() -> ::std::vec::Vec<&'static str> {
            ::std::vec![ #(#opt_names),* ]
        }
    }
}

/// `Discoverable::optional_dependencies` — orders an eager provider after an
/// optional dep the same module supplies, while still building it (with
/// `None`) when no provider supplies one.
pub fn optional_dependencies_method(opt_keys: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn optional_dependencies() -> ::std::vec::Vec<::core::any::TypeId> {
            ::std::vec![ #(#opt_keys),* ]
        }
    }
}

/// `Discoverable::optional_dependency_names` — index-aligned with
/// [`optional_dependencies_method`], so the boot can name an optional
/// dependency a provider waited on.
pub fn optional_dependency_names_method(opt_names: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn optional_dependency_names() -> ::std::vec::Vec<&'static str> {
            ::std::vec![ #(#opt_names),* ]
        }
    }
}

/// `Discoverable::injected_names` — index-aligned with
/// [`injected_method`], so the access graph can name a
/// dependency no module provides. Every provider that emits `injected` should
/// emit this too; one that does not falls back to a placeholder name.
pub fn injected_names_method(dep_names: &[TokenStream2]) -> TokenStream2 {
    quote! {
        fn injected_names() -> ::std::vec::Vec<&'static str> {
            ::std::vec![ #(#dep_names),* ]
        }
    }
}

/// `Discoverable::injected` for the access-graph check. Distinct from
/// `dependencies`: a lazily-built provider (controller, cron job, processor)
/// reports what it injects without forcing those deps to precede its own
/// registration.
pub fn injected_method(dep_keys: &[TokenStream2]) -> TokenStream2 {
    let body = injected_keys_expr(dep_keys);
    quote! {
        fn injected() -> ::std::vec::Vec<::core::any::TypeId> {
            #body
        }
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn each_injected_service_is_reached_by_its_type() {
        let host: ItemStruct = parse_quote! {
            pub struct UsersController {
                #[inject]
                svc: Arc<UsersService>,
                #[cfg(feature = "audit")]
                #[inject]
                r#audit: Arc<dyn Audit>,
                #[inject]
                cache: Option<Arc<Cache>>,
                plain: u8,
            }
        };
        let emitted = injects_impls(&host, "controller")
            .expect("one field per type")
            .to_string();
        for implemented in [
            "impl :: nest_rs_core :: __private :: Injects < UsersService > for UsersController { \
             fn injected (& self) -> & :: std :: sync :: Arc < UsersService > { & self . svc } }",
            "# [cfg (feature = \"audit\")] impl :: nest_rs_core :: __private :: Injects < dyn \
             Audit > for UsersController",
        ] {
            assert!(emitted.contains(implemented), "{implemented}: {emitted}");
        }
        assert!(
            !emitted.contains("Cache") && !emitted.contains("plain"),
            "an optional or plain field holds no service to delegate to: {emitted}"
        );
    }

    #[test]
    fn a_field_naming_a_type_parameter_is_reached_by_no_impl() {
        let generic: ItemStruct = parse_quote! {
            pub struct Host<T: Send> {
                #[inject]
                svc: Arc<T>,
                #[inject]
                list: Arc<Vec<T>>,
                #[inject]
                users: Arc<UsersService>,
            }
        };
        let emitted = injects_impls(&generic, "resolver")
            .expect("the generic fields are left out")
            .to_string();
        assert_eq!(emitted.matches("impl").count(), 1, "{emitted}");
        assert!(
            emitted.contains(
                "impl < T : Send > :: nest_rs_core :: __private :: Injects < UsersService > for \
                 Host < T >"
            ),
            "{emitted}"
        );
    }

    #[test]
    fn a_service_injected_twice_is_refused_at_the_second_field() {
        let twice: ItemStruct = parse_quote! {
            pub struct UsersController {
                #[inject]
                svc: Arc<UsersService>,
                #[inject]
                again: Arc<UsersService>,
            }
        };
        let Err(refusal) = injects_impls(&twice, "controller") else {
            panic!("one type, one field");
        };
        assert_eq!(
            refusal.to_string(),
            "#[controller] `again` injects `UsersService`, which `svc` already injects — the \
             container holds one: inject it once",
        );
        let exclusive: ItemStruct = parse_quote! {
            pub struct UsersController {
                #[cfg(feature = "a")]
                #[inject]
                svc: Arc<UsersService>,
                #[cfg(not(feature = "a"))]
                #[inject]
                again: Arc<UsersService>,
            }
        };
        assert!(
            injects_impls(&exclusive, "controller").is_ok(),
            "two fields no build compiles together"
        );
    }

    #[test]
    fn a_probe_names_no_lifetime_of_the_signature_it_was_read_off() {
        let read: Type = parse_quote!(Pair<'a, &'b Request, &'static str, &'_ Body>);
        assert_eq!(
            lifetimes_static(read.to_token_stream()).to_string(),
            quote!(Pair<'static, &'static Request, &'static str, &'static Body>).to_string(),
        );
    }

    #[test]
    fn each_parameter_type_is_probed_once_under_its_methods_cfgs() {
        let scoped: Type = parse_quote!(Scoped<Cart>);
        let json: Type = parse_quote!(Json<Order>);
        let gated = [quote!(#[cfg(feature = "carts")])];
        let emitted = injected_per_request_method(&per_request_params([
            Conditional::from(&scoped),
            Conditional::from(&json),
            Conditional::from(&scoped),
            Conditional {
                cfgs: &gated,
                item: &scoped,
            },
        ]))
        .to_string();
        assert_eq!(
            emitted.matches("ParamProbe :: < Scoped < Cart >").count(),
            2
        );
        assert_eq!(emitted.matches("ParamProbe :: < Json < Order >").count(), 1);
        assert!(
            emitted.contains("# [cfg (feature = \"carts\")]"),
            "{emitted}"
        );
        assert!(
            injected_per_request_method(&[]).is_empty(),
            "no parameter keeps the trait's default",
        );
    }

    /// Every `#[inject]` field, required or optional, concrete or a trait
    /// object, asks the probe of the type it holds, under the key it is held by.
    #[test]
    fn each_injected_field_asks_the_remedy_its_type_carries_under_its_key() {
        let mut host: ItemStruct = parse_quote! {
            pub struct Reads {
                #[inject]
                cache: Arc<RedisConnection<Cache>>,
                #[inject]
                mailer: Arc<dyn Mailer>,
                #[inject]
                audit: Option<Arc<Audit>>,
                #[inject]
                port: Option<Arc<dyn Port>>,
            }
        };
        let body = build_injectable_body(&mut host).expect("four injected fields");
        let asked: Vec<String> = body.remedies.iter().map(|r| r.ask.to_string()).collect();
        let probe_and_key = |probe: TokenStream2, key: TokenStream2| {
            let probe = quote!(RemedyProbe::<#probe>).to_string();
            let key = quote!(::core::any::TypeId::of::<#key>()).to_string();
            asked
                .iter()
                .any(|ask| ask.contains(&probe) && ask.contains(&key))
        };
        assert_eq!(asked.len(), 4, "{asked:#?}");
        assert!(probe_and_key(
            quote!(RedisConnection<Cache>),
            quote!(RedisConnection<Cache>)
        ));
        assert!(probe_and_key(quote!(dyn Mailer), quote!(Arc<dyn Mailer>)));
        assert!(probe_and_key(quote!(Audit), quote!(Audit)));
        assert!(probe_and_key(quote!(dyn Port), quote!(Arc<dyn Port>)));
    }

    /// An impl half's remedies are its struct half's, then each parameter's,
    /// under the method's `#[cfg]`s, then each service a method takes by
    /// reference; a provider injecting nothing emits none.
    #[test]
    fn an_impl_half_reads_its_struct_halfs_remedies_and_asks_each_parameter() {
        let scoped: Type = parse_quote!(Scoped<RedisConnection<Cache>>);
        let gated = [quote!(#[cfg(feature = "cache")])];
        let service: Type = parse_quote!(RedisConnection<Cache>);
        let emitted = injected_methods_with_layers(
            &HostFns::Own(quote!(<CacheController>)),
            &layer_deps(std::iter::empty::<&Type>()),
            [Conditional {
                cfgs: &gated,
                item: &scoped,
            }],
            [Conditional::from(&service)],
        )
        .to_string();
        assert!(
            emitted.contains("< CacheController > :: __nestrs_injected_remedies ()"),
            "{emitted}"
        );
        assert!(
            emitted.contains(
                "# [cfg (feature = \"cache\")] let () = __nestrs_remedies . extend ((&& :: \
                 nest_rs_core :: __private :: ParamProbe :: < Scoped < RedisConnection < Cache > \
                 > > :: new ())"
            ),
            "{emitted}"
        );
        assert!(
            emitted.contains("RemedyProbe :: < Scoped < RedisConnection < Cache > > >"),
            "{emitted}"
        );
        assert!(
            emitted.contains(
                "RemedyProbe :: < RedisConnection < Cache > > :: new ()) . carried_remedy () . \
                 map (| __remedy | (:: core :: any :: TypeId :: of :: < RedisConnection < Cache \
                 > > ()"
            ),
            "a service a method takes by reference is asked under its own key: {emitted}"
        );
        assert!(injected_remedies_method(&[]).is_empty());
    }

    fn refusal(mut item: ItemStruct) -> String {
        match build_injectable_body(&mut item) {
            Ok(_) => panic!("the field was read"),
            Err(refused) => refused.to_string(),
        }
    }

    #[test]
    fn a_key_is_refused_naming_what_replaced_it() {
        for value in [quote!("cache"), quote!(42)] {
            let refused = refusal(parse_quote! {
                struct Repo {
                    #[inject(key = #value)]
                    cache: Arc<RedisConnection>,
                }
            });
            assert!(refused.starts_with("#[inject] takes no `key`"), "{refused}");
            assert!(refused.contains("removed in 7.0"), "{refused}");
            assert!(
                refused.contains("`Arc<RedisConnection<Cache>>`") && refused.contains("newtype"),
                "{refused}"
            );
        }
    }

    #[test]
    fn inject_takes_no_argument() {
        let refused = refusal(parse_quote! {
            struct Repo {
                #[inject(name = "primary")]
                pool: Arc<Pool>,
            }
        });
        assert_eq!(
            refused,
            "unknown #[inject] argument `name`; expected no arguments"
        );
    }

    #[test]
    fn a_struct_with_no_field_is_built_as_written() {
        for mut item in [
            parse_quote!(
                struct Door;
            ),
            parse_quote!(
                struct Door {}
            ),
        ] {
            let body = build_injectable_body(&mut item).expect("a fieldless struct is read");
            let ctor = body.ctor.to_string();
            assert!(!ctor.contains("Default"), "{ctor}");
            assert!(body.dep_keys.is_empty() && body.opt_keys.is_empty());
        }
    }

    #[test]
    fn a_bare_inject_resolves_its_field_by_type() {
        let mut item: ItemStruct = parse_quote! {
            struct Repo {
                #[inject]
                pool: Arc<Pool>,
            }
        };
        let body = build_injectable_body(&mut item).expect("a bare #[inject] is read");
        assert_eq!(body.dep_keys.len(), 1);
        assert!(item.fields.iter().all(|field| field.attrs.is_empty()));
    }
}
