//! `#[column_type(String)]` — a type of the app's, stored as another.

use nest_rs_codegen::__private::{item_shape, last_segment_ident, takes_value, ungrouped_type};
use nest_rs_codegen::Refusals;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned as _;
use syn::{Fields, Item, ItemStruct, Type};

use crate::entity::underived;

pub(crate) fn column_type(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let (item, held) = declared(syn::parse2(input)?)?;
    let stored = syn::parse2::<Type>(args).map_err(|refused| {
        let takes = "the type its column holds, e.g. `#[column_type(String)]`";
        syn::Error::new(refused.span(), takes_value("column_type", None, takes))
    })?;
    let mut refusals = Refusals::default();
    let derived = ["Clone", "Debug", "Serialize", "Deserialize", "JsonSchema"];
    underived("column_type", &derived, &item.attrs, &mut refusals);
    refusals.finish()?;

    let ident = &item.ident;
    let name = ident.unraw().to_string();
    let at = Span::call_site().located_at(ident.span());
    let parsed = quote_spanned! {at=>
        <Self as ::nest_rs_database::__private::ParsedFrom<#stored>>::parsed(stored)
    };
    let field = Span::call_site().located_at(held.span());
    let converted = quote_spanned! {field=>
        <#held as ::nest_rs_database::__private::ConvertedInto<#stored>>::converted(self.0)
    };
    // An id's: every `Uuid` is one.
    let from = is_a_uuid(&stored).then(|| {
        let id = quote_spanned! {field=>
            ::nest_rs_database::__private::ConvertedInto::<#held>::converted(id)
        };
        quote! {
            impl ::core::convert::From<#stored> for #ident {
                fn from(id: #stored) -> Self {
                    Self(#id)
                }
            }
        }
    });
    let schemars = quote!(::nest_rs_core::__private::schemars);
    // Asked of a borrow, whose lifetime lets the bound fail where it is used: a `Secret`
    // has no schema.
    let said = quote!(<&#stored as #schemars::JsonSchema>);
    let graphql = cfg!(feature = "graphql").then(|| on_graphql(ident));
    Ok(quote! {
        #[derive(::core::clone::Clone)]
        #item

        // As what is stored, never as the field, which may be the text a `Secret` hides.
        impl ::core::fmt::Debug for #ident {
            fn fmt(&self, f: &mut ::core::fmt::Formatter<'_>) -> ::core::fmt::Result {
                let stored = <Self as ::nest_rs_database::__private::StoredAs>::store(
                    ::core::clone::Clone::clone(self),
                );
                f.debug_tuple(#name).field(&stored).finish()
            }
        }

        #from

        impl ::nest_rs_database::__private::StoredAs for #ident {
            type As = #stored;

            fn store(self) -> #stored {
                #converted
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

        impl #schemars::JsonSchema for #ident
        where
            for<'__said> &'__said #stored: #schemars::JsonSchema,
        {
            fn inline_schema() -> bool {
                #said::inline_schema()
            }

            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                #said::schema_name()
            }

            fn schema_id() -> ::std::borrow::Cow<'static, str> {
                #said::schema_id()
            }

            fn json_schema(generator: &mut #schemars::SchemaGenerator) -> #schemars::Schema {
                #said::json_schema(generator)
            }
        }

        #graphql
    })
}

/// `ident` as GraphQL answers it, by what it is stored as.
fn on_graphql(ident: &Ident) -> TokenStream {
    let root = quote!(::nest_rs_orm::__private::async_graphql);
    let on_graphql = quote!(::nest_rs_database::__private::StoredOnGraphql);
    let wire = quote!(<<Self as #on_graphql<'static>>::Wire as #root::OutputType>);
    quote! {
        impl #root::OutputType for #ident
        where
            for<'__said> Self: #on_graphql<'__said>,
        {
            fn type_name() -> ::std::borrow::Cow<'static, str> {
                #wire::type_name()
            }

            fn create_type_info(registry: &mut #root::registry::Registry) -> ::std::string::String {
                #wire::create_type_info(registry)
            }

            async fn resolve(
                &self,
                ctx: &#root::ContextSelectionSet<'_>,
                field: &#root::Positioned<#root::parser::types::Field>,
            ) -> #root::ServerResult<#root::Value> {
                let wire = <Self as #on_graphql<'static>>::on_graphql(self);
                #wire::resolve(&wire, ctx, field).await
            }
        }
    }
}

/// The struct a type of the app's is declared by and the type of its field, or the refusal
/// naming what was written.
fn declared(item: Item) -> syn::Result<(ItemStruct, Type)> {
    let shape = match &item {
        Item::Struct(item) if !item.generics.params.is_empty() => "a generic struct",
        Item::Struct(item) => match &item.fields {
            Fields::Unnamed(fields) if fields.unnamed.len() == 1 => {
                return Ok((item.clone(), fields.unnamed[0].ty.clone()));
            }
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
