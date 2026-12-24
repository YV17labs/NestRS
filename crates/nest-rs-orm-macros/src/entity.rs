//! `#[entity(table = "…")]` — the columns, the names and the key a struct declares.

use nest_rs_codegen::__private::{item_shape, parse_each, repeating, site, written_attr};
use nest_rs_codegen::{Grammar, Refusals, repeated_attribute, snake_case};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser as _};
use syn::{Attribute, Field, Fields, Item, ItemStruct, Type, Visibility};

use crate::index::{List, indexes};
use crate::relation::{self, Relation};

/// Every key `#[entity]` takes, in the order its unknown-key refusal lists them.
const ENTITY: Grammar = repeating(
    Grammar::new("entity", &["table", "unique", "index"]),
    &["unique", "index"],
);

/// Every key `#[column]` takes.
const COLUMN: Grammar = Grammar::new("column", &["key", "name", "generated", "unique", "index"]);

/// Postgres cuts a longer name instead of refusing it.
pub(crate) const LONGEST_NAME: usize = 63;

const MOST_KEYS: usize = 4;

pub(crate) fn entity(args: TokenStream, input: TokenStream) -> TokenStream {
    expand(args, input).unwrap_or_else(|refusal| refusal.to_compile_error())
}

fn expand(args: TokenStream, input: TokenStream) -> syn::Result<TokenStream> {
    let mut item = declared(syn::parse2(input)?)?;
    let mut refusals = Refusals::default();
    let args = EntityArgs::read(args, &item.ident, &mut refusals);
    for field in &item.fields {
        unconditional("entity", "a field", &field.attrs, &mut refusals);
    }
    underived("entity", &["Clone", "Debug"], &item.attrs, &mut refusals);
    let fields = relation::take(&mut item);
    let columns = columns(&mut item, &mut refusals);
    let key = key(&item.ident, &columns, &mut refusals);
    let deleted_at = stamp(&columns, &mut refusals);
    let mut relations: Vec<Relation> = Vec::new();
    for field in fields {
        let read = Relation::read(field, &item.ident, &columns, &relations, &mut refusals);
        relations.extend(read);
    }
    let indexes = indexes(
        &item.ident,
        &args.lists,
        &columns,
        &key,
        &relations,
        &mut refusals,
    );
    refusals.finish()?;

    let entity = &item.ident;
    let name = entity.unraw().to_string();
    let table = &args.table;
    let constants = columns.iter().map(|column| column.constant(entity));
    let infos = columns.iter().map(Column::info);
    let relations = relations.iter().map(|relation| &relation.info);
    let key_types = key.iter().map(|place| &columns[*place].ty);
    let key_type = match key.len() {
        1 => quote!(#(#key_types)*),
        _ => quote!((#(#key_types),*)),
    };
    let idents = columns.iter().map(|column| &column.ident);
    let types = columns.iter().map(|column| &column.ty);
    Ok(quote! {
        #[derive(::core::clone::Clone, ::core::fmt::Debug)]
        #item

        impl #entity {
            #(#constants)*
        }

        impl ::nest_rs_database::__private::Entity for #entity {
            type Key = #key_type;

            fn info() -> &'static ::nest_rs_database::__private::EntityInfo {
                static INFO: ::nest_rs_database::__private::EntityInfo =
                    ::nest_rs_database::__private::EntityInfo {
                        name: #name,
                        table: ::nest_rs_database::__private::Table::new(#table),
                        columns: &[#(#infos),*],
                        key: &[#(#key),*],
                        deleted_at: #deleted_at,
                        indexes: &[#(#indexes),*],
                        relations: &[#(#relations),*],
                    };
                &INFO
            }

            fn read(
                row: &mut ::nest_rs_database::__private::RowReader<'_>,
            ) -> ::core::result::Result<Self, ::nest_rs_database::__private::EngineError> {
                ::core::result::Result::Ok(Self {
                    #(#idents: row.read(&::nest_rs_database::__private::held::<#types>())?),*
                })
            }
        }
    })
}

/// The struct an entity is declared by, or the refusal naming what was written.
fn declared(item: Item) -> syn::Result<ItemStruct> {
    let shape = match item {
        Item::Struct(item) if matches!(item.fields, Fields::Named(_)) => {
            if item.generics.params.is_empty() {
                return Ok(item);
            }
            return Err(syn::Error::new_spanned(
                &item.generics,
                "#[entity] takes no generic parameter: a column holds one type",
            ));
        }
        Item::Struct(ref item) if matches!(item.fields, Fields::Unit) => "a unit struct",
        Item::Struct(_) => "a tuple struct",
        ref other => item_shape(other).unwrap_or("not a struct"),
    };
    Err(syn::Error::new_spanned(
        &item,
        format!(
            "#[entity] applies to a struct with named fields, and this is {shape} — each field is \
             a column (e.g. `#[entity] pub struct Post {{ pub id: Uuid, pub title: String }}`)"
        ),
    ))
}

/// Refuse `carrier`, or what `decorator` reads among its `attrs`, that only some builds
/// have: what is stored is read here, before any condition is evaluated.
pub(crate) fn unconditional(
    decorator: &str,
    carrier: &str,
    attrs: &[Attribute],
    refusals: &mut Refusals,
) {
    for attr in attrs {
        let says = |name| written_attr(std::slice::from_ref(attr), name).is_some();
        let hidden = attr.path().is_ident("cfg_attr") && (says("column") || says("relation"));
        if says("cfg") || hidden {
            refusals.push(syn::Error::new_spanned(
                attr,
                format!(
                    "#[{decorator}] takes no condition on {carrier}: what is stored is the same \
                     in every build — take it off"
                ),
            ));
        }
    }
}

/// Refuse each of `derived`, which `decorator` derives, written again among `attrs`.
pub(crate) fn underived(
    decorator: &str,
    derived: &[&str],
    attrs: &[Attribute],
    refusals: &mut Refusals,
) {
    let derives = attrs.iter().filter(|attr| attr.path().is_ident("derive"));
    let lists = derives.filter_map(|attr| attr.meta.require_list().ok());
    for word in lists.flat_map(|list| list.tokens.clone()) {
        if derived.contains(&&*word.to_string()) {
            let names = format!("`{}`", derived.join("`, `"));
            let names = match names.rsplit_once(", ") {
                Some((first, last)) => format!("{first} and {last}"),
                None => names,
            };
            let why = format!("#[{decorator}] derives {names}: take it off");
            refusals.push(syn::Error::new_spanned(word, why));
        }
    }
}

/// What `#[entity(…)]` says of the whole table.
struct EntityArgs {
    /// `table`'s, or the entity's own name in snake case.
    table: String,
    /// Each `unique(…)` and `index(…)`, as written.
    lists: Vec<List>,
}

impl EntityArgs {
    fn read(args: TokenStream, entity: &Ident, refusals: &mut Refusals) -> Self {
        let mut table = (snake_case(&entity.unraw().to_string()), entity.span());
        let mut lists = Vec::new();
        let read = |input: ParseStream<'_>| {
            parse_each(&ENTITY, input, &mut true, |arg| {
                match arg.key() {
                    "table" => {
                        let written = arg.str_lit("billing.invoice")?;
                        table = (written.value(), written.span());
                    }
                    kind => lists.push(List::read(kind, arg.ident().span(), arg.input())?),
                }
                Ok(())
            })
        };
        refusals.handle(read.parse2(args));
        let (table, at) = table;
        refusals.handle(qualified(&table, at, ("entity", "table"), "a table's name"));
        Self { table, lists }
    }
}

/// Where a deleted row says so: the field `deleted_at`, held to its type.
fn stamp(columns: &[Column], refusals: &mut Refusals) -> TokenStream {
    let Some(place) = place(columns, &format_ident!("deleted_at")) else {
        return quote!(::core::option::Option::None);
    };
    columns[place].written_by("a soft delete", refusals);
    let ty = &columns[place].ty;
    quote!(::core::option::Option::Some(
        ::nest_rs_database::__private::stamp::<#ty>(#place)
    ))
}

/// Refuse `name`, which `key` of `decorator` gives, where it is no `what`: one after its
/// schema's where it has one.
pub(crate) fn qualified(
    name: &str,
    at: Span,
    (decorator, key): (&str, &str),
    what: &str,
) -> syn::Result<()> {
    if name.split('.').count() <= 2 && name.split('.').all(is_a_name) {
        return Ok(());
    }
    Err(syn::Error::new(
        at,
        format!(
            "{}: `{name}` is not {what} — letters, digits and `_`, after its schema and a dot \
             where it has one, {LONGEST_NAME} bytes at most each",
            site(decorator, Some(key))
        ),
    ))
}

/// Whether `part`, quoted alone, names one table, type, schema or column.
fn is_a_name(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= LONGEST_NAME
        && part.chars().all(|c| c.is_alphanumeric() || c == '_')
}

pub(crate) struct Column {
    pub(crate) ident: Ident,
    vis: Visibility,
    pub(crate) ty: Type,
    /// The column's own name.
    name: String,
    /// Marked `#[column(key)]`.
    key: bool,
    /// Whether all its `#[column]` says was read.
    whole: bool,
    /// Where `generated` is written.
    generated: Option<Span>,
    /// Where `unique` is written.
    pub(crate) unique: Option<Span>,
    /// Where `index` is written.
    pub(crate) index: Option<Span>,
}

/// Every `#[name]` of a field, taken off, each past the first refused.
pub(crate) fn taken(
    attrs: &mut Vec<Attribute>,
    name: &str,
    refusals: &mut Refusals,
) -> Vec<Attribute> {
    let taken: Vec<_> = attrs
        .extract_if(.., |attr| attr.path().is_ident(name))
        .collect();
    for again in taken.iter().skip(1) {
        refusals.push(syn::Error::new_spanned(again, repeated_attribute(name)));
    }
    taken
}

/// The place of the field `name` among `columns`.
pub(crate) fn place(columns: &[Column], name: &Ident) -> Option<usize> {
    let name = name.unraw();
    columns
        .iter()
        .position(|column| column.ident.unraw() == name)
}

/// The columns `item`'s fields declare, each `#[column]` taken off.
fn columns(item: &mut ItemStruct, refusals: &mut Refusals) -> Vec<Column> {
    let mut columns: Vec<Column> = Vec::new();
    for field in &mut item.fields {
        let Some((column, at)) = Column::read(field, refusals) else {
            continue;
        };
        if let Some(first) = columns.iter().find(|first| first.name == column.name) {
            refusals.push(syn::Error::new(
                at,
                format!(
                    "`{}`'s fields `{}` and `{}` are both the column `{}`",
                    item.ident.unraw(),
                    first.ident.unraw(),
                    column.ident.unraw(),
                    column.name
                ),
            ));
        }
        columns.push(column);
    }
    columns
}

impl Column {
    /// The column `field` declares, and where its name is written.
    fn read(field: &mut Field, refusals: &mut Refusals) -> Option<(Self, Span)> {
        let ident = field.ident.clone()?;
        let mut name = (ident.unraw().to_string(), ident.span());
        let (mut key, mut generated, mut unique, mut index) = (false, None, None, None);
        if !taken(&mut field.attrs, "relation", refusals).is_empty() {
            refusals.push(syn::Error::new(
                ident.span(),
                format!(
                    "#[relation] applies to a `BelongsTo<Entity>`, and `{}` is a column",
                    ident.unraw()
                ),
            ));
        }
        let mut whole = true;
        for attr in taken(&mut field.attrs, "column", refusals) {
            refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&COLUMN, input, &mut whole, |arg| {
                    match arg.key() {
                        "key" => key = true,
                        "generated" => generated = Some(arg.ident().span()),
                        "unique" => unique = Some(arg.ident().span()),
                        "index" => index = Some(arg.ident().span()),
                        _ => {
                            let written = arg.str_lit("ref")?;
                            name = (written.value(), written.span());
                        }
                    }
                    Ok(())
                })
            }));
        }
        let (name, at) = name;
        if !is_a_name(&name) {
            refusals.push(syn::Error::new(
                at,
                format!(
                    "{}: `{name}` is not a column's name — letters, digits and `_`, \
                     {LONGEST_NAME} bytes at most",
                    site("column", Some("name"))
                ),
            ));
        }
        let column = Self {
            ident,
            vis: field.vis.clone(),
            ty: field.ty.clone(),
            name,
            key,
            whole,
            generated,
            unique,
            index,
        };
        Some((column, at))
    }

    /// Refuse that `by` writes this column, where the database computes it.
    pub(crate) fn written_by(&self, by: &str, refusals: &mut Refusals) {
        let Some(at) = self.generated else {
            return;
        };
        refusals.push(syn::Error::new(
            at,
            format!(
                "{}: {by} writes `{}`, and a generated column is read, never written — take one of \
                 the two off",
                site("column", Some("generated")),
                self.ident.unraw()
            ),
        ));
    }

    /// The constant naming it, whose span is the macro's: no lint of the developer's
    /// crate reads its case, its use or its documentation.
    fn constant(&self, entity: &Ident) -> TokenStream {
        let Self {
            vis,
            ty,
            name,
            ident,
            ..
        } = self;
        let doc = format!("The `{}` column.", ident.unraw());
        let mut constant = ident.clone();
        constant.set_span(Span::call_site().located_at(ident.span()));
        let (kind, built) = if self.generated.is_some() {
            (quote!(Expression), quote!(generated))
        } else {
            (quote!(Column), quote!(column))
        };
        quote! {
            #[doc = #doc]
            #vis const #constant: ::nest_rs_database::__private::#kind<#entity, #ty> =
                ::nest_rs_database::__private::#built(#name);
        }
    }

    fn info(&self) -> TokenStream {
        let Self {
            ident, ty, name, ..
        } = self;
        let field = ident.unraw().to_string();
        let generated = self.generated.map(|_| quote!(.generated()));
        let held = quote!(&::nest_rs_database::__private::held::<#ty>());
        quote!(::nest_rs_database::__private::ColumnInfo::of(#field, #name, #held) #generated)
    }
}

/// The places of the key's columns: those marked, else the field `id`.
fn key(entity: &Ident, columns: &[Column], refusals: &mut Refusals) -> Vec<usize> {
    let places = |held: fn(&Column) -> bool| -> Vec<usize> {
        let places = 0..columns.len();
        places.filter(|place| held(&columns[*place])).collect()
    };
    let mut key = places(|column| column.key);
    if key.is_empty() {
        key = places(|column| column.ident.unraw() == "id");
    }
    let entity_name = entity.unraw();
    if key.is_empty() && columns.iter().all(|column| column.whole) {
        refusals.push(syn::Error::new(
            entity.span(),
            format!("`{entity_name}` has no key — name a field `id`, or mark one `#[column(key)]`"),
        ));
    }
    if let Some(past) = key.get(MOST_KEYS) {
        refusals.push(syn::Error::new(
            columns[*past].ident.span(),
            format!(
                "`{entity_name}` has {} key columns, and a key has four at most",
                key.len()
            ),
        ));
    }
    key
}
