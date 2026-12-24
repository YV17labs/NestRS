//! `#[column_type(String)]` — a type of the app's, stored as another.

use nest_rs_codegen::__private::{item_shape, last_segment_ident, takes_value, ungrouped_type};
use nest_rs_codegen::Refusals;
use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::{Fields, Item, ItemStruct, Type};

use crate::entity::underived;

pub(crate) fn column_type(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let item = declared(syn::parse2(input)?)?;
    let stored = syn::parse2::<Type>(args).map_err(|refused| {
        let takes = "the type its column holds, e.g. `#[column_type(String)]`";
        syn::Error::new(refused.span(), takes_value("column_type", None, takes))
    })?;
    let mut refusals = Refusals::default();
    let derived = ["Clone", "Debug", "Serialize", "Deserialize"];
    underived("column_type", &derived, &item.attrs, &mut refusals);
    refusals.finish()?;

    let ident = &item.ident;
    let at = Span::call_site().located_at(ident.span());
    let parsed = quote_spanned! {at=>
        <Self as ::nest_rs_database::__private::ParsedFrom<#stored>>::parsed(stored)
    };
    // An id's: every `Uuid` is one.
    let from = is_a_uuid(&stored).then(|| {
        quote! {
            impl ::core::convert::From<#stored> for #ident {
                fn from(id: #stored) -> Self {
                    Self(::core::convert::From::from(id))
                }
            }
        }
    });
    Ok(quote! {
        #[derive(::core::clone::Clone, ::core::fmt::Debug)]
        #item

        #from

        impl ::nest_rs_database::__private::StoredAs for #ident {
            type As = #stored;

            fn store(self) -> #stored {
                ::core::convert::From::from(self.0)
            }

            fn parse(stored: #stored) -> ::core::option::Option<Self> {
                #parsed
            }
        }

        impl ::nest_rs_core::__private::serde::Serialize for #ident {
            fn serialize<S: ::nest_rs_core::__private::serde::Serializer>(
                &self,
                serializer: S,
            ) -> ::core::result::Result<S::Ok, S::Error> {
                ::nest_rs_database::__private::serialize_stored(self, serializer)
            }
        }

        impl<'de> ::nest_rs_core::__private::serde::Deserialize<'de> for #ident {
            fn deserialize<D: ::nest_rs_core::__private::serde::Deserializer<'de>>(
                deserializer: D,
            ) -> ::core::result::Result<Self, D::Error> {
                ::nest_rs_database::__private::deserialize_stored(deserializer)
            }
        }
    })
}

/// The struct a type of the app's is declared by, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match &item {
        Item::Struct(item) if !item.generics.params.is_empty() => "a generic struct",
        Item::Struct(item) => match &item.fields {
            Fields::Unnamed(fields) if fields.unnamed.len() == 1 => return Ok(item.clone()),
            Fields::Unnamed(_) => "a tuple struct of none or several",
            Fields::Named(_) => "a struct with named fields",
            Fields::Unit => "a unit struct",
        },
        other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[column_type] applies to a tuple struct of one field, and this is {shape} (e.g. \
             `#[column_type(String)] pub struct Email(String);`)"
        ),
    ))
}

/// Whether `ty` is written `Uuid`, by whatever path: under an alias, the compiler asks for
/// the `TryFrom` it would for any other type.
fn is_a_uuid(ty: &Type) -> bool {
    matches!(ungrouped_type(ty), Type::Path(ty) if last_segment_ident(&ty.path) == "Uuid")
}
