//! `#[relation(key = …)]` — the field that reaches rows of another entity: the one it points to,
//! which stands here, or those that point to it, which `inverse.rs` reads.

use nest_rs_codegen::__private::{
    nth_generic_type, parse_each, site, takes_value, type_label, ungrouped_type, unknown_value,
};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::{Expr, Field, Fields, ItemStruct, Token, Type, Visibility, token};

use crate::entity::{Column, place, quiet, stays, taken};

/// Every key `#[relation]` takes.
const RELATION: Grammar = Grammar::new(
    "relation",
    &["key", "to", "filter", "order_by", "on_delete"],
);

const ON_DELETE: [&str; 3] = ["cascade", "set_null", "restrict"];

/// What the field of a relation is written as.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    BelongsTo,
    HasMany,
    HasOne,
    BelongsToMany,
}

impl Kind {
    /// The kind of `ty`, and the entity it names.
    pub(crate) fn of(ty: &Type) -> Option<(Self, &Type)> {
        let kinds = [
            (Self::BelongsTo, "BelongsTo"),
            (Self::HasMany, "HasMany"),
            (Self::HasOne, "HasOne"),
            (Self::BelongsToMany, "BelongsToMany"),
        ];
        let mut kinds = kinds.into_iter();
        kinds.find_map(|(kind, word)| Some((kind, nth_generic_type(ungrouped_type(ty), word, 0)?)))
    }

    /// Why it is no `Option`.
    fn may_be_none(self) -> &'static str {
        match self {
            Self::BelongsTo => "its key says that it may point to no row, by being an `Option`",
            Self::HasMany | Self::BelongsToMany => "it answers an empty list where there is none",
            Self::HasOne => "it answers `None` where there is none",
        }
    }
}

/// The fields of `item` that are relations, taken off: none is a column of its row.
pub(crate) fn take(item: &mut ItemStruct) -> Vec<Field> {
    let Fields::Named(fields) = &mut item.fields else {
        return Vec::new();
    };
    let written = std::mem::take(&mut fields.named);
    let (relations, columns): (Vec<_>, Vec<_>) =
        written.into_iter().partition(|field| is_one(&field.ty));
    fields.named = columns.into_iter().collect();
    relations
}

/// Whether `ty` is that of a relation's field.
pub(crate) fn is_one(ty: &Type) -> bool {
    Kind::of(in_an_option(ty).unwrap_or(ty)).is_some()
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

/// The two columns `input` names between parentheses, as those of a link.
fn two_columns(input: ParseStream<'_>) -> syn::Result<Vec<Ident>> {
    let (within, at) = (
        input.fork().parse::<TokenStream>().unwrap_or_default(),
        input.span(),
    );
    let names;
    syn::parenthesized!(names in input);
    let names = Punctuated::<Ident, Token![,]>::parse_terminated_with(&names, Ident::parse_any);
    let names: Vec<Ident> = names.into_iter().flatten().collect();
    if !matches!(&*names, [near, far] if near != far) {
        let at = within.into_iter().next().map_or(at, |first| first.span());
        let takes = takes_value("relation", Some("key"), "the two columns of a link");
        let why =
            format!("{takes}, the one that points here first — write `key = (post_id, tag_id)`");
        return Err(syn::Error::new(at, why));
    }
    Ok(names)
}

/// What `#[relation(…)]` says, each argument where it is written.
#[derive(Default)]
pub(crate) struct Arguments {
    /// One column, or the two of a link.
    pub(crate) key: Vec<Ident>,
    pub(crate) to: Option<Ident>,
    pub(crate) filter: Option<(Span, Expr)>,
    pub(crate) order_by: Option<(Span, Expr)>,
    pub(crate) on_delete: Option<(Span, &'static str)>,
}

impl Arguments {
    /// Those of `field`: `None` where one was refused.
    fn read(field: &mut Field, refusals: &mut Refusals) -> Option<Self> {
        let (mut said, mut whole, mut named) = (Self::default(), true, true);
        for attr in taken(&mut field.attrs, "relation", refusals) {
            refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&RELATION, input, &mut whole, |arg| {
                    let at = arg.ident().span();
                    match arg.key() {
                        key @ ("key" | "to") => {
                            let (input, by) = (arg.value()?, key == "key");
                            if by && input.peek(token::Paren) {
                                let names = two_columns(input);
                                named &= names.is_ok();
                                said.key = names?;
                                return Ok(());
                            }
                            let name =
                                column_name(input, key, if by { "author_id" } else { "code" });
                            named &= name.is_ok();
                            match by {
                                true => said.key = vec![name?],
                                false => said.to = Some(name?),
                            }
                        }
                        "filter" => said.filter = Some((at, arg.expr()?)),
                        "order_by" => said.order_by = Some((at, arg.expr()?)),
                        _ => {
                            let value = arg.expr()?;
                            let written = value.to_token_stream().to_string();
                            let known = ON_DELETE.into_iter().find(|known| *known == written);
                            let known = known.ok_or_else(|| {
                                let why =
                                    unknown_value("relation", "on_delete", &written, &ON_DELETE);
                                syn::Error::new_spanned(&value, why)
                            })?;
                            said.on_delete = Some((at, known));
                        }
                    }
                    Ok(())
                })
            }));
        }
        (whole && named).then_some(said)
    }
}

