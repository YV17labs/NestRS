//! Type/path inspection helpers shared by the decorator macros.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::{FnArg, GenericArgument, Ident, PathArguments, Type, TypeParamBound};

use crate::inject::lifetimes_static;
use crate::ungrouped::ungrouped_type;

/// The base ident of an impl block's self type — last path segment of
/// `impl Foo` / `impl path::to::Foo`. Errors on a non-path self type;
/// `decorator` names the caller for the error.
pub fn impl_self_ident(self_ty: &Type, decorator: &str) -> syn::Result<Ident> {
    match self_ty {
        Type::Path(tp) => tp.path.segments.last().map(|seg| seg.ident.clone()),
        _ => None,
    }
    .ok_or_else(|| {
        syn::Error::new_spanned(
            self_ty,
            format!("{decorator} requires a simple struct path (e.g. `impl MyService`)"),
        )
    })
}

/// If `ty` syntactically matches `Arc<Inner>`, return `Inner`. Inspects only
/// the last path segment, so `std::sync::Arc<T>` works as well as `Arc<T>`.
pub(crate) fn arc_inner(ty: &Type) -> Option<&Type> {
    let Type::Path(tp) = ty else { return None };
    let seg = tp.path.segments.last()?;
    if seg.ident != "Arc" {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    if args.args.len() != 1 {
        return None;
    }
    let GenericArgument::Type(inner) = &args.args[0] else {
        return None;
    };
    Some(inner)
}

/// The last path segment's ident and its angle-bracketed type arguments, when
/// `ty` is a path type with generics: `a::b::Piped<P, T>` ⇒ `("Piped", [P, T])`.
///
/// Matching on the *last* segment, so a fully-qualified spelling works too.
pub fn generic_args(ty: &Type) -> Option<(&Ident, Vec<&Type>)> {
    let Type::Path(tp) = ty else { return None };
    let seg = tp.path.segments.last()?;
    let PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    let tys = args
        .args
        .iter()
        .filter_map(|arg| match arg {
            GenericArgument::Type(t) => Some(t),
            _ => None,
        })
        .collect();
    Some((&seg.ident, tys))
}

/// The wire value a per-argument pipe reads, when `ty`'s last path segment is
/// `Piped<P>` or `Piped<P, S>`: the pipe's `In`, whatever source the carrier
/// names — what `#[operations]`, `#[messages]`, `#[tools]` and `#[processor]`
/// decode in the carrier's place. `None` ⇒ a plain payload.
///
/// HTTP's `#[routes]` extracts the carrier's source like any other extractor.
pub fn piped_input(ty: &Type) -> Option<Type> {
    let (ident, tys) = generic_args(ty)?;
    match (ident.to_string().as_str(), tys.as_slice()) {
        ("Piped", [Type::Path(pipe)] | [Type::Path(pipe), _]) => {
            let pipe = &pipe.path;
            Some(syn::parse_quote!(<#pipe as ::nest_rs_pipes::Pipe>::In))
        }
        _ => None,
    }
}

/// A parameter an in-band impl half's tail resolves rather than its protocol
/// reading it, known by its type's last segment, since no value tells a macro
/// what to leave out of the arguments `#[operations]`, `#[messages]` and
/// `#[tools]` hand their protocol.
#[expect(
    clippy::exhaustive_enums,
    reason = "tier 2: the `#[operations]`, `#[messages]` and `#[tools]` emitters match \
              it, and a new parameter must reach each"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailParam {
    /// `Scoped<T>`: a provider from the request's scope, which the access
    /// graph checks.
    Scoped,
    /// `Ambient<T>`: what a guard attached, resolved through a function returning
    /// core's own `Ambient`, so a namesake does not compile.
    Ambient,
}

impl TailParam {
    /// The tail's parameter a type whose last segment is `ident` is, if any.
    pub fn named(ident: &Ident) -> Option<Self> {
        if ident == "Scoped" {
            Some(Self::Scoped)
        } else if ident == "Ambient" {
            Some(Self::Ambient)
        } else {
            None
        }
    }
}

/// What the tail resolves `ty` as: a path whose last segment is `Scoped` or
/// `Ambient`, whatever its arguments.
pub fn tail_param(ty: &Type) -> Option<TailParam> {
    let Type::Path(tp) = ty else { return None };
    TailParam::named(last_segment_ident(&tp.path))
}

/// What each `Ambient<T>` among a handler's parameter `types` reads, as the
/// `Vec<TypeId>` of its `T`s: the principal a guard of the unit's chain produces,
/// among them, is one a `#[public]` unit admitted without is refused for. Each
/// type is asked of `nest_rs_core::__private::ParamProbe`, so an alias reads as
/// the name does.
pub fn ambient_type_ids<'a>(types: impl IntoIterator<Item = &'a Type>) -> TokenStream {
    let probed: Vec<TokenStream> = types
        .into_iter()
        .map(|ty| lifetimes_static(ty.to_token_stream()))
        .collect();
    if probed.is_empty() {
        return quote!(::std::vec::Vec::<::std::any::TypeId>::new());
    }
    quote!({
        #[allow(
            unused_imports,
            reason = "the probe's two arms are in scope for autoref, which no lint sees"
        )]
        use ::nest_rs_core::__private::{ParamProbeAmbient as _, ParamProbeFallback as _};
        let mut __nestrs_ambient = ::std::vec::Vec::<::std::any::TypeId>::new();
        #(
            __nestrs_ambient.extend(
                (&&::nest_rs_core::__private::ParamProbe::<#probed>::new()).ambient_type(),
            );
        )*
        __nestrs_ambient
    })
}

