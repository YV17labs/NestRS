//! `#[seeder]` — a provider that writes rows, linked for the command that runs it.

use nest_rs_codegen::__private::item_shape;
use nest_rs_codegen::snake_case;
use proc_macro2::TokenStream;
use quote::quote;
use syn::ext::IdentExt;
use syn::{Item, ItemStruct};

/// The role a seeder's type ends by, which its name on the command line does not say again.
const ROLE: &str = "Seeder";

pub(crate) fn seeder(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let item = declared(syn::parse2(input)?)?;
    if !args.is_empty() {
        return Err(syn::Error::new_spanned(
            args,
            "#[seeder] takes no argument: seeders run in the order their module lists them",
        ));
    }
    let ident = &item.ident;
    let host = ident.unraw().to_string();
    let name = name(&host);
    Ok(quote! {
        #[::nest_rs_core::injectable]
        #item

        ::nest_rs_core::inventory::submit! {
            ::nest_rs_orm::__private::LinkedSeeder::of::<#ident>(
                ::core::module_path!(),
                #host,
                #name,
            )
        }
    })
}

/// What a command calls the seeder `host`: `posts` for `PostsSeeder`.
fn name(host: &str) -> String {
    let subject = host
        .strip_suffix(ROLE)
        .filter(|subject| !subject.is_empty());
    snake_case(subject.unwrap_or(host))
}

/// The struct declared, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match &item {
        Item::Struct(item) if !item.generics.params.is_empty() => "a generic struct",
        Item::Struct(item) => return Ok(item.clone()),
        other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[seeder] applies to the struct of a provider, and this is {shape} (e.g. `#[seeder] \
             pub struct PostsSeeder;`, beside its `impl Seeder for PostsSeeder`)"
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seeder_is_called_by_its_type_less_its_role() {
        for (host, called) in [
            ("PostsSeeder", "posts"),
            ("BlogPostsSeeder", "blog_posts"),
            ("Orgs", "orgs"),
            ("Seeder", "seeder"),
        ] {
            assert_eq!(name(host), called);
        }
    }

    #[test]
    fn what_is_no_plain_struct_is_refused_by_what_it_is() {
        for (item, shape) in [
            (quote!(impl PostsSeeder {}), "an impl block"),
            (
                quote!(
                    enum PostsSeeder {
                        A,
                    }
                ),
                "an enum",
            ),
            (
                quote!(
                    struct PostsSeeder<T>(T);
                ),
                "a generic struct",
            ),
        ] {
            let refused = expand(TokenStream::new(), item).expect_err(shape);
            assert!(refused.to_string().contains(shape), "{refused}");
        }
    }
}
