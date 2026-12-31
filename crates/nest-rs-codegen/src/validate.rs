//! The check every edge's tail runs on an argument it decoded, once its guards
//! and class gate admitted the caller, and a generated `Validate` on what each field holds.

use std::collections::HashSet;

use proc_macro2::{TokenStream, TokenTree};
use quote::{ToTokens, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{GenericArgument, PathArguments, Type};

use crate::inject::names_a_parameter;
use crate::ty::nth_generic_type;

/// A `Result<(), nest_rs_pipes::PipeError>` expression over `argument`, a
/// reference to a decoded argument of the concrete type `ty`: the rules of every
/// value the argument carries run, through the shapes `nest-rs-core`'s `rules`
/// module reaches, and a type held to none compiles to nothing. Each edge
/// renders the error as its own.
///
/// `edge` is the edge crate's root (`::nest_rs_http`), whose `__private`
/// re-exports what this names, so a crate writing a decorator needs no
/// dependency of its own on `nest-rs-pipes`.
pub fn validate_argument(edge: &TokenStream, ty: &Type, argument: &TokenStream) -> TokenStream {
    let rules = quote!(#edge::__private::rules);
    let run = run_rules(&rules, ty, argument, &HashSet::new());
    quote! {{
        use #rules::{DeclaresNone as _, HeldRun as _};
        #run.map_err(#edge::__private::PipeError::from)
    }}
}

/// The rules of every value that `value`, a reference to one of `ty`, carries, or a compile error
/// where nothing would run some: `rules` names `nest-rs-core`'s module, whose `HeldRun` and
/// `DeclaresNone` are in scope, and `consts` the constant parameters in scope of `ty`.
pub(crate) fn run_rules(
    rules: &TokenStream,
    ty: &Type,
    value: &TokenStream,
    consts: &HashSet<String>,
) -> TokenStream {
    let mut inside = Vec::new();
    written_inside(ty, false, &mut inside);
    let declared = any_declares(rules, inside.into_iter().map(|(ty, _)| ty), consts);
    let passed = any_declares(rules, passed_by(ty), consts);
    // Every token but `value`'s and the constants' at the type, which a refusal then points at.
    let at = ty.span();
    let path = rules.clone().into_iter().map(|mut token| {
        token.set_span(at);
        token
    });
    let path: TokenStream = path.collect();
    quote_spanned! {at=>
        match #value {
            held => (&#path::HeldRules::<_, { #declared }, { #passed }>(held)).__nestrs_run(),
        }
    }
}

/// Whether `ty`, or a type written inside it, declares rules, as a constant.
pub(crate) fn any_declared(
    rules: &TokenStream,
    ty: &Type,
    consts: &HashSet<String>,
) -> TokenStream {
    let mut written = vec![(ty, false)];
    written_inside(ty, false, &mut written);
    any_declares(rules, written.into_iter().map(|(ty, _)| ty), consts)
}

/// Each type written inside `ty` where `Rules` passes by.
pub(crate) fn passed_by(ty: &Type) -> impl Iterator<Item = &Type> {
    let mut inside = Vec::new();
    written_inside(ty, false, &mut inside);
    let inside = inside.into_iter();
    inside.filter_map(|(ty, passed)| passed.then_some(ty))
}

/// Each type written inside `ty`, and whether `Rules` passes it by: a map's key and a `Result`'s
/// `Err`, or a type inside one. A function's and a trait object's hold no value.
fn written_inside<'a>(ty: &'a Type, passed: bool, into: &mut Vec<(&'a Type, bool)>) {
    let mut push = |held: &'a Type, passed: bool| {
        into.push((held, passed));
        written_inside(held, passed, into);
    };
    match ty {
        Type::Array(array) => push(&array.elem, passed),
        Type::Slice(slice) => push(&slice.elem, passed),
        Type::Reference(reference) => push(&reference.elem, passed),
        // Of a macro's `$ty`, or written for the eye: the type itself.
        Type::Group(group) => push(&group.elem, passed),
        Type::Paren(paren) => push(&paren.elem, passed),
        Type::Tuple(tuple) => tuple.elems.iter().for_each(|held| push(held, passed)),
        Type::Path(path) => {
            let by = [("HashMap", 0), ("BTreeMap", 0), ("Result", 1)];
            let mut by = by
                .iter()
                .filter_map(|(name, at)| nth_generic_type(ty, name, *at));
            let by = by.next();
            for segment in &path.path.segments {
                let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
                    continue;
                };
                for argument in &arguments.args {
                    if let GenericArgument::Type(held) = argument {
                        let here = by.is_some_and(|by| std::ptr::eq(by, held));
                        push(held, passed || here);
                    }
                }
            }
        }
        _ => {}
    }
}