/// An associated function, compiled and never called, asking of each of a
/// dispatched method's `inputs` the macro does not read as `Scoped` or `Ambient`
/// whether it is one under another name: an edge carrying operations hands its
/// protocol every other parameter, so an alias of either is refused with the fix
/// rather than decoded. Placed in an inherent `impl` of the host, under the
/// method's `cfgs`.
pub fn no_tail_decoded<'a>(
    method: &Ident,
    cfgs: &[TokenStream],
    inputs: impl IntoIterator<Item = &'a FnArg>,
) -> TokenStream {
    let calls: Vec<TokenStream> = inputs
        .into_iter()
        .filter_map(|input| match input {
            FnArg::Typed(typed) => Some(typed.ty.as_ref()),
            FnArg::Receiver(_) => None,
        })
        .filter(|ty| tail_param(ty).is_none() && !matches!(ty, Type::ImplTrait(_)))
        .map(|ty| {
            let at = type_span(ty);
            let asked = lifetimes_static(ty.to_token_stream());
            quote_spanned! {at=>
                ::nest_rs_core::__private::ParamProbe::<#asked>::new().decoded();
            }
        })
        .collect();
    if calls.is_empty() {
        return TokenStream::new();
    }
    let probe = format_ident!("__nestrs_no_tail_{}", method.unraw());
    quote! {
        #(#cfgs)*
        #[doc(hidden)]
        #[allow(dead_code, non_snake_case)]
        fn #probe() {
            #[allow(unused_imports)]
            use ::nest_rs_core::__private::ParamProbeFallback as _;
            #(#calls)*
        }
    }
}

/// Where a sentence about `ty` points: a path's own name, since stable `span()`
/// is its first token, and any other type's span.
pub(crate) fn type_span(ty: &Type) -> Span {
    match ty {
        Type::Path(path) => last_segment_ident(&path.path).span(),
        _ => ty.span(),
    }
}

/// Whether a parameter's type is spelled `name<..>`, by its last path segment:
/// read for a diagnostic or, for `Authorized`, the parameter `bind = Service`
/// fills.
pub fn spelled(arg: &FnArg, name: &str) -> bool {
    let FnArg::Typed(pt) = arg else { return false };
    let Type::Path(tp) = pt.ty.as_ref() else {
        return false;
    };
    last_segment_ident(&tp.path) == name
}

