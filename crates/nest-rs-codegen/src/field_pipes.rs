//! The pipes a field of an input names, `#[pipe(Trim)]`, run as the field is decoded: before its
//! rules, whatever the edge.

use proc_macro2::TokenStream;
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Attribute, ItemStruct, LitStr, parse_quote_spanned};

use crate::args::site;
use crate::attrs::{cfg_attrs, take_path_list};
use crate::held_rules::words;
use crate::refusals::Refusals;
use crate::ty::nth_generic_type;
use crate::ungrouped::ungrouped_type;

/// The words of serde's, on the struct or on a field, under which it never decodes the field. One
/// naming another decoder it refuses itself, beside the one written here.
const DECODED_NOWHERE: [&str; 4] = ["from", "try_from", "skip", "skip_deserializing"];

/// Take each `#[pipe(…)]` off the fields of `item`, a struct of named fields, and have serde decode
/// those fields through what this writes beside it, or refuse what no pipe would run on: `root`
/// names the module re-exporting `nest-rs-core`'s `Normalized` and `serde`. Nothing for an item
/// naming no pipe.
///
/// serde reads an absent `Option` as `None` only where it decodes the field itself, so one spelled
/// so is given serde's `default`, which its schema is told to leave out. `graphql` says that
/// async-graphql's `InputObject` is derived beneath, which decodes each field on its own.
pub fn field_pipes(
    decorator: &'static str,
    root: &TokenStream,
    item: &mut ItemStruct,
    graphql: bool,
) -> syn::Result<TokenStream> {
    let mut refusals = Refusals::default();
    let decorated = site(decorator, None);
    let generics = item.generics.clone();
    let (impl_generics, ty_generics, where_clause) = generics.split_for_impl();
    let (name, on_the_struct) = (&item.ident, &item.attrs);
    let this = ty_generics.as_turbofish();
    let mut decoded = Vec::new();
    for field in &mut item.fields {
        let written = field.attrs.iter().find(|attr| attr.path().is_ident("pipe"));
        let Some(written) = written.cloned() else {
            continue;
        };
        let Some(pipes) = refusals.handle(take_path_list(&mut field.attrs, "pipe")) else {
            continue;
        };
        let ty = &field.ty;
        let said = |word: &str| says(on_the_struct, word) || says(&field.attrs, word);
        let refused = if pipes.is_empty() {
            Some("#[pipe] names no pipe: name one, `#[pipe(Trim)]`, or take it off".to_owned())
        } else {
            let word = DECODED_NOWHERE.iter().find(|word| said(word));
            word.map(|word| {
                format!(
                    "{decorated}: a pipe runs as serde decodes the field, and under `{word}` it \
                     never does: take one of the two off"
                )
            })
        };
        if let Some(why) = refused {
            refusals.push(syn::Error::new_spanned(&written, why));
            continue;
        }
        let Some(ident) = &field.ident else { continue };
        let at = written.span();
        let cfgs = cfg_attrs(&field.attrs);
        let decode = format_ident!("__nestrs_decode_{}", ident.unraw());
        let normalize = format_ident!("__nestrs_normalize_{}", ident.unraw());
        let runs = pipes.iter().map(|pipe| {
            quote_spanned!(pipe.span()=> <#ty as #root::Normalized<_, #pipe>>::normalized(value);)
        });
        decoded.push(quote_spanned! {at=>
            #(#cfgs)*
            fn #normalize(value: &mut #ty) {
                #(#runs)*
            }

            #(#cfgs)*
            fn #decode<'de, __D: #root::serde::Deserializer<'de>>(
                from: __D,
            ) -> ::core::result::Result<#ty, __D::Error> {
                let mut value = <#ty as #root::serde::Deserialize<'de>>::deserialize(from)?;
                Self::#normalize(&mut value);
                ::core::result::Result::Ok(value)
            }
        });
        // Through the struct: `reroot` rewrites no root in a field's string.
        let decode = LitStr::new(&quote!(#name #this::#decode).to_string(), at);
        let mut read = vec![quote!(serde(deserialize_with = #decode))];
        if nth_generic_type(ungrouped_type(ty), "Option", 0).is_some() && !said("default") {
            read.extend([quote!(serde(default)), quote!(schemars(!default))]);
        }
        if graphql {
            read.push(quote!(graphql(process_with = Self::#normalize)));
        }
        let read = read.iter().map(|read| parse_quote_spanned!(at=> #[#read]));
        field.attrs.extend(read);
    }
    refusals.finish()?;
    if decoded.is_empty() {
        return Ok(TokenStream::new());
    }
    Ok(quote! {
        impl #impl_generics #name #ty_generics #where_clause {
            #(#decoded)*
        }
    })
}

/// Whether the `#[serde(…)]` among `attrs` say `word`.
fn says(attrs: &[Attribute], word: &str) -> bool {
    let said = words(attrs, "serde");
    said.iter().any(|said| said.path().is_ident(word))
}
