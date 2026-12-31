//! `unique` and `index`, on a column or as a list on the entity: each ordered list of
//! columns has one index.

use nest_rs_codegen::__private::{site, takes_value};
use nest_rs_codegen::Refusals;
use proc_macro2::{Ident, Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::{Token, parenthesized};

use crate::entity::{Column, place};
use crate::relation::Relation;

/// `unique(org_id, slug)` or `index(org_id, slug)`, as the entity writes it.
pub(crate) struct List {
    /// `unique` or `index`.
    kind: &'static str,
    at: Span,
    names: Vec<Ident>,
}

impl List {
    pub(crate) fn read(kind: &'static str, at: Span, input: ParseStream<'_>) -> syn::Result<Self> {
        let refusal = || {
            let takes = takes_value("entity", Some(kind), "a list of columns");
            syn::Error::new(at, format!("{takes} — write `{kind}(org_id, slug)`"))
        };
        if !input.peek(syn::token::Paren) {
            return Err(refusal());
        }
        let content;
        parenthesized!(content in input);
        let names =
            Punctuated::<Ident, Token![,]>::parse_terminated_with(&content, Ident::parse_any);
        let names = names.ok().filter(|names| !names.is_empty());
        let names = names.ok_or_else(refusal)?.into_iter().collect();
        Ok(Self { kind, at, names })
    }

    /// It, as it is written.
    fn written(&self) -> String {
        format!("{}({})", self.kind, joined(self.names.iter()))
    }

    /// The places of its columns, each refusal said at the name it is about.
    fn places(
        &self,
        entity: &Ident,
        columns: &[Column],
        refusals: &mut Refusals,
    ) -> Option<Vec<usize>> {
        let site = site("entity", Some(&self.written()));
        let mut places = Vec::new();
        for name in &self.names {
            let why = match place(columns, name) {
                Some(twice) if places.contains(&twice) => {
                    format!("{site} names `{}` twice", name.unraw())
                }
                Some(place) => {
                    places.push(place);
                    continue;
                }
                None => format!(
                    "{site}: `{}` has no column `{}` — its columns are {}",
                    entity.unraw(),
                    name.unraw(),
                    joined(columns.iter().map(|column| &column.ident))
                ),
            };
            refusals.push(syn::Error::new(name.span(), why));
        }
        if let [name] = &*self.names
            && places.len() == 1
        {
            let why = format!(
                "{site} names one column: write `#[column({})]` on it",
                self.kind
            );
            refusals.push(syn::Error::new(name.span(), why));
        }
        (places.len() == self.names.len() && places.len() > 1).then_some(places)
    }
}

/// `names`, as a list of them is written.
fn joined<'n>(names: impl Iterator<Item = &'n Ident>) -> String {
    let names: Vec<String> = names.map(|name| name.unraw().to_string()).collect();
    names.join(", ")
}

/// Every index `entity` says: its columns' in their order, then its lists' as written.
///
/// Its key has its own, and so has each of `relations`' keys, which may be unique instead.
pub(crate) fn indexes(
    entity: &Ident,
    lists: &[List],
    columns: &[Column],
    key: &[usize],
    relations: &[Relation],
    refusals: &mut Refusals,
) -> Vec<TokenStream> {
    let mut written = Vec::new();
    for (place, column) in columns.iter().enumerate() {
        for (kind, at) in [("unique", column.unique), ("index", column.index)] {
            written.extend(at.map(|at| (kind, kind.to_owned(), at, vec![place])));
        }
    }
    for list in lists {
        let places = list.places(entity, columns, refusals);
        written.extend(places.map(|places| (list.kind, list.written(), list.at, places)));
    }
    let (mut said, mut infos): (Vec<(Vec<usize>, String)>, _) = (Vec::new(), Vec::new());
    for (kind, written, at, places) in written {
        for place in &places {
            columns[*place].found_by(&format!("`{written}`"), at, refusals);
        }
        let unique = kind == "unique";
        let relation = |held: &&Relation| !unique && held.key.is_some_and(|key| places == [key]);
        let of = relations.iter().find(relation).map(|held| &held.name);
        let of = of.or((places == key).then_some(entity));
        let why = match (of, said.iter().find(|(first, _)| *first == places)) {
            (Some(of), _) => format!("as the key of `{}` — take `{kind}` off", of.unraw()),
            (None, Some((_, first))) => format!("by `{first}` — keep one of the two"),
            (None, None) => {
                let columns = places.iter().map(|place| {
                    let (ty, at) = columns[*place].ty();
                    quote_spanned! {at=>
                        ::nest_rs_database::__private::indexed::<#ty>(FIELDS, #place)
                    }
                });
                infos.push(quote!(::nest_rs_database::__private::IndexInfo {
                    columns: &[#(#columns),*],
                    unique: #unique,
                }));
                said.push((places, written));
                continue;
            }
        };
        let names = joined(places.iter().map(|place| &columns[*place].ident));
        let why = format!("`{names}` is indexed already, {why}");
        refusals.push(syn::Error::new(at, why));
    }
    infos
}