/// The last segment's ident of a path — the readable name in a diagnostic or a
/// generated identifier. `syn::Path` always has at least one segment.
#[expect(
    clippy::expect_used,
    reason = "syn::Path always has at least one segment"
)]
pub fn last_segment_ident(path: &syn::Path) -> &Ident {
    &path
        .segments
        .last()
        .expect("syn::Path has ≥ 1 segment")
        .ident
}

/// Short label for a dependency type in diagnostics: the last path segment
/// with its type arguments, each read the same way, or `dyn Trait` for a trait
/// object, a tuple read element by element, or the token rendering otherwise.
pub fn type_label(ty: &Type) -> String {
    match ty {
        Type::Path(tp) => path_label(&tp.path),
        Type::TraitObject(to) => {
            let trait_name = to.bounds.iter().find_map(|b| match b {
                TypeParamBound::Trait(t) => t.path.segments.last().map(|seg| seg.ident.to_string()),
                _ => None,
            });
            match trait_name {
                Some(name) => format!("dyn {name}"),
                None => quote!(#ty).to_string(),
            }
        }
        Type::Tuple(tuple) => {
            let elements: Vec<_> = tuple.elems.iter().map(type_label).collect();
            let one = if elements.len() == 1 { "," } else { "" };
            format!("({}{one})", elements.join(", "))
        }
        _ => quote!(#ty).to_string(),
    }
}

/// The last segment of `path` with its type arguments, each shortened by
/// [`type_label`] — `a::RedisConnection<b::Cache>` reads `RedisConnection<Cache>`,
/// so two instances of one generic type are told apart in a sentence.
pub fn path_label(path: &syn::Path) -> String {
    let Some(segment) = path.segments.last() else {
        return quote!(#path).to_string();
    };
    let ident = segment.ident.to_string();
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return ident;
    };
    let types: Vec<String> = arguments
        .args
        .iter()
        .filter_map(|argument| match argument {
            GenericArgument::Type(ty) => Some(type_label(ty)),
            _ => None,
        })
        .collect();
    if types.is_empty() {
        ident
    } else {
        format!("{ident}<{}>", types.join(", "))
    }
}

/// The `idx`-th generic type argument of `ty` when its last segment is
/// `name<...>` — peels a transport wrapper (`Json`, `Result`, `Piped`) off a
/// payload type.
pub fn nth_generic_type<'a>(ty: &'a Type, name: &str, idx: usize) -> Option<&'a Type> {
    let Type::Path(tp) = ty else { return None };
    let seg = tp.path.segments.last()?;
    if seg.ident != name {
        return None;
    }
    let PathArguments::AngleBracketed(args) = &seg.arguments else {
        return None;
    };
    args.args
        .iter()
        .filter_map(|arg| match arg {
            GenericArgument::Type(t) => Some(t),
            _ => None,
        })
        .nth(idx)
}

/// `call`, awaited when `sig` is an `async fn` and left as it is otherwise.
pub fn await_if_async(sig: &syn::Signature, call: TokenStream) -> TokenStream {
    if sig.asyncness.is_some() {
        quote!(#call.await)
    } else {
        call
    }
}

/// Whether a method answers `()` — the return written `-> ()`, or not written at
/// all.
///
/// A `()` wrapped in a `macro_rules!` invisible group is the same `()`.
pub fn returns_unit(output: &syn::ReturnType) -> bool {
    match output {
        syn::ReturnType::Default => true,
        syn::ReturnType::Type(_, ty) => {
            matches!(ungrouped_type(ty), Type::Tuple(tuple) if tuple.elems.is_empty())
        }
    }
}

/// The type a method's return writes, `None` where it writes none.
pub fn return_type(output: &syn::ReturnType) -> Option<&Type> {
    match output {
        syn::ReturnType::Type(_, ty) => Some(ty),
        syn::ReturnType::Default => None,
    }
}

/// Where a type probe refuses what a method answers: its return type, or its
/// name when it writes none.
pub fn answer_span(sig: &syn::Signature) -> proc_macro2::Span {
    match &sig.output {
        syn::ReturnType::Type(_, ty) => syn::spanned::Spanned::span(ty),
        syn::ReturnType::Default => sig.ident.span(),
    }
}

/// What an impl half's expansion calls a decorated method through — the one
/// thing about the receiver that differs between the nine decorators.
#[derive(Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostBorrow {
    /// A borrow of the host alone: an edge dispatches from code holding `&Self`.
    Host,
    /// A borrow of the `Arc` the container holds a provider in, so
    /// `self: &Arc<Self>` is lent as well as `&self`.
    Arc,
}

