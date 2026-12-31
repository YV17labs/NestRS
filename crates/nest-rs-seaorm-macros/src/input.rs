//! Emit `Create<Name>` / `Update<Name>` from `#[expose(input(...))]`
//! fields. `validate(...)` bodies are re-emitted as `#[validate(...)]`, each rule
//! given its sentence, so every edge decoding one, and a service validating one it built, enforce
//! the same rules, and `pipe(...)` as `#[pipe(...)]`. An id is carried as its wire row reads it,
//! `WireId`, GraphQL's `ID`, a UUID of any version: it names another row, or a key another system
//! drew (`.claude/decisions/a-column-reads-in-one-type.md`).

use nest_rs_codegen::__private::{field_pipes, held_rules, nth_generic_type};
use proc_macro2::TokenStream as TokenStream2;
use quote::{ToTokens, quote};
use syn::{ItemStruct, parse_quote};

use crate::attr::{
    ResourceField, ResourceModel, graphql_crate_attr, graphql_object_derive, is_uuid,
};

/// Whether `field` holds an id, bare or in an `Option`: an input carries it as
/// `WireId`, which the setters turn back into the column's `Uuid`.
pub(crate) fn carries_an_id(field: &ResourceField) -> bool {
    is_uuid(nth_generic_type(&field.ty, "Option", 0).unwrap_or(&field.ty))
}

pub(crate) fn emit(model: &ResourceModel) -> TokenStream2 {
    let create = input_struct(&model.create_ident, model, |f| f.in_create);
    let update = input_struct(&model.update_ident, model, |f| f.in_update);
    let messages = model.fields.iter().map(|field| &field.messages);
    quote! {
        #create
        #update
        #(#messages)*
    }
}

fn input_struct(
    name: &syn::Ident,
    model: &ResourceModel,
    include: impl Fn(&ResourceField) -> bool,
) -> TokenStream2 {
    let fields: Vec<_> = model.fields.iter().filter(|f| include(f)).collect();
    if fields.is_empty() {
        return quote! {};
    }

    let decls = fields.iter().map(|f| {
        let name = &f.ident;
        let pipe = f.pipe.iter().map(|listed| quote! { #[pipe(#listed)] });
        let validate = f.validate.iter().map(|body| quote! { #[validate(#body)] });
        let id = quote! { ::nest_rs_seaorm::__private::WireId };
        let ty = if !carries_an_id(f) {
            f.ty.to_token_stream()
        } else if nth_generic_type(&f.ty, "Option", 0).is_some() {
            quote! { ::core::option::Option<#id> }
        } else {
            id
        };
        quote! {
            #(#pipe)*
            #(#validate)*
            pub #name: #ty
        }
    });

    let graphql_derives = graphql_object_derive(model, "InputObject");
    let graphql_crate = graphql_crate_attr(model);

    let mut item: ItemStruct = parse_quote! {
        pub struct #name {
            #(#decls),*
        }
    };
    let root = quote!(::nest_rs_seaorm::__private);
    let pipes = field_pipes("expose", &root, &mut item, model.graphql)
        .unwrap_or_else(syn::Error::into_compile_error);
    let validate =
        held_rules("expose", &root, &mut item).unwrap_or_else(syn::Error::into_compile_error);

    quote! {
        #[derive(
            ::core::fmt::Debug,
            ::core::clone::Clone,
            ::nest_rs_seaorm::__private::serde::Deserialize,
            #graphql_derives
            ::nest_rs_seaorm::__private::validator::Validate,
            ::nest_rs_seaorm::__private::schemars::JsonSchema,
        )]
        #[serde(crate = "::nest_rs_seaorm::__private::serde")]
        #[validate(crate = #root::validator, context = #root::rules::NoContext)]
        #[schemars(crate = "::nest_rs_seaorm::__private::schemars")]
        #graphql_crate
        #item

        #pipes

        #validate
    }
}