/// The entity being read, as its relations look at it.
pub(crate) struct Declaring<'e> {
    pub(crate) entity: &'e Ident,
    pub(crate) columns: &'e [Column],
    /// The places of its key's.
    pub(crate) key: &'e [usize],
}

impl Declaring<'_> {
    /// The place of the column `name`, which `argument` of the relation `of` names.
    pub(crate) fn place(
        &self,
        name: &Ident,
        of: &Ident,
        argument: &str,
        refusals: &mut Refusals,
    ) -> Option<usize> {
        let found = place(self.columns, name);
        if found.is_none() {
            refusals.push(syn::Error::new(
                name.span(),
                format!(
                    "`{}` has no column `{}` for its relation `{of}` — add it, or name another \
                     with `#[relation({argument} = ...)]`",
                    self.entity.unraw(),
                    name.unraw(),
                ),
            ));
        }
        found
    }
}

pub(crate) struct Relation {
    pub(crate) name: Ident,
    vis: Visibility,
    ty: Type,
    /// The place of the column of this entity that holds its key, where one does.
    pub(crate) key: Option<usize>,
    /// What its constant is made of.
    pub(crate) named: TokenStream,
    pub(crate) info: TokenStream,
}

impl Relation {
    /// What `field` says, `before` being the relations read before it.
    pub(crate) fn read(
        mut field: Field,
        of: &Declaring<'_>,
        before: &[Self],
        refusals: &mut Refusals,
    ) -> Option<Self> {
        let ident = field.ident.clone()?;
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
        let (kind, _) = Kind::of(in_an_option(&field.ty).unwrap_or(&field.ty))?;
        if let Some(inner) = in_an_option(&field.ty) {
            refusals.push(syn::Error::new_spanned(
                &field.ty,
                format!(
                    "relation `{name}` is written `{}` — {}",
                    type_label(inner),
                    kind.may_be_none()
                ),
            ));
        }
        // One that was not read is refused already, and names no column to look for.
        let said = Arguments::read(&mut field, refusals)?;
        let (_, target) = Kind::of(&field.ty)?;
        let pair = kind == Kind::BelongsToMany;
        if let Some(key) = said.key.first().filter(|_| pair != (said.key.len() == 2)) {
            let why = match pair {
                true => {
                    "goes by the two columns of its link, the one that points here first — write \
                         `key = (post_id, tag_id)`"
                }
                false => "goes by one column — write `key = author_id`",
            };
            refusals.push(syn::Error::new(
                key.span(),
                format!("relation `{name}` {why}"),
            ));
            return None;
        }
        let (key, named, info) = match kind {
            Kind::BelongsTo => {
                let (key, named, info) = pointing(&field, target, said, of, before, refusals)?;
                (Some(key), named, info)
            }
            _ => {
                let (named, info) = said.inverse(&field, (kind, target), of, refusals)?;
                (None, named, info)
            }
        };
        Some(Self {
            name: ident,
            vis: field.vis,
            ty: field.ty,
            key,
            named,
            info,
        })
    }

