//! `#[crud]` — synthesise the standard resolver operations the developer did
//! not hand-write, each delegating to the entity's `CrudService` and typed off
//! it, then re-emit under `#[operations]`.

use nest_rs_codegen::__private::pair;
use std::collections::HashSet;

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{format_ident, quote, quote_spanned};
use syn::{ImplItem, ItemImpl, Type, parse_quote};

use nest_rs_codegen::__private::{
    CHECKED_BY_CRUD, CrudOp, CrudTypes, Paginate, cfg_attrs, impl_self_ident, parse_crud_args,
    unit_of_work_required,
};

use crate::resolver::resolver_host;

pub(crate) fn entry(args: TokenStream, input: TokenStream) -> TokenStream {
    let item = match pair::GRAPHQL.parse_operations(input.into()) {
        Ok(item) => item,
        Err(err) => return err.to_compile_error().into(),
    };
    match crud(TokenStream2::from(args), item) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn crud(args: TokenStream2, mut item: ItemImpl) -> syn::Result<TokenStream2> {
    let mut cfg = parse_crud_args(args)?;
    let api_refused = cfg
        .take_api()
        .map(|written| api_refusal(&item.self_ty, written));
    let existing: HashSet<String> = item
        .items
        .iter()
        .filter_map(|it| match it {
            ImplItem::Fn(f) => Some(f.sig.ident.to_string()),
            _ => None,
        })
        .collect();

    let host = impl_self_ident(&item.self_ty, "#[crud]")?;
    let method = |op: CrudOp| cfg.resolver_method(op, &host);
    let ops = cfg.generated_ops(&existing, method)?;
    cfg.refuse_unread_nouns(|op| cfg.selects(op))?;
    let edge = resolver_host(&item.self_ty);
    let CrudTypes {
        service,
        entity,
        output,
        create,
        update,
        aliases,
    } = cfg.types(
        &host,
        &item.self_ty,
        &quote!(#edge::SERVES_ROUTES as usize),
        ops,
    );
    let list_op = format_ident!("{}", method(CrudOp::List));
    let get_op = format_ident!("{}", method(CrudOp::Get));
    let create_op = format_ident!("{}", method(CrudOp::Create));
    let update_op = format_ident!("{}", method(CrudOp::Update));
    let delete_op = format_ident!("{}", method(CrudOp::Delete));

    let parse_id: TokenStream2 = quote! {
        let __id = ::nest_rs_seaorm::graphql::parse_id(&id)?;
    };
    let crud_error: TokenStream2 = quote! {
        ::nest_rs_seaorm::__private::graphql_crud_error
    };
    let forbidden: TokenStream2 = quote! {
        ::nest_rs_authz::graphql::forbidden()
    };

    let mut generated: Vec<ImplItem> = Vec::new();

    if ops.list {
        let list_method: ImplItem = match cfg.paginate {
            Paginate::Cursor => parse_quote! {
                #[query]
                #[authorize(::nest_rs_authz::Read, #entity)]
                async fn #list_op(
                    &self,
                    first: ::core::option::Option<u64>,
                    after: ::core::option::Option<::std::string::String>,
                ) -> ::nest_rs_graphql::async_graphql::Result<::std::vec::Vec<#output>> {
                    let __after = ::nest_rs_seaorm::__private::graphql_page_cursor(
                        ::core::option::Option::as_deref(&after),
                    )?;
                    let __page = ::nest_rs_seaorm::CrudService::page(
                        #service(self),
                        ::core::option::Option::unwrap_or(
                            first,
                            ::nest_rs_seaorm::DEFAULT_PAGE_SIZE,
                        ),
                        __after,
                    )
                    .await
                    .map_err(#crud_error)?;
                    ::core::result::Result::Ok(
                        __page.items.iter().map(<#output>::from).collect(),
                    )
                }
            },
            Paginate::None => parse_quote! {
                #[query]
                #[authorize(::nest_rs_authz::Read, #entity)]
                async fn #list_op(
                    &self,
                ) -> ::nest_rs_graphql::async_graphql::Result<::std::vec::Vec<#output>> {
                    let __rows = ::nest_rs_seaorm::CrudService::list(#service(self))
                        .await
                        .map_err(#crud_error)?;
                    ::core::result::Result::Ok(__rows.iter().map(<#output>::from).collect())
                }
            },
        };
        generated.push(list_method);
    }

    if ops.get {
        generated.push(parse_quote! {
            #[query]
            #[authorize(::nest_rs_authz::Read, #entity)]
            async fn #get_op(
                &self,
                id: ::nest_rs_graphql::async_graphql::ID,
            ) -> ::nest_rs_graphql::async_graphql::Result<::core::option::Option<#output>> {
                #parse_id
                match ::nest_rs_seaorm::CrudService::access(
                    #service(self),
                    ::nest_rs_authz::Action::Read,
                    __id,
                )
                .await
                .map_err(#crud_error)?
                {
                    ::nest_rs_seaorm::Access::Found(__m) => ::core::result::Result::Ok(
                        ::core::option::Option::Some(<#output>::from(&__m)),
                    ),
                    ::nest_rs_seaorm::Access::Denied => ::core::result::Result::Err(#forbidden),
                    ::nest_rs_seaorm::Access::Missing => {
                        ::core::result::Result::Ok(::core::option::Option::None)
                    }
                }
            }
        });
    }

    if ops.create {
        generated.push(parse_quote! {
            #[mutation]
            #[authorize(::nest_rs_authz::Create, #entity)]
            async fn #create_op(
                &self,
                input: #create,
            ) -> ::nest_rs_graphql::async_graphql::Result<#output> {
                let __row = ::nest_rs_seaorm::Creatable::create(#service(self), input)
                    .await
                    .map_err(::nest_rs_seaorm::__private::graphql_crud_write_error::<#entity>(
                        <#create as ::nest_rs_seaorm::CreateModel<#entity>>::field_for,
                    ))?;
                ::core::result::Result::Ok(<#output>::from(&__row))
            }
        });
    }

    if ops.update {
        generated.push(parse_quote! {
            #[mutation]
            #[authorize(::nest_rs_authz::Update, #entity)]
            async fn #update_op(
                &self,
                id: ::nest_rs_graphql::async_graphql::ID,
                input: #update,
            ) -> ::nest_rs_graphql::async_graphql::Result<::core::option::Option<#output>> {
                #parse_id
                match ::nest_rs_seaorm::CrudService::access(
                    #service(self),
                    ::nest_rs_authz::Action::Update,
                    __id,
                )
                .await
                .map_err(#crud_error)?
                {
                    ::nest_rs_seaorm::Access::Found(__m) => {
                        let __row = ::nest_rs_seaorm::Updatable::update(
                            #service(self),
                            __m,
                            input,
                        )
                        .await
                        .map_err(::nest_rs_seaorm::__private::graphql_crud_write_error::<#entity>(
                            <#update as ::nest_rs_seaorm::UpdateModel<#entity>>::field_for,
                        ))?;
                        ::core::result::Result::Ok(::core::option::Option::Some(
                            <#output>::from(&__row),
                        ))
                    }
                    ::nest_rs_seaorm::Access::Denied => ::core::result::Result::Err(#forbidden),
                    ::nest_rs_seaorm::Access::Missing => {
                        ::core::result::Result::Ok(::core::option::Option::None)
                    }
                }
            }
        });
    }

    if ops.delete {
        generated.push(parse_quote! {
            #[mutation]
            #[authorize(::nest_rs_authz::Delete, #entity)]
            async fn #delete_op(
                &self,
                id: ::nest_rs_graphql::async_graphql::ID,
            ) -> ::nest_rs_graphql::async_graphql::Result<bool> {
                #parse_id
                match ::nest_rs_seaorm::CrudService::access(
                    #service(self),
                    ::nest_rs_authz::Action::Delete,
                    __id,
                )
                .await
                .map_err(#crud_error)?
                {
                    ::nest_rs_seaorm::Access::Found(__m) => {
                        ::nest_rs_seaorm::Deletable::delete(#service(self), __m)
                            .await
                            .map_err(#crud_error)?;
                        ::core::result::Result::Ok(true)
                    }
                    ::nest_rs_seaorm::Access::Denied => ::core::result::Result::Err(#forbidden),
                    ::nest_rs_seaorm::Access::Missing => ::core::result::Result::Ok(false),
                }
            }
        });
    }

    generated.append(&mut item.items);
    item.items = generated;
    let unit_of_work = unit_of_work_required(&item.self_ty, &cfg_attrs(&item.attrs));

    let checked = proc_macro2::Ident::new(CHECKED_BY_CRUD, proc_macro2::Span::call_site());
    Ok(quote! {
        #aliases

        #[::nest_rs_graphql::operations(#checked)]
        #item

        #unit_of_work

        #api_refused
    })
}

/// The refusal of `api(…)` at `written`, an assertion the block's struct decides: one
/// that is no resolver is told so instead, its `api` being the other edge's to read.
fn api_refusal(self_ty: &Type, written: Span) -> TokenStream2 {
    let message = format!(
        "{} documents the generated routes' OpenAPI operations, and a resolver serves none — \
         write the operation by hand, with its doc comment as its description",
        nest_rs_codegen::__private::site("crud", Some("api")),
    );
    let host = resolver_host(self_ty);
    quote_spanned! {written=>
        const _: () = ::core::assert!(#host::SERVES_ROUTES, #message);
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::parse_quote;

    use super::*;

    fn generated(args: TokenStream2, item: ItemImpl) -> syn::Result<String> {
        crud(args, item).map(|tokens| tokens.to_string())
    }

    #[test]
    fn the_service_alone_names_every_operation_off_the_resolvers_resource() {
        let item: ItemImpl = parse_quote! { impl ThingsResolver {} };
        let out = generated(quote! { service = ThingsService }, item).expect("expands");
        for op in [
            "fn things",
            "fn thing",
            "fn create_thing",
            "fn update_thing",
            "fn delete_thing",
        ] {
            assert!(out.contains(op), "{op}: {out}");
        }
        assert!(
            out.contains("input : __NestrsCrudThingsResolverCreate"),
            "the create input is the service's: {out}"
        );
        assert!(
            out.contains("Result < __NestrsCrudThingsResolverOutput >"),
            "the answer is the entity's wire type: {out}"
        );
    }

    #[test]
    fn an_api_is_refused_by_what_its_host_is() {
        let item: ItemImpl = parse_quote! { impl ThingsController {} };
        let out = generated(
            quote! { service = ThingsService, ops = [list], api(get(summary = "Get a thing")) },
            item,
        )
        .expect("expands");
        assert!(
            out.contains(
                "< ThingsController as :: nest_rs_graphql :: __private :: ResolverHost > :: \
                 SERVES_ROUTES"
            ),
            "the struct decides: {out}"
        );
        assert!(out.contains("a resolver serves none"), "{out}");
    }

    #[test]
    fn a_host_named_in_the_singular_still_lists_in_the_plural() {
        let item: ItemImpl = parse_quote! { impl ThingResolver {} };
        let out = generated(quote! { service = ThingsService, ops = [list, get] }, item)
            .expect("expands");
        assert!(
            out.contains("fn things") && out.contains("fn thing ("),
            "{out}"
        );
    }

    #[test]
    fn a_written_plural_names_the_list_and_leaves_the_others_the_hosts() {
        let item: ItemImpl = parse_quote! { impl CountriesResolver {} };
        let out = generated(
            quote! { service = CountriesService, plural = "countries" },
            item,
        )
        .expect("expands");
        for op in ["fn countries (", "fn country (", "fn create_country ("] {
            assert!(out.contains(op), "{op}: {out}");
        }
        assert!(!out.contains("countrys"), "{out}");
    }

    #[test]
    fn a_method_written_under_the_plural_takes_the_list_over() {
        let item: ItemImpl = parse_quote! {
            impl CountriesResolver {
                async fn countries(&self) -> Vec<Country> { Vec::new() }
            }
        };
        let args = quote! { service = CountriesService, plural = "countries" };
        let out = generated(args.clone(), item.clone()).expect("the key stays accepted");
        assert_eq!(out.matches("fn countries (").count(), 1, "{out}");

        let err = generated(quote! { #args, paginate = none }, item)
            .expect_err("a `paginate` beside a hand-written list must fail to expand");
        assert_eq!(
            err.to_string(),
            "#[crud] `paginate` configures the `list` op, which this block writes by hand as \
             `fn countries` — drop `paginate = …`: the method bounds its own list",
        );
    }

    #[test]
    fn a_noun_whose_ops_are_left_out_fails_to_expand() {
        let item: ItemImpl = parse_quote! { impl CountriesResolver {} };
        let err = generated(
            quote! { service = CountriesService, ops = [list], singular = "country" },
            item,
        )
        .expect_err("no selected op reads the singular");
        assert!(
            err.to_string()
                .starts_with("#[crud] `singular` is the noun of"),
            "{err}"
        );
    }

    #[test]
    fn a_paginate_for_an_excluded_list_fails_to_expand() {
        let item: ItemImpl = parse_quote! { impl ThingsResolver {} };
        let err = generated(
            quote! { service = ThingsService, ops = [get], paginate = none },
            item,
        )
        .expect_err("a `paginate` for an excluded `list` must fail to expand");
        assert!(
            err.to_string()
                .contains("`paginate` configures the `list` op"),
            "names the key and the op: {err}",
        );
    }

    #[test]
    fn a_paginate_beside_a_hand_written_list_fails_to_expand() {
        let item: ItemImpl = parse_quote! {
            impl ThingsResolver {
                async fn things(&self) -> Vec<Thing> { Vec::new() }
            }
        };
        let err = generated(quote! { service = ThingsService, paginate = none }, item)
            .expect_err("a `paginate` beside a hand-written list must fail to expand");
        assert_eq!(
            err.to_string(),
            "#[crud] `paginate` configures the `list` op, which this block writes by hand as \
             `fn things` — drop `paginate = …`: the method bounds its own list",
        );
    }

    #[test]
    fn an_op_the_block_writes_is_not_generated_nor_its_input_named() {
        let item: ItemImpl = parse_quote! {
            impl ThingsResolver {
                async fn create_thing(&self) -> bool { true }
            }
        };
        let out = generated(quote! { service = ThingsService }, item).expect("expands");
        assert!(
            !out.contains("type __NestrsCrudThingsResolverCreate"),
            "{out}"
        );
        assert!(out.contains("fn update_thing"), "{out}");
    }
}
