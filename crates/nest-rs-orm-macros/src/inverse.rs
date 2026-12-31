//! `HasMany<Post>`, `HasOne<Post>` and `BelongsToMany<Tag, PostTag>` — the fields that say which rows of
//! another entity point to one of this, or link others to it.

use nest_rs_codegen::__private::{nth_generic_type, ungrouped_type};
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
        let linked = kind == Kind::BelongsToMany;
        let link = nth_generic_type(ungrouped_type(&field.ty), "BelongsToMany", 1);
        if linked && link.is_none() {
            let why = format!(
                "relation `{name}` names no entity that links the two — write \
                 `BelongsToMany<{}, PostTag>`, whose rows each point to one of either",
                target.to_token_stream()
            );
            refusals.push(syn::Error::new_spanned(&field.ty, why));
            return None;
        }
        // What holds the key: the rows it reaches, or the link to them.
        let holds = link.unwrap_or(target);
        if let Some((at, _)) = self.on_delete {
            let why = format!(
                "relation `{name}` holds no key, so it says nothing of a delete — write \
                 `on_delete` on the relation of `{}` that points here",
                holds.to_token_stream()
            );
            refusals.push(syn::Error::new(at, why));
        }
        if let Some(to) = self.to.as_ref().filter(|_| linked) {
            let why = format!("relation `{name}` finds both rows by their key — take `to` off");
            refusals.push(syn::Error::new(to.span(), why));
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
        let by_default = |entity: &Ident| {
            let entity = snake_case(&entity.unraw().to_string());
            format_ident!("{entity}_id", span = ident.span())
        };
        let mut keys = self.key.into_iter();
        let key = keys.next().unwrap_or_else(|| by_default(entity));
        let key = quote_spanned!(key.span()=>
            ::nest_rs_database::__private::found::<#ty, #found_by, _>(<#holds>::#key)
        );
        let there = match ungrouped_type(target) {
            Type::Path(path) if linked => path.path.segments.last(),
            _ => None,
        };
        let there = there.map(|there| {
            let key = keys.next().unwrap_or_else(|| by_default(&there.ident));
            quote_spanned!(key.span()=> ::nest_rs_database::__private::found::<
                #ty,
                <#target as ::nest_rs_database::__private::Entity>::Key,
                _,
            >(<#holds>::#key))
        });
        let first = kind == Kind::HasOne && self.order_by.is_some();
        // Its own, which a filter written there does not see.
        let asked = Ident::new("asked", Span::mixed_site());
        // Each of one span, so that one asked of another entity is refused where it is written.
        let written = |said: &Expr| Span::call_site().located_at(said.span());
        let filter = self.filter.map(
            |(_, filter)| quote_spanned!(written(&filter)=> ::nest_rs_database::__private::RelationCriteria::filter::<#ty, _, _>(#asked, #filter);),
        );
        let order_by = self.order_by.map(
            |(_, order)| quote_spanned!(written(&order)=> ::nest_rs_database::__private::RelationCriteria::order_by::<#ty, _, _, _>(#asked, #order);),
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
        let some = |said: Option<TokenStream>| match said {
            Some(said) => quote_spanned!(at=> ::core::option::Option::Some(#said)),
            None => quote_spanned!(at=> ::core::option::Option::None),
        };
        let link = some(there.clone());
        let named = quote_spanned!(at=>
            #near, ::core::option::Option::Some(#key), #link, #declared
        );
        let link = some(there.map(|there| {
            quote!(::nest_rs_database::__private::LinkInfo {
                key: #there,
                target: <#target as ::nest_rs_database::__private::Entity>::info,
            })
        }));
        let (name, one) = (name.to_string(), kind == Kind::HasOne && !first);
        let info = quote!(::nest_rs_database::__private::InverseInfo {
            name: #name,
            target: ::nest_rs_database::__private::pointing::<#ty>(),
            key: #key,
            to: ::nest_rs_database::__private::place(FIELDS, #to),
            one: #one,
            link: #link,
            declared: || <#entity>::#ident.__nestrs_declared(),
        });
        Some((named, info))
    }
}