/// Refuse any receiver the expansion's call cannot lend — anything but `&self`,
/// a typed shared borrow of the host, or (where `borrow` is [`HostBorrow::Arc`])
/// of the `Arc` holding it — with a sentence quoting the one written.
///
/// A host is one instance shared by every call, so there is no exclusive
/// access or ownership to take. `decorator` is the attribute the reader wrote;
/// `host` is the impl's type name, which a pointer's argument is read against.
pub fn shared_receiver(
    method: &syn::ImplItemFn,
    decorator: &str,
    host: &Ident,
    borrow: HostBorrow,
) -> syn::Result<()> {
    let refusal = |at: &dyn quote::ToTokens, written: &str| {
        let accepted = match borrow {
            HostBorrow::Host => "`&self`",
            HostBorrow::Arc => "`&self`, or `self: &Arc<Self>`",
        };
        syn::Error::new_spanned(
            at,
            format!(
                "a `{decorator}` method borrows its host — {accepted} — and this one takes \
                 {written}: a host is one instance shared by every call, and each method is \
                 lent a shared borrow of it"
            ),
        )
    };
    match method.sig.inputs.first() {
        Some(syn::FnArg::Receiver(receiver)) if borrows_shared(receiver, host, borrow) => Ok(()),
        Some(syn::FnArg::Receiver(receiver)) => Err(refusal(
            receiver,
            &format!("`{}`", receiver_as_written(receiver)),
        )),
        Some(first) => Err(refusal(first, "no receiver")),
        None => Err(refusal(&method.sig, "no receiver")),
    }
}

/// Refuse a type or const parameter on a dispatched method, naming the first.
///
/// Nothing at the call names the type, so rustc would answer `E0283` at the
/// decorator. A lifetime is not refused. `decorator` is the attribute the
/// reader wrote.
pub fn concrete_signature(method: &syn::ImplItemFn, decorator: &str) -> syn::Result<()> {
    let written = method
        .sig
        .generics
        .params
        .iter()
        .find_map(|param| match param {
            syn::GenericParam::Lifetime(_) => None,
            syn::GenericParam::Type(ty) => Some((param, "type", "a type", &ty.ident)),
            syn::GenericParam::Const(konst) => Some((param, "const", "a value", &konst.ident)),
        });
    match written {
        None => Ok(()),
        Some((param, kind, supplied, name)) => Err(syn::Error::new_spanned(
            param,
            format!(
                "a `{decorator}` method takes no type or const parameters, and `{method}` \
                 declares {kind} parameter `{name}`: the expansion calls it with only what its \
                 transport carries, so nothing supplies {supplied} for it — name a concrete \
                 one, or call a generic function from the body",
                method = method.sig.ident,
            ),
        )),
    }
}

/// `&self` or `&'a self`, or a typed shared borrow of the host (`&Self`, or any
/// type rustc then judges) or, where `borrow` lends one, of its `Arc`. Another
/// pointer around the host, or a `'static` borrow, is refused; the reading is
/// textual, so an aliased pointer is read by its alias.
fn borrows_shared(receiver: &syn::Receiver, host: &Ident, borrow: HostBorrow) -> bool {
    match &receiver.kind {
        syn::ReceiverKind::Reference(_, lifetime, mutability) => {
            mutability.is_none() && !is_static(lifetime.as_ref())
        }
        syn::ReceiverKind::Typed(_, ty) => match ungrouped_type(ty) {
            Type::Reference(reference)
                if reference.mutability.is_none() && !is_static(reference.lifetime.as_ref()) =>
            {
                match ungrouped_type(&reference.elem) {
                    Type::Path(path) if path.qself.is_none() => {
                        path.path.segments.last().is_some_and(|segment| {
                            (borrow == HostBorrow::Arc && is_arc_of_host(segment, host))
                                || !wraps_host(segment, host)
                        })
                    }
                    _ => false,
                }
            }
            _ => false,
        },
        _ => false,
    }
}

