//! `HasMany<Post>` and `HasOne<Post>` — the fields that say which rows of another entity point to
//! one of this.

use nest_rs_codegen::{Refusals, snake_case};
use proc_macro2::{Span, TokenStream};
use quote::{ToTokens as _, format_ident, quote, quote_spanned};
use syn::ext::IdentExt as _;
use syn::spanned::Spanned as _;
use syn::{Expr, Field, Ident, Type};

use crate::relation::{Arguments, Declaring, Kind};

impl Arguments {
    /// What they say beside `field`, rows of `target` pointing to one of the entity: what the
    /// constant of the relation is made of, and what the entity says of it.
    pub(crate) fn inverse(
        self,
        field: &Field,
        (kind, target): (Kind, &Type),
        of: &Declaring<'_>,
        refusals: &mut Refusals,
    ) -> Option<(TokenStream, TokenStream)> {
        let ident = field.ident.as_ref()?;
        let (name, entity) = (ident.unraw(), of.entity);
        if let Some((at, _)) = self.on_delete {
            let why = format!(
                "relation `{name}` holds no key, so it says nothing of a delete — write \
                 `on_delete` on the relation of `{}` that points here",
                target.to_token_stream()
            );
            refusals.push(syn::Error::new(at, why));
        }
        let ty = &field.ty;
        let at = Span::call_site().located_at(ty.span());
        let (to, found_by) = match &self.to {
            Some(to) => {
                let to = of.place(to, &name, "to", refusals)?;
                of.columns[to].found_by(&format!("relation `{name}`"), ident.span(), refusals);
                let ty = &of.columns[to].ty;
                let scalar = quote!(<#ty as ::nest_rs_database::__private::ColumnType>::Scalar);
                (to, scalar)
            }
            None => (
                *of.key.first()?,
                quote!(<#entity as ::nest_rs_database::__private::Entity>::Key),
            ),
        };
        let by_default = || {
            let entity = snake_case(&entity.unraw().to_string());
            format_ident!("{entity}_id", span = ident.span())
        };
        let key = self.key.unwrap_or_else(by_default);
        let key = quote_spanned!(key.span()=>
            ::nest_rs_database::__private::found::<#ty, #found_by, _>(<#target>::#key)
        );
        let first = kind == Kind::HasOne && self.order_by.is_some();
        // Its own, which a filter written there does not see.
        let asked = Ident::new("asked", Span::mixed_site());
        // Each of one span, so that one asked of another entity is refused where it is written.
        let written = |said: &Expr| Span::call_site().located_at(said.span());
        let filter = self.filter.map(
            |(_, filter)| quote_spanned!(written(&filter)=> ::nest_rs_database::__private::Criteria::filter::<#target>(#asked, #filter);),
        );
        let order_by = self.order_by.map(
            |(_, order)| quote_spanned!(written(&order)=> ::nest_rs_database::__private::Criteria::order_by::<#target, _>(#asked, #order);),
        );
        let whole = format!("{}.{name}", entity.unraw());
        let declared = match filter.is_some() || order_by.is_some() {
            true => quote_spanned!(at=> ::core::option::Option::Some(
                &::nest_rs_database::__private::Declared {
                    name: #whole,
                    asks: |#asked| {
                        #filter
                        #order_by
                    },
                }
            )),
            false => quote_spanned!(at=> ::core::option::Option::None),
        };
        let near = of.columns[to].near(at);
        let named = quote_spanned!(at=>
            #near, ::core::option::Option::Some(#key), #declared
        );
        let (name, one) = (name.to_string(), kind == Kind::HasOne && !first);
        let info = quote!(::nest_rs_database::__private::InverseInfo {
            name: #name,
            target: ::nest_rs_database::__private::pointing::<#ty>(),
            key: #key,
            to: ::nest_rs_database::__private::place(FIELDS, #to),
            one: #one,
            declared: || <#entity>::#ident.__nestrs_declared(),
        });
        Some((named, info))
    }
}
