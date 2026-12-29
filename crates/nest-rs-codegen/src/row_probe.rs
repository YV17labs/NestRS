//! The probe an edge's impl half writes beside each dispatched method: every type
//! its answer spells is asked of `nest_rs_core::__private::RowProbe`, so a `Model`
//! no `#[expose]` decorates crosses no wire, whatever holds it and whatever it
//! derives.
//!
//! Spelling only finds the types to ask; whether one is a row, or holds one behind an
//! alias, is the compiler's answer, after name resolution. A type the probe cannot name
//! where it sits, an `impl` or a `dyn`, is skipped and its arguments asked instead.

use proc_macro2::{Span, TokenStream, TokenTree};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::{GenericArgument, Ident, PathArguments, Type, TypeParamBound};

use crate::inject::lifetimes_static;

/// How many of the types held by each one an answer spells are asked, a tuple's members each.
const OPENED: usize = 16;

/// An associated function, compiled and never called, asking of every type
/// `answers` spells on `edge`, its view, whether it is a row or holds one; placed in an
/// inherent `impl` of the host, under the method's `cfgs`.
pub fn no_row_answered(
    method: &Ident,
    cfgs: &[TokenStream],
    answers: &[&Type],
    edge: &TokenStream,
) -> TokenStream {
    let calls: Vec<TokenStream> = answers
        .iter()
        .flat_map(|answer| {
            let mut asked = Vec::new();
            spelled_types(answer, &mut asked);
            // What a type spelled with arguments holds is said once, at the answer's own name:
            // rustc files one diagnostic of several alike at one span.
            let whole = asked.first().map(|ty| own_name(ty));
            asked.into_iter().map(move |ty| {
                let at = own_name(ty);
                let opened_at = whole.filter(|_| takes_arguments(ty)).unwrap_or(at);
                asked_of(&lifetimes_static(quote!(#ty)), edge, at, opened_at)
            })
        })
        .collect();
    if calls.is_empty() {
        return TokenStream::new();
    }
    let probe = format_ident!("__nestrs_no_row_{}", method.unraw());
    quote! {
        #(#cfgs)*
        #[doc(hidden)]
        #[allow(dead_code, non_snake_case)]
        fn #probe() {
            #[allow(unused_imports)]
            use ::nest_rs_core::__private::RowProbeFallback as _;
            #(#calls)*
        }
    }
}

/// The questions asked of one type, at `at`, and of what it holds, at `opened_at`, each probe
/// under a name of its own: an app denying shadowed names reads the lint on its own line. The
/// names resolve as one type's, since a macro writing one around another's spans them apart.
fn asked_of(ty: &TokenStream, edge: &TokenStream, at: Span, opened_at: Span) -> TokenStream {
    let probe =
        |step: usize, named_at: Span| format_ident!("row_{step}", span = named_at.resolved_at(at));
    let first = probe(0, at);
    let asked = quote_spanned! {at=>
        let #first = ::nest_rs_core::__private::RowProbe::<#ty, #edge>::new();
        #first.answered();
    };
    let opened = (0..OPENED).map(|step| {
        let (held, next) = (probe(step, opened_at), probe(step + 1, opened_at));
        quote_spanned! {opened_at=>
            let #next = #held.next();
            #next.answered();
        }
    });
    quote! {{ #asked #(#opened)* }}
}

/// Where a type is named: stable `span()` is a path's first token.
fn own_name(ty: &Type) -> Span {
    match ty {
        Type::Path(path) => path.path.segments.last().map(|own| own.ident.span()),
        _ => None,
    }
    .unwrap_or_else(|| ty.span())
}

/// Whether the type spells an argument of its own.
fn takes_arguments(ty: &Type) -> bool {
    matches!(ty, Type::Path(path) if path.path.segments.last().is_some_and(|own| !own.arguments.is_empty()))
}

/// Every type `ty` spells that a probe can name, outermost first: a path and
/// each type argument it carries, through references, slices, arrays, tuples and
/// the bounds of an `impl Trait` (`impl Stream<Item = Row>` asks of `Row`).
fn spelled_types<'a>(ty: &'a Type, asked: &mut Vec<&'a Type>) {
    match ty {
        Type::Path(path) => {
            if nameable(ty) {
                asked.push(ty);
            }
            for segment in &path.path.segments {
                arguments(&segment.arguments, asked);
            }
        }
        Type::Reference(reference) => spelled_types(&reference.elem, asked),
        Type::Slice(slice) => spelled_types(&slice.elem, asked),
        Type::Array(array) => spelled_types(&array.elem, asked),
        Type::Paren(paren) => spelled_types(&paren.elem, asked),
        Type::Group(group) => spelled_types(&group.elem, asked),
        Type::Tuple(tuple) => {
            for elem in &tuple.elems {
                spelled_types(elem, asked);
            }
        }
        Type::ImplTrait(bounds) => {
            for bound in &bounds.bounds {
                if let TypeParamBound::Trait(bound) = bound {
                    for segment in &bound.path.segments {
                        arguments(&segment.arguments, asked);
                    }
                }
            }
        }
        _ => {}
    }
}

/// The types a path segment's arguments spell, an associated type's included.
fn arguments<'a>(arguments: &'a PathArguments, asked: &mut Vec<&'a Type>) {
    let PathArguments::AngleBracketed(arguments) = arguments else {
        return;
    };
    for argument in &arguments.args {
        match argument {
            GenericArgument::Type(ty) => spelled_types(ty, asked),
            GenericArgument::AssocType(assoc) => spelled_types(&assoc.ty, asked),
            _ => {}
        }
    }
}

/// Whether `ty` can be written in a function of its own, its lifetimes read as `'static`: it
/// infers nothing and holds no `impl`, `dyn` or `for<…>`, which declares its own.
fn nameable(ty: &Type) -> bool {
    fn walk(tokens: TokenStream) -> bool {
        tokens.into_iter().all(|token| match token {
            TokenTree::Group(group) => walk(group.stream()),
            TokenTree::Ident(ident) => {
                !["_", "impl", "dyn", "for"].iter().any(|word| ident == word)
            }
            _ => true,
        })
    }
    walk(lifetimes_static(quote!(#ty)))
}

#[cfg(test)]
mod tests {
    use quote::{format_ident, quote};
    use syn::parse_quote;

    use super::*;

    fn asked(ty: &Type) -> Vec<String> {
        let mut asked = Vec::new();
        spelled_types(ty, &mut asked);
        asked
            .into_iter()
            .map(|ty| quote!(#ty).to_string().replace(' ', ""))
            .collect()
    }

    #[test]
    fn every_type_an_answer_spells_is_asked() {
        let ty: Type = parse_quote!(Result<Json<Vec<secret::Model>>, HttpError>);
        assert_eq!(
            asked(&ty),
            [
                "Result<Json<Vec<secret::Model>>,HttpError>",
                "Json<Vec<secret::Model>>",
                "Vec<secret::Model>",
                "secret::Model",
                "HttpError",
            ]
        );
    }

    #[test]
    fn a_stream_asks_of_its_items() {
        let ty: Type = parse_quote!(impl Stream<Item = Result<secret::Model, E>> + Send);
        assert_eq!(
            asked(&ty),
            ["Result<secret::Model,E>", "secret::Model", "E"]
        );
    }

    #[test]
    fn a_type_naming_a_lifetime_is_asked_as_a_static_one() {
        let ty: Type = parse_quote!(Cow<'a, [secret::Model]>);
        assert_eq!(asked(&ty), ["Cow<'a,[secret::Model]>", "secret::Model"]);
        let probe = no_row_answered(&format_ident!("rows"), &[], &[&ty], &quote!(View));
        let probe = probe.to_string();
        assert!(
            probe.contains("Cow < 'static , [secret :: Model] > , View >"),
            "{probe}"
        );
        let ty: Type = parse_quote!(&'static str);
        assert_eq!(asked(&ty), ["str"]);
    }

    #[test]
    fn a_type_declaring_a_lifetime_of_its_own_is_asked_through_its_arguments() {
        let ty: Type = parse_quote!(Json<Tagged<Post, for<'a> fn(&'a str)>>);
        assert_eq!(asked(&ty), ["Post"]);
    }

    #[test]
    fn a_raw_method_name_names_its_probe() {
        let row: Type = parse_quote!(secret::Model);
        let probe =
            no_row_answered(&format_ident!("r#type"), &[], &[&row], &quote!(View)).to_string();
        assert!(probe.contains("__nestrs_no_row_type"), "{probe}");
    }

    #[test]
    fn nothing_to_ask_writes_nothing() {
        let unit: Type = parse_quote!(());
        assert!(no_row_answered(&format_ident!("ping"), &[], &[&unit], &quote!(View)).is_empty());
    }
}