fn is_static(lifetime: Option<&syn::Lifetime>) -> bool {
    lifetime.is_some_and(|lifetime| lifetime.ident == "static")
}

/// Whether `segment` is `Arc<Self>` or `Arc<Host..>`: the `Arc` the container
/// holds the host in, its one type argument the host itself.
fn is_arc_of_host(segment: &syn::PathSegment, host: &Ident) -> bool {
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    let mut types = arguments.args.iter().filter_map(|argument| match argument {
        syn::GenericArgument::Type(ty) => Some(ty),
        _ => None,
    });
    segment.ident == "Arc"
        && matches!((types.next(), types.next()), (Some(ty), None) if is_host(ty, host))
}

/// Whether `segment` is a pointer around the host: a type argument of it names the
/// host, behind any references or pointers.
fn wraps_host(segment: &syn::PathSegment, host: &Ident) -> bool {
    let syn::PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return false;
    };
    arguments.args.iter().any(|argument| match argument {
        syn::GenericArgument::Type(ty) => names_host(ty, host),
        _ => false,
    })
}

/// Whether `ty` names the host anywhere: itself, behind references, or as a type
/// argument of a path.
fn names_host(ty: &Type, host: &Ident) -> bool {
    match ungrouped_type(ty) {
        Type::Reference(reference) => names_host(&reference.elem, host),
        Type::Path(path) if path.qself.is_none() => {
            is_host(ty, host)
                || path
                    .path
                    .segments
                    .last()
                    .is_some_and(|segment| wraps_host(segment, host))
        }
        _ => false,
    }
}

/// Whether `ty` is the host: `Self`, or a path ending in its name, raw or not.
fn is_host(ty: &Type, host: &Ident) -> bool {
    use syn::ext::IdentExt;

    matches!(
        ungrouped_type(ty),
        Type::Path(path)
            if path.qself.is_none()
                && path.path.segments.last().is_some_and(|segment| {
                    segment.ident == "Self" || segment.ident.unraw() == host.unraw()
                })
    )
}

