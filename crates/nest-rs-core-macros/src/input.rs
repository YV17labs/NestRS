//! `#[input]` — the wire-DTO shorthand: `Serialize`, `Deserialize`, `Validate`
//! and `JsonSchema` routed through `nest_rs_core`, plus
//! `#[serde(deny_unknown_fields)]`.

use nest_rs_codegen::__private::{
    field_pipes, held_rules, item_shape, last_segment_ident, no_input_object, worded_rules,
};
use proc_macro::TokenStream;
use proc_macro2::TokenStream as TokenStream2;
use quote::quote;
use syn::punctuated::Punctuated;
use syn::{Attribute, Item, Meta, Path, Token};

pub(crate) fn input(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args.into(), input.into()).into()
}

/// The limit is `validator`'s: its `Validate` derive takes only a struct with
/// named fields; the other three derives accept an enum.
fn refuse_shape(item: &impl quote::ToTokens, shape: &str) -> syn::Error {
    syn::Error::new_spanned(
        item,
        format!(
            "#[input] takes a struct with named fields, and this is {shape}. \
             `#[input]` bundles `validator::Validate`, whose derive supports only \
             that shape (`Serialize`, `Deserialize` and `JsonSchema` do not mind). \
             An enum of unit variants takes `#[wire_enum]`; for a tagged union, put \
             `#[input]` on each variant's payload struct, derive the wire traits on \
             the enum itself and implement `nest_rs::pipes::validator::Validate` on \
             it, each variant answering its payload's `validate()`, since an edge \
             runs only the rules an argument's type declares; for a newtype, give \
             the field a name.",
        ),
    )
}

/// Over `proc_macro2` tokens so a unit test can call it: a `proc_macro::TokenStream`
/// cannot be built outside a real macro expansion.
fn expand(args: TokenStream2, input: TokenStream2) -> TokenStream2 {
    if !args.is_empty() {
        return syn::Error::new(
            proc_macro2::Span::call_site(),
            "#[input] takes no arguments",
        )
        .to_compile_error();
    }

    let item = match syn::parse2::<Item>(input) {
        Ok(item) => item,
        Err(err) => return err.to_compile_error(),
    };
    let Item::Struct(mut item) = item else {
        let shape = item_shape(&item).unwrap_or("not a struct");
        return refuse_shape(&item, shape).to_compile_error();
    };
    // Left to `validator`, a tuple struct is refused at a `#[derive(...)]` line
    // the developer never wrote, with no mention of `#[input]`.
    if !matches!(item.fields, syn::Fields::Named(_)) {
        let shape = match item.fields {
            syn::Fields::Unnamed(_) => "a tuple struct",
            _ => "a unit struct",
        };
        return refuse_shape(&item, shape).to_compile_error();
    }

    let root = quote!(::nest_rs_core::__private);
    let mut messages = TokenStream2::new();
    let attrs = item.fields.iter_mut().flat_map(|field| &mut field.attrs);
    for attr in attrs.chain(&mut item.attrs) {
        if let Meta::List(list) = &mut attr.meta
            && list.path.is_ident("validate")
        {
            match worded_rules(list.tokens.clone()) {
                Ok((rules, items)) => {
                    list.tokens = rules;
                    messages.extend(items);
                }
                Err(error) => return error.into_compile_error(),
            }
        }
    }

    let graphql = derives_input_object(&item.attrs);
    let mut pipes = match field_pipes("input", &root, &mut item, graphql) {
        Ok(pipes) => pipes,
        Err(error) => return error.into_compile_error(),
    };
    if !pipes.is_empty() && !graphql {
        pipes.extend(no_input_object(&item));
    }
    let validate = match held_rules("input", &root, &mut item) {
        Ok(validate) => validate,
        Err(error) => return error.into_compile_error(),
    };

    // A derive expands against the call site's prelude: without each `crate = `
    // override it emits `::serde::` and the DTO's crate must declare serde.
    quote! {
        #[derive(
            ::nest_rs_core::__private::serde::Serialize,
            ::nest_rs_core::__private::serde::Deserialize,
            ::nest_rs_core::__private::validator::Validate,
            ::nest_rs_core::__private::schemars::JsonSchema,
        )]
        #[serde(crate = "::nest_rs_core::__private::serde", deny_unknown_fields)]
        #[validate(
            crate = ::nest_rs_core::__private::validator,
            context = ::nest_rs_core::__private::rules::NoContext
        )]
        #[schemars(crate = "::nest_rs_core::__private::schemars")]
        #item

        #pipes

        #validate

        #messages
    }
}

/// Whether a `#[derive(…)]` beneath the decorator names async-graphql's `InputObject`.
fn derives_input_object(attrs: &[Attribute]) -> bool {
    let derives = attrs.iter().filter(|attr| attr.path().is_ident("derive"));
    derives
        .filter_map(|attr| {
            attr.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated)
                .ok()
        })
        .flatten()
        .any(|derive| last_segment_ident(&derive) == "InputObject")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_expansion_rejects_what_it_cannot_shorten() {
        for (item, named) in [
            (quote! { enum Wire { A } }, "this is an enum"),
            (quote! { union U { a: u32 } }, "this is a union"),
            (quote! { struct Slug(String); }, "this is a tuple struct"),
            (quote! { struct Marker; }, "this is a unit struct"),
        ] {
            let refused = expand(TokenStream2::new(), item).to_string();
            assert!(
                refused.contains("struct with named fields"),
                "the sentence states the shape it takes: {refused}"
            );
            assert!(
                refused.contains("validator::Validate"),
                "the sentence names the derive whose limit this is: {refused}"
            );
            assert!(
                refused.contains(named),
                "the sentence names the shape written: {refused}"
            );
        }

        let with_args = expand(quote! { extra }, quote! { struct S {} }).to_string();
        assert!(with_args.contains("takes no arguments"), "{with_args}");
    }

    #[test]
    fn the_refusal_tells_a_tagged_union_to_declare_its_own_rules() {
        let refused = expand(
            TokenStream2::new(),
            quote! { enum Command { Create(CreatePost) } },
        )
        .to_string();
        assert!(
            refused.contains("implement `nest_rs::pipes::validator::Validate` on it"),
            "the sentence says who validates a tagged union: {refused}"
        );
        assert!(
            refused.contains("an edge runs only the rules an argument's type declares"),
            "the sentence says why: {refused}"
        );
    }
}
