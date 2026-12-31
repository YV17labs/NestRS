//! `#[factory(Post, author = UserFactory)]` — what makes rows of an entity, and those they point to.

use nest_rs_codegen::__private::item_shape;
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::spanned::Spanned as _;
use syn::{Fields, Ident, Item, ItemStruct, Path, Token};

pub(crate) fn factory(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

/// How many parents a definition reads at most.
const MOST: usize = 6;

/// What `#[factory(…)]` says.
struct FactoryArgs {
    entity: Path,
    parents: Vec<Parent>,
}

/// `author = UserFactory`: a relation, and what makes the row it points to.
struct Parent {
    relation: Ident,
    factory: Path,
}

impl Parse for Parent {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let relation = input.call(Ident::parse_any)?;
        input.parse::<Token![=]>()?;
        let factory = input.parse()?;
        Ok(Self { relation, factory })
    }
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
        let mut parents: Vec<Parent> = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![,]>()?;
            if input.is_empty() {
                break;
            }
            let parent: Parent = input.parse()?;
            let Parent { relation, .. } = &parent;
            let why = if parents.iter().any(|named| named.relation == *relation) {
                format!("`{relation}` is named twice: a relation has one factory")
            } else if parents.len() == MOST {
                format!("#[factory] names {MOST} parents at most: give this one by `.set`")
            } else {
                parents.push(parent);
                continue;
            };
            return Err(syn::Error::new(relation.span(), why));
        }
        Ok(Self { entity, parents })
    }
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let item = declared(syn::parse2(input)?)?;
    let FactoryArgs { entity, parents } = syn::parse2(args)?;
    let ItemStruct {
        attrs, vis, ident, ..
    } = &item;
    let name = ident.unraw().to_string();
    let doc = format!("A `{name}` told nothing yet.");
    // Where it is missing, or of another shape, the struct is what says so.
    let at = Span::call_site().located_at(ident.span());
    let definition = quote_spanned!(at=> Self::definition);
    let relations: Vec<&Ident> = parents.iter().map(|parent| &parent.relation).collect();
    let rows = (0..parents.len()).map(|place| format_ident!("parents_{place}"));
    let rows: Vec<Ident> = rows.collect();
    let made = parents.iter().zip(&rows).map(|(parent, rows)| {
        let Parent { relation, factory } = parent;
        let at = Span::call_site().located_at(factory.span());
        quote_spanned!(at=>
            let #rows = making.parents(#entity::#relation, #factory::new).await?;
        )
    });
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

            /// `what` becomes `value` in every row, whatever the definition says of it: a column, a
            /// group whole, or a relation, to the row it points to or to the factory that makes it.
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

            /// Each `T` its rows and their parents point to is one of `rows`, in turn.
            #vis fn among<T: ::nest_rs_database::__private::Entity + ::core::clone::Clone>(
                mut self,
                rows: &[T],
            ) -> Self {
                self.told.among(rows);
                self
            }

            /// Make one row, and answer it.
            #vis async fn insert(
                self,
            ) -> ::core::result::Result<#entity, ::nest_rs_orm::__private::RepoError> {
                ::nest_rs_orm::__private::make_one(self).await
            }

            /// Make `count` rows, and answer them in their order.
            #vis async fn insert_many(
                self,
                count: usize,
            ) -> ::core::result::Result<
                ::std::vec::Vec<#entity>,
                ::nest_rs_orm::__private::RepoError,
            > {
                ::nest_rs_orm::__private::make(self, count).await
            }
        }

        impl ::nest_rs_orm::__private::Factory<#entity> for #ident {
            fn told(&self) -> &::nest_rs_orm::__private::Told<#entity> {
                &self.told
            }

            fn made<'g>(
                self,
                count: usize,
                graph: &'g mut ::nest_rs_orm::__private::Graph,
            ) -> ::nest_rs_orm::__private::BoxFuture<
                'g,
                ::core::result::Result<
                    ::std::vec::Vec<#entity>,
                    ::nest_rs_orm::__private::RepoError,
                >,
            > {
                ::std::boxed::Box::pin(async move {
                    let ::core::option::Option::Some(mut making) = self.told.begin(count, graph)?
                    else {
                        return ::core::result::Result::Ok(::std::vec::Vec::new());
                    };
                    // What is said of one tells whose the others are.
                    #(making.find(#entity::#relations).await?;)*
                    #(#made)*
                    making
                        .insert(|place, fake| {
                            let _ = place;
                            ::nest_rs_orm::__private::define::<#entity, _, _>(
                                #definition,
                                fake,
                                (#(#rows.at(place),)*),
                            )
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

    #[test]
    fn a_parent_is_named_once_and_six_are_at_most() {
        let refused = |args| {
            let factory = quote!(
                struct PostFactory;
            );
            expand(args, factory).expect_err("no factory").to_string()
        };
        let twice = refused(quote!(Post, author = UserFactory, author = UserFactory));
        assert_eq!(twice, "`author` is named twice: a relation has one factory");
        let seven = refused(quote!(
            Post,
            a = F,
            b = F,
            c = F,
            d = F,
            e = F,
            f = F,
            g = F
        ));
        assert_eq!(
            seven,
            "#[factory] names 6 parents at most: give this one by `.set`"
        );
    }
}