/// The receiver as its author wrote it, for the refusal to quote.
fn receiver_as_written(receiver: &syn::Receiver) -> String {
    let binding = if receiver.mutability.is_some() {
        "mut "
    } else {
        ""
    };
    match &receiver.kind {
        syn::ReceiverKind::Reference(_, lifetime, mutability) => format!(
            "&{}{}self",
            lifetime
                .as_ref()
                .map_or_default(|lifetime| format!("{lifetime} ")),
            if mutability.is_some() { "mut " } else { "" },
        ),
        syn::ReceiverKind::Typed(_, ty) => format!(
            "{binding}self: {}",
            quote!(#ty)
                .to_string()
                .replace(" < ", "<")
                .replace("< ", "<")
                .replace(" >", ">")
                .replace(" :: ", "::")
                .replace("& ", "&")
        ),
        _ => format!("{binding}self"),
    }
}

/// The single payload argument of an orchestrator method: `&self` receiver,
/// then exactly one typed parameter.
///
/// `decorator` (`"#[process]"`) and `payload` (`"job"`) word the refusals;
/// extra dependencies belong on the host as `#[inject]` fields. `host` is the
/// impl's type name, which a typed receiver may borrow through its `Arc`.
pub fn payload_arg_type(
    method: &syn::ImplItemFn,
    decorator: &str,
    payload: &str,
    host: &Ident,
) -> syn::Result<Type> {
    use syn::spanned::Spanned;
    use syn::{FnArg, PatType};

    shared_receiver(method, decorator, host, HostBorrow::Arc)?;
    let mut iter = method.sig.inputs.iter().skip(1);
    let Some(arg) = iter.next() else {
        return Err(syn::Error::new(
            method.sig.span(),
            format!(
                "a `{decorator}` method needs a {payload} argument: \
                 `fn(&self, {payload}: T)`"
            ),
        ));
    };
    if iter.next().is_some() {
        return Err(syn::Error::new(
            method.sig.span(),
            format!(
                "a `{decorator}` method takes exactly one {payload} argument — extra \
                 dependencies belong on the host struct as `#[inject]` fields"
            ),
        ));
    }
    match arg {
        FnArg::Typed(PatType { ty, .. }) => Ok((**ty).clone()),
        FnArg::Receiver(r) => Err(syn::Error::new(
            r.span(),
            format!("a `{decorator}` method takes exactly one `&self` receiver"),
        )),
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn a_pipe_carrier_is_read_with_or_without_its_source() {
        for ty in [
            parse_quote!(Piped<Trim>),
            parse_quote!(nest_rs::pipes::Piped<Trim, Decoded<String>>),
        ] {
            let input = piped_input(&ty).expect("a pipe carrier");
            assert_eq!(
                quote::quote!(#input).to_string(),
                "< Trim as :: nest_rs_pipes :: Pipe > :: In",
            );
        }
        assert!(piped_input(&parse_quote!(Valid<NameInput>)).is_none());
        assert!(piped_input(&parse_quote!(Piped)).is_none());
    }

    fn receiver_answer(method: &syn::ImplItemFn, host: Ident) -> Result<(), String> {
        shared_receiver(method, "#[hooks]", &host, HostBorrow::Arc)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn a_borrow_the_call_can_lend_is_accepted_however_it_is_spelled() {
        let methods: [syn::ImplItemFn; 9] = [
            parse_quote! { async fn plain(&self) {} },
            parse_quote! { async fn lifetime<'a>(&'a self) {} },
            parse_quote! { async fn typed(self: &Self) {} },
            parse_quote! { async fn named(self: &Host) {} },
            parse_quote! { async fn generic(self: &Host<u8>) {} },
            parse_quote! { async fn pathed(self: &crate::Host) {} },
            parse_quote! { async fn aliased(self: &HostAlias) {} },
            parse_quote! { async fn arc(self: &Arc<Self>) {} },
            parse_quote! { async fn std_arc(self: &std::sync::Arc<Host<u8>>) {} },
        ];
        for method in &methods {
            assert_eq!(
                receiver_answer(method, parse_quote!(Host)),
                Ok(()),
                "{}",
                method.sig.ident
            );
        }
        let raw: syn::ImplItemFn = parse_quote! { async fn raw(self: &Arc<Raw>) {} };
        assert_eq!(receiver_answer(&raw, parse_quote!(r#Raw)), Ok(()));
    }

    #[test]
    fn any_other_receiver_is_refused_quoting_it() {
        let cases: Vec<(syn::ImplItemFn, &str)> = vec![
            (
                parse_quote! { async fn exclusive(&mut self) {} },
                "`&mut self`",
            ),
            (parse_quote! { async fn owned(self) {} }, "`self`"),
            (
                parse_quote! { async fn arc(self: std::sync::Arc<Self>) {} },
                "`self: std::sync::Arc<Self>`",
            ),
            (
                parse_quote! { async fn boxed(self: &Box<Self>) {} },
                "`self: &Box<Self>`",
            ),
            (
                parse_quote! { async fn counted(self: &std::rc::Rc<Host>) {} },
                "`self: &std::rc::Rc<Host>`",
            ),
            (
                parse_quote! { async fn pinned(self: &Pin<&Self>) {} },
                "`self: &Pin<&Self>`",
            ),
            (
                parse_quote! { async fn pinned_box(self: &Pin<Box<Self>>) {} },
                "`self: &Pin<Box<Self>>`",
            ),
            (
                parse_quote! { async fn arc_of_box(self: &Arc<Box<Self>>) {} },
                "`self: &Arc<Box<Self>>`",
            ),
            (
                parse_quote! { async fn forever(&'static self) {} },
                "`&'static self`",
            ),
            (
                parse_quote! { async fn typed_forever(self: &'static Self) {} },
                "`self: &'static Self`",
            ),
            (parse_quote! { async fn none() {} }, "no receiver"),
        ];
        for (method, written) in &cases {
            let refusal = receiver_answer(method, parse_quote!(Host)).expect_err(written);
            assert!(refusal.contains(written), "{refusal}");
            assert!(
                refusal.contains("one instance shared by every call"),
                "{refusal}"
            );
        }
        let raw: syn::ImplItemFn = parse_quote! { async fn raw(self: &Box<Raw>) {} };
        assert!(
            receiver_answer(&raw, parse_quote!(r#Raw)).is_err(),
            "a raw host is its name"
        );
    }

    #[test]
    fn a_label_keeps_each_type_argument_by_its_leaf() {
        let field: Type = parse_quote!(std::sync::Arc<nest_rs::redis::RedisConnection<app::Cache>>);
        let inner = arc_inner(&field).expect("an Arc");
        assert_eq!(type_label(inner), "RedisConnection<Cache>");
        assert_eq!(
            type_label(&parse_quote!(a::Pair<'static, b::Left, Vec<c::Right>>)),
            "Pair<Left, Vec<Right>>"
        );
        assert_eq!(type_label(&parse_quote!(app::Plain)), "Plain");
        assert_eq!(
            type_label(&parse_quote!(Vec<(a::Date, (b::City,))>)),
            "Vec<(Date, (City,))>"
        );
        assert_eq!(type_label(&parse_quote!(dyn app::Store<u8>)), "dyn Store");
    }

    #[test]
    fn an_edge_refuses_the_arc_borrow_a_provider_takes() {
        let arc: syn::ImplItemFn = parse_quote! { async fn arc(self: &Arc<Self>) {} };
        let refusal = shared_receiver(&arc, "#[routes]", &parse_quote!(Host), HostBorrow::Host)
            .expect_err("an edge holds no Arc to lend")
            .to_string();
        assert!(
            refusal.contains("borrows its host — `&self` — and"),
            "{refusal}"
        );
        let plain: syn::ImplItemFn = parse_quote! { fn plain(&self) {} };
        assert!(
            shared_receiver(&plain, "#[routes]", &parse_quote!(Host), HostBorrow::Host).is_ok()
        );
    }

    #[test]
    fn a_tail_parameter_is_read_off_its_last_segment_however_it_is_spelled() {
        for (ty, read) in [
            (parse_quote!(Scoped<Cart>), Some(TailParam::Scoped)),
            (
                parse_quote!(nest_rs::core::Scoped<Cart>),
                Some(TailParam::Scoped),
            ),
            (parse_quote!(Ambient<Claims>), Some(TailParam::Ambient)),
            (
                parse_quote!(nest_rs::core::Ambient<Claims>),
                Some(TailParam::Ambient),
            ),
            (parse_quote!(Option<Ambient<Claims>>), None),
            (parse_quote!(&Ambient<Claims>), None),
            (parse_quote!(Context), None),
        ] {
            let ty: Type = ty;
            assert_eq!(tail_param(&ty), read, "{}", quote!(#ty));
        }
    }

    /// Every parameter is asked, whatever its spelling, so an alias is read as
    /// the name it stands for; a method taking none asks nothing.
    #[test]
    fn what_an_ambient_parameter_reads_is_asked_of_its_type() {
        let types: [Type; 2] = [parse_quote!(Me), parse_quote!(&'a Request)];
        let probed = ambient_type_ids(&types).to_string();
        for asked in [
            quote!(ParamProbe::<Me>::new()),
            quote!(ParamProbe::<&'static Request>::new()),
        ] {
            assert!(probed.contains(&asked.to_string()), "{probed}");
        }
        assert_eq!(
            ambient_type_ids(&[]).to_string(),
            quote!(::std::vec::Vec::<::std::any::TypeId>::new()).to_string(),
        );
    }
}