    /// The constant naming it, which a condition asks something of.
    pub(crate) fn constant(&self, entity: &Ident) -> TokenStream {
        let (vis, ty, name) = (&self.vis, &self.ty, quiet(&self.name));
        let doc = format!("The `{}` relation.", self.name.unraw());
        let named = &self.named;
        let at = Span::call_site().located_at(ty.span());
        quote_spanned! {at=>
            #[doc = #doc]
            #vis const #name: ::nest_rs_database::__private::Relation<#entity, #ty> =
                ::nest_rs_database::__private::Relation::__nestrs_named(#named);
        }
    }
}

/// What `field` says, one row of `target` being the one it points to: the place of its key, what its
/// constant is made of, and what the entity says of it.
fn pointing(
    field: &Field,
    target: &Type,
    said: Arguments,
    of: &Declaring<'_>,
    before: &[Relation],
    refusals: &mut Refusals,
) -> Option<(usize, TokenStream, TokenStream)> {
    let ident = field.ident.as_ref()?;
    let (name, columns) = (ident.unraw(), of.columns);
    if let Some((at, _)) = said.filter {
        let why = format!(
            "relation `{name}` is the one row its key finds — filter it where it is loaded, \
             `.with({}::{name}.filter(...))`",
            of.entity.unraw()
        );
        refusals.push(syn::Error::new(at, why));
    }
    if let Some((at, _)) = said.order_by {
        let why = format!(
            "relation `{name}` is the one row its key finds, and one row has no order — take \
             `order_by` off"
        );
        refusals.push(syn::Error::new(at, why));
    }
    let key = said.key.into_iter().next();
    let key = key.unwrap_or_else(|| format_ident!("{name}_id", span = ident.span()));
    let key = of.place(&key, &name, "key", refusals)?;
    columns[key].found_by(&format!("relation `{name}`"), ident.span(), refusals);
    if let Some(first) = before.iter().find(|first| first.key == Some(key)) {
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
    let on_delete = said
        .on_delete
        .map_or("restrict", |(_, on_delete)| on_delete);
    if on_delete == "set_null" {
        let by = site("relation", Some("on_delete = set_null"));
        columns[key].written_by(&by, refusals);
    }
    let (ty, key_ty) = (&field.ty, &columns[key].ty);
    let at = Span::call_site().located_at(ty.span());
    let (points, to) = match said.to {
        None => (
            quote_spanned!(at=> ::nest_rs_database::__private::target::<#ty, #key_ty>()),
            quote_spanned!(at=> ::core::option::Option::None),
        ),
        Some(to) => {
            let pointed = quote_spanned!(to.span()=>
                ::nest_rs_database::__private::pointed::<#ty, #key_ty, _>(<#target>::#to)
            );
            (
                quote_spanned!(at=> ::nest_rs_database::__private::pointing::<#ty>()),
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
    let near = columns[key].near(at);
    let none = quote_spanned!(at=> ::core::option::Option::None);
    let named = quote_spanned!(at=> #near, #to, #none, #none);
    let said = name.to_string();
    let info = quote!(::nest_rs_database::__private::RelationInfo {
        name: #said,
        key: ::nest_rs_database::__private::place(FIELDS, #key),
        target: #points,
        to: #to,
        on_delete: ::nest_rs_database::__private::#on_delete,
    });
    Some((key, named, info))
}
