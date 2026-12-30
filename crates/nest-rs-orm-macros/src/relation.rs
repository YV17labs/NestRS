//! `#[relation(key = …, to = …, on_delete = …)]` — the field that points to a row of another
//! entity, and the columns it goes by.

use nest_rs_codegen::__private::{
    nth_generic_type, parse_each, site, takes_value, type_label, ungrouped_type, unknown_value,
};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::{Expr, Field, Fields, ItemStruct, Token, Type, Visibility};

use crate::entity::{Column, place, quiet, stays, taken};

/// Every key `#[relation]` takes.
const RELATION: Grammar = Grammar::new("relation", &["key", "to", "on_delete"]);

const ON_DELETE: [&str; 3] = ["cascade", "set_null", "restrict"];

/// The fields of `item` that are relations, taken off: none is a column of its row.
pub(crate) fn take(item: &mut ItemStruct) -> Vec<Field> {
    let Fields::Named(fields) = &mut item.fields else {
        return Vec::new();
    };
    let written = std::mem::take(&mut fields.named);
    let (relations, columns): (Vec<_>, Vec<_>) = written.into_iter().partition(|field| {
        let ty = in_an_option(&field.ty).unwrap_or(&field.ty);
        target(ty).is_some()
    });
    fields.named = columns.into_iter().collect();
    relations
}

/// The entity `ty`, a relation's, names.
fn target(ty: &Type) -> Option<&Type> {
    nth_generic_type(ungrouped_type(ty), "BelongsTo", 0)
}

/// What `ty` holds, where it is written as an `Option`.
fn in_an_option(ty: &Type) -> Option<&Type> {
    nth_generic_type(ungrouped_type(ty), "Option", 0)
}

/// The value of `argument`, `example` being one: one name, whatever word it is, alone up to the next
/// argument.
fn column_name(input: ParseStream<'_>, argument: &str, example: &str) -> syn::Result<Ident> {
    let written = input.fork();
    if let Ok(name) = input.call(Ident::parse_any)
        && (input.is_empty() || input.peek(Token![,]))
    {
        return Ok(name);
    }
    let takes = takes_value("relation", Some(argument), "a column's name");
    let why = format!("{takes} — write `{argument} = {example}`");
    Err(match written.parse::<Expr>() {
        Ok(value) => syn::Error::new_spanned(value, why),
        Err(_) => syn::Error::new(written.span(), why),
    })
}

pub(crate) struct Relation {
    pub(crate) name: Ident,
    vis: Visibility,
    ty: Type,
    /// The place of its key among the entity's columns.
    pub(crate) key: usize,
    /// The column it finds, where one is named.
    to: TokenStream,
    pub(crate) info: TokenStream,
}

impl Relation {
    /// What `field` says, `before` being the relations read before it.
    pub(crate) fn read(
        mut field: Field,
        entity: &Ident,
        columns: &[Column],
        before: &[Self],
        refusals: &mut Refusals,
    ) -> Option<Self> {
        let ident = field.ident?;
        let name = ident.unraw();
        if !taken(&mut field.attrs, "column", refusals).is_empty() {
            refusals.push(syn::Error::new(
                ident.span(),
                format!(
                    "#[column] applies to a column, and `{name}` is a relation — what a \
                     relation says goes in `#[relation(...)]`"
                ),
            ));
        }
        if let Some(inner) = in_an_option(&field.ty) {
            refusals.push(syn::Error::new_spanned(
                &field.ty,
                format!(
                    "relation `{name}` is written `{}` — its key says that it may point to no row, \
                     by being an `Option`",
                    type_label(inner)
                ),
            ));
        }
        let mut key = Some(format_ident!("{name}_id", span = ident.span()));
        let (mut to, mut on_delete, mut whole) = (None, "restrict", true);
        for attr in taken(&mut field.attrs, "relation", refusals) {
            refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&RELATION, input, &mut whole, |arg| {
                    match arg.key() {
                        "key" => {
                            key = None;
                            key = Some(column_name(arg.value()?, "key", "author_id")?);
                        }
                        "to" => to = Some(column_name(arg.value()?, "to", "code")?),
                        _ => {
                            let value = arg.expr()?;
                            let written = value.to_token_stream().to_string();
                            let known = ON_DELETE.into_iter().find(|known| *known == written);
                            on_delete = known.ok_or_else(|| {
                                let why =
                                    unknown_value("relation", "on_delete", &written, &ON_DELETE);
                                syn::Error::new_spanned(&value, why)
                            })?;
                        }
                    }
                    Ok(())
                })
            }));
        }
        // One that was not read is refused already, and names no column to look for.
        let key = key.filter(|_| whole)?;
        let Some(key) = place(columns, &key) else {
            refusals.push(syn::Error::new(
                key.span(),
                format!(
                    "`{}` has no column `{}` for its relation `{name}` — add it, or name \
                     another with `#[relation(key = ...)]`",
                    entity.unraw(),
                    key.unraw(),
                ),
            ));
            return None;
        };
        if let Some(first) = before.iter().find(|first| first.key == key) {
            refusals.push(syn::Error::new(
                ident.span(),
                format!(
                    "relation `{name}` points through `{}`, as `{}` does — a key has one relation: \
                     take one off, or give it a key of its own",
                    columns[key].ident.unraw(),
                    first.name.unraw(),
                ),
            ));
        }
        if on_delete == "set_null" {
            let by = site("relation", Some("on_delete = set_null"));
            columns[key].written_by(&by, refusals);
        }
        let (ty, key_ty) = (&field.ty, &columns[key].ty);
        let at = Span::call_site().located_at(ty.span());
        let (target, to) = match to.as_ref().zip(target(ty)) {
            None => {
                let target = quote_spanned!(at=>
                    ::nest_rs_database::__private::target::<#ty, #key_ty>()
                );
                (target, quote_spanned!(at=> ::core::option::Option::None))
            }
            Some((to, target)) => {
                let pointed = quote_spanned!(to.span()=>
                    ::nest_rs_database::__private::pointed::<#ty, #key_ty, _>(<#target>::#to)
                );
                let target = quote_spanned!(at=> ::nest_rs_database::__private::pointing::<#ty>());
                (
                    target,
                    quote_spanned!(at=> ::core::option::Option::Some(#pointed)),
                )
            }
        };
        let on_delete = match on_delete {
            "cascade" if stays(columns) => quote!(OnDelete::Cascade),
            "cascade" => quote_spanned!(at=> cascade::<#ty>()),
            "set_null" => quote!(set_null::<#key_ty>()),
            _ => quote!(OnDelete::Restrict),
        };
        let info = quote!(::nest_rs_database::__private::RelationInfo {
            key: ::nest_rs_database::__private::place(FIELDS, #key),
            target: #target,
            to: #to,
            on_delete: ::nest_rs_database::__private::#on_delete,
        });
        Some(Self {
            name: ident,
            vis: field.vis,
            ty: field.ty,
            key,
            to,
            info,
        })
    }

    /// The constant naming it, which a condition asks something of.
    pub(crate) fn constant(&self, entity: &Ident, columns: &[Column]) -> TokenStream {
        let (vis, ty, name) = (&self.vis, &self.ty, quiet(&self.name));
        let doc = format!("The `{}` relation.", self.name.unraw());
        let (key, to) = (&columns[self.key].name, &self.to);
        let at = Span::call_site().located_at(ty.span());
        quote_spanned! {at=>
            #[doc = #doc]
            #vis const #name: ::nest_rs_database::__private::Relation<#entity, #ty> =
                ::nest_rs_database::__private::Relation::__nestrs_named(#key, #to);
        }
    }
}
