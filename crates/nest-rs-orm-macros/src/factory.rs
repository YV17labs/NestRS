//! `#[factory(Post)]` — what makes rows of an entity, told what they say.

use nest_rs_codegen::__private::item_shape;
use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Fields, Item, ItemStruct, Path};

pub(crate) fn factory(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

/// What `#[factory(…)]` says.
struct FactoryArgs {
    entity: Path,
}

impl Parse for FactoryArgs {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.is_empty() {
            return Err(syn::Error::new(
                Span::call_site(),
                "#[factory] names the entity it makes rows of: `#[factory(Post)]`",
            ));
        }
        let entity = input.parse()?;
        Ok(Self { entity })
    }
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let item = declared(syn::parse2(input)?)?;
    let FactoryArgs { entity } = syn::parse2(args)?;
    let ItemStruct {
        attrs, vis, ident, ..
    } = &item;
    let name = ident.unraw().to_string();
    let doc = format!("A `{name}` told nothing yet.");
    // Where it is missing, or of another shape, the struct is what says so.
    let at = Span::call_site().located_at(ident.span());
    let definition = quote_spanned!(at=> Self::definition);
    Ok(quote! {
        #(#attrs)*
        #[must_use = "it makes nothing until `insert` or `insert_many`"]
        #vis struct #ident {
            told: ::nest_rs_orm::__private::Told<#entity>,
        }

        impl ::core::default::Default for #ident {
            fn default() -> Self {
                Self::new()
            }
        }

        impl #ident {
            #[doc = #doc]
            #vis fn new() -> Self {
                Self {
                    told: ::nest_rs_orm::__private::Told::new(#name),
                }
            }

            /// `what`, a column or a group whole, becomes `value` in every row, whatever the definition
            /// says of it.
            #vis fn set<V, S>(
                mut self,
                what: impl ::nest_rs_orm::__private::FactorySettable<#entity, V, S>,
                value: V,
            ) -> Self {
                what.tell(value, &mut self.told);
                self
            }

            /// `change` says what one row alone holds, by its place, counted from 0.
            #vis fn each(
                mut self,
                change: impl ::core::ops::FnMut(
                    ::nest_rs_database::__private::NewRow<#entity, ()>,
                    usize,
                ) -> ::nest_rs_database::__private::NewRow<#entity, ()>
                + ::core::marker::Send
                + 'static,
            ) -> Self {
                self.told.each(change);
                self
            }

            /// Make one row, and answer it.
            #vis async fn insert(
                self,
            ) -> ::core::result::Result<#entity, ::nest_rs_orm::__private::RepoError> {
                ::nest_rs_orm::__private::Factory::made_one(self).await
            }

            /// Make `count` rows, and answer them in their order.
            #vis async fn insert_many(
                self,
                count: usize,
            ) -> ::core::result::Result<
                ::std::vec::Vec<#entity>,
                ::nest_rs_orm::__private::RepoError,
            > {
                ::nest_rs_orm::__private::Factory::made(self, count).await
            }
        }

        impl ::nest_rs_orm::__private::Factory<#entity> for #ident {
            fn made(
                self,
                count: usize,
            ) -> ::nest_rs_orm::__private::BoxFuture<
                'static,
                ::core::result::Result<
                    ::std::vec::Vec<#entity>,
                    ::nest_rs_orm::__private::RepoError,
                >,
            > {
                ::std::boxed::Box::pin(async move {
                    let making = self.told.begin(count)?;
                    making
                        .insert(|_, fake| {
                            ::nest_rs_orm::__private::define::<#entity, _>(#definition, fake)
                        })
                        .await
                })
            }
        }
    })
}

/// The struct declared, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match item {
        Item::Struct(item) if !item.generics.params.is_empty() => {
            return Err(syn::Error::new_spanned(
                &item.generics,
                "#[factory] takes no generic parameter: a factory makes rows of one entity",
            ));
        }
        Item::Struct(item) if matches!(item.fields, Fields::Unit) => return Ok(item),
        Item::Struct(item) => {
            let ident = &item.ident;
            return Err(syn::Error::new_spanned(
                &item.fields,
                format!("#[factory] holds what it is told itself: write `pub struct {ident};`"),
            ));
        }
        ref other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[factory] applies to a struct with no field, and this is {shape} (e.g. \
             `#[factory(Post)] pub struct PostFactory;`, beside an `impl` whose `fn \
             definition(fake: &mut Fake) -> NewPost` says what a row is)"
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_no_plain_struct_is_refused_by_what_it_is() {
        for (item, why) in [
            (quote!(impl PostFactory {}), "this is an impl block"),
            (
                quote!(
                    enum PostFactory {
                        A,
                    }
                ),
                "this is an enum",
            ),
            (
                quote!(
                    struct PostFactory<T>;
                ),
                "no generic parameter",
            ),
            (
                quote!(
                    struct PostFactory();
                ),
                "write `pub struct PostFactory;`",
            ),
        ] {
            let refused = expand(quote!(Post), item)
                .expect_err("no factory")
                .to_string();
            assert!(refused.contains(why), "{refused}");
        }
    }
}