/// Whether one of `written` declares rules. A constant names no parameter in scope and no lifetime
/// but `'static`: a type naming one of `parameters`, `Self` or a lifetime of its own is not asked,
/// the types inside it are; `Self` alone is the struct this is written for, which declares some.
pub(crate) fn any_declares<'a>(
    rules: &TokenStream,
    written: impl Iterator<Item = &'a Type>,
    parameters: &HashSet<String>,
) -> TokenStream {
    let mut opaque = parameters.clone();
    opaque.extend(["Self", "for"].map(str::to_owned));
    let asked = written.filter_map(|ty| {
        let tokens = ty.to_token_stream();
        if tokens.to_string() == "Self" {
            return Some(quote!(true));
        }
        (!names_a_parameter(tokens.clone(), &opaque)).then(|| {
            let ty = everlasting(tokens);
            quote!(#rules::Declares::<#ty>::__NESTRS_RULES)
        })
    });
    let asked: Vec<_> = asked.collect();
    if asked.is_empty() {
        return quote!(false);
    }
    quote!(#(#asked)||*)
}

/// `tokens`, each lifetime they name written `'static`.
fn everlasting(tokens: TokenStream) -> TokenStream {
    let mut named = false;
    let tokens = tokens.into_iter().map(|token| match token {
        TokenTree::Punct(tick) if tick.as_char() == '\'' => {
            named = true;
            TokenTree::Punct(tick)
        }
        TokenTree::Ident(ident) if std::mem::take(&mut named) => {
            TokenTree::Ident(proc_macro2::Ident::new("static", ident.span()))
        }
        TokenTree::Group(group) => {
            let mut held = proc_macro2::Group::new(group.delimiter(), everlasting(group.stream()));
            held.set_span(group.span());
            TokenTree::Group(held)
        }
        token => token,
    });
    tokens.collect()
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn the_check_reads_the_argument_through_the_edges_rules() {
        let edge = quote!(::nest_rs_http);
        let emitted = validate_argument(&edge, &parse_quote!(Json<Note>), &quote!(&body));
        let emitted = emitted.to_string();
        for named in [
            "use :: nest_rs_http :: __private :: rules :: { DeclaresNone as _ , HeldRun as _ }",
            "rules :: Declares :: < Note > :: __NESTRS_RULES } , { false } > (held)",
            "PipeError :: from",
        ] {
            assert!(emitted.contains(named), "`{named}`: {emitted}");
        }
    }

    /// What `ty` is asked: each type inside it, then each that is passed by.
    fn asked(ty: Type) -> [String; 2] {
        let run = run_rules(
            &quote!(r),
            &ty,
            &quote!(v),
            &HashSet::from(["N".to_owned()]),
        );
        let run = run.to_string().replace(' ', "");
        let (_, run) = run.split_once("HeldRules").expect("the probe");
        let run = run
            .replace("r::Declares::<", "")
            .replace(">::__NESTRS_RULES", "");
        let (declared, passed) = run.split_once("},{").expect("two constants");
        let declared = declared.split_once('{').expect("the first").1;
        [declared, passed.split_once('}').expect("the second").0].map(str::to_owned)
    }

    #[test]
    fn each_type_written_inside_another_is_asked_and_the_outermost_is_not() {
        for (ty, declared, passed) in [
            (parse_quote!(String), "false", "false"),
            (
                parse_quote!(Vec<(Date, Address)>),
                "(Date,Address)||Date||Address",
                "false",
            ),
            (
                parse_quote!(HashMap<(u8, City), Address>),
                "(u8,City)||u8||City||Address",
                "(u8,City)||u8||City",
            ),
            (
                parse_quote!(Result<Address, Refused>),
                "Address||Refused",
                "Refused",
            ),
            (
                parse_quote!(IndexMap<City, Address>),
                "City||Address",
                "false",
            ),
            (
                parse_quote!(Cow<'a, [&'a Address]>),
                "[&'staticAddress]||&'staticAddress||Address",
                "false",
            ),
            (parse_quote!(Option<Box<Self>>), "true", "false"),
            (parse_quote!(Vec<Grid<N, Address>>), "Address", "false"),
            (
                parse_quote!(Box<dyn for<'a> Fn(&'a Address)>),
                "false",
                "false",
            ),
        ] {
            assert_eq!(asked(ty), [declared, passed]);
        }
    }
}
