//! `#[entity(table = "…")]` — the columns, the names and the key a struct declares.

use nest_rs_codegen::__private::{
    item_shape, parse_each, repeating, site, unknown_value, written_attr,
};
use nest_rs_codegen::{Grammar, Refusals, repeated_attribute, snake_case};
use proc_macro2::{Ident, Span, TokenStream, TokenTree};
use quote::{ToTokens as _, format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser as _};
use syn::spanned::Spanned as _;
use syn::{
    Attribute, Expr, ExprGroup, ExprParen, ExprUnary, Field, Fields, Item, ItemStruct, Token, Type,
    UnOp, Visibility,
};

use crate::column_size::ColumnSize;
use crate::exposure::Exposure;
use crate::index::{List, indexes};
use crate::relation::{self, Declaring, Relation};

/// Every key `#[entity]` takes, in the order its unknown-key refusal lists them.
const ENTITY: Grammar = repeating(
    Grammar::new("entity", &["table", "unique", "index"]),
    &["unique", "index"],
);

/// Every key `#[column]` takes.
pub(crate) const COLUMN: Grammar = Grammar::new(
    "column",
    &[
        "key",
        "name",
        "default",
        "granted",
        "tenant",
        "generated",
        "unique",
        "index",
        "length",
        "precision",
        "scale",
    ],
);

/// The fields whose name says what they hold, and what writes each.
const DATES: [(&str, &str); 3] = [
    ("created_at", "an insert"),
    ("updated_at", "every write"),
    ("deleted_at", "a soft delete"),
];

/// Postgres cuts a longer name instead of refusing it.
pub(crate) const LONGEST_NAME: usize = 63;

const MOST_KEYS: usize = 4;

/// What `generated` takes, where the table keeps nothing of what it computes.
const VIRTUAL: &str = "virtual";

/// What a statement's own names start with, those of what it puts beside a row: a column of an app's
/// that a text names by hand is never one of these.
pub(crate) const RESERVED: &str = "nestrs_";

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
    let on_the_struct = item
        .attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg_attr"));
    let on_the_struct: Vec<_> = on_the_struct.cloned().collect();
    unconditional("entity", "what goes out", &on_the_struct, &mut refusals);
    let exposure = Exposure::take(&mut item, &mut refusals);
    let fields = relation::take(&mut item);
    let columns = columns(&mut item, &mut refusals);
    exposure.check(&columns, &mut refusals);
    let key = key(&item.ident, &columns, &mut refusals);
    let tenant = tenant(&item.ident, &columns, &mut refusals);
    for column in &columns {
        column.filled_once(&mut refusals);
    }
    let [created_at, updated_at, deleted_at] = DATES.map(|(name, _)| dated(name, &columns));
    let of_tenant = columns.iter().position(|column| column.tenant.is_some());
    let of_tenant = match of_tenant {
        Some(place) => quote!(::core::option::Option::Some(
            ::nest_rs_database::__private::place(FIELDS, #place)
        )),
        None => quote!(::core::option::Option::None),
    };
    let mut relations: Vec<Relation> = Vec::new();
    let of = Declaring {
        entity: &item.ident,
        columns: &columns,
        key: &key,
    };
    for field in fields {
        let read = Relation::read(field, &of, &relations, &mut refusals);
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
    let new = new_row(&item, &columns);
    let (by_constant, by_code): (Vec<_>, Vec<_>) =
        columns.iter().partition(|column| column.is_constant());
    let by_constant = by_constant.into_iter().filter_map(Column::fill);
    let by_code = by_code.into_iter().filter_map(Column::fill);
    let infos = columns.iter().map(Column::info);
    let related = relations.iter().map(|relation| relation.constant(entity));
    let held = |relation: &&Relation| relation.key.is_some();
    let (relations, inverses): (Vec<_>, Vec<_>) = relations.iter().partition(held);
    let relations = relations.iter().map(|relation| &relation.info);
    let inverses = inverses.iter().map(|relation| &relation.info);
    let (vis, subject) = (&item.vis, quiet(entity));
    let subject_doc = format!("`{name}`, as a rule on its rows names it.");
    let deletable = match stays(&columns) {
        true => quote!(SoftDeletable),
        false => quote!(Erased),
    };
    let key_types = key.iter().map(|place| &columns[*place].ty);
    let key_type = match key.len() {
        1 => quote!(#(#key_types)*),
        _ => quote!((#(#key_types),*)),
    };
    let idents = columns.iter().map(|column| &column.ident);
    let reads = columns.iter().map(Column::read_from);
    let holds = columns.iter().map(Column::hold);
    let exposure = exposure.written(&item, &columns);
    Ok(quote! {
        #[derive(::core::clone::Clone, ::core::fmt::Debug)]
        #item

        impl #entity {
            #(#constants)*
            #(#related)*
        }

        #[doc = #subject_doc]
        #vis const #subject: ::nest_rs_database::__private::Subject<#entity> =
            ::nest_rs_database::__private::Subject::__nestrs_named();

        #tenant

        impl ::nest_rs_database::__private::#deletable for #entity {}

        impl ::nest_rs_orm::__private::Grantable for #entity {
            fn __line_name() -> &'static str {
                <Self as ::nest_rs_database::__private::Entity>::info().table.name()
            }
        }

        impl ::nest_rs_database::__private::Writable for #entity {}

        impl<Next: ::core::marker::Send + 'static> ::nest_rs_database::__private::RowWith<Next>
            for #entity
        {
            type Row = (Self, Next);

            fn with(self, next: Next) -> Self::Row {
                (self, next)
            }
        }

        impl ::nest_rs_database::__private::UnionRow for #entity {}

        impl ::nest_rs_database::__private::RowOf for #entity {
            type Of = Self;

            fn row(&self) -> &Self {
                self
            }
        }

        impl ::nest_rs_database::__private::Entity for #entity {
            type Key = #key_type;

            fn info() -> &'static ::nest_rs_database::__private::EntityInfo {
                const FIELDS: &[::nest_rs_database::__private::FieldInfo] = &[#(#infos),*];
                static INFO: ::nest_rs_database::__private::EntityInfo =
                    ::nest_rs_database::__private::EntityInfo {
                        id: ::core::any::TypeId::of::<#entity>(),
                        name: #name,
                        origin: ::core::module_path!(),
                        table: ::nest_rs_database::__private::Table::new(#table),
                        columns: &::nest_rs_database::__private::columns::<{
                            ::nest_rs_database::__private::place(FIELDS, FIELDS.len())
                        }>(FIELDS),
                        key: &[#(::nest_rs_database::__private::place(FIELDS, #key)),*],
                        created_at: #created_at,
                        updated_at: #updated_at,
                        deleted_at: #deleted_at,
                        tenant: #of_tenant,
                        indexes: &[#(#indexes),*],
                        relations: &[#(#relations),*],
                        inverses: &[#(#inverses),*],
                        constants: <#entity as ::nest_rs_database::__private::Entity>::constants,
                    };
                &INFO
            }

            fn columns(
                row: &mut ::nest_rs_database::__private::RowReader<'_>,
            ) -> ::core::result::Result<Self, ::nest_rs_database::__private::EngineError> {
                ::core::result::Result::Ok(Self {
                    #(#idents: #reads),*
                })
            }

            fn constants(row: &mut ::nest_rs_database::__private::Changeset) {
                let _ = &row;
                #(#by_constant)*
            }

            fn fill(row: &mut ::nest_rs_database::__private::Changeset) {
                <Self as ::nest_rs_database::__private::Entity>::constants(row);
                #(#by_code)*
            }

            fn hold(&self, column: &str, row: &mut ::nest_rs_database::__private::Changeset) {
                match column {
                    #(#holds)*
                    _ => {}
                }
            }
        }

        #new

        #exposure

        ::nest_rs_database::__private::inventory::submit! {
            ::nest_rs_database::__private::LinkedEntity(
                <#entity as ::nest_rs_database::__private::Entity>::info,
            )
        }
    })
}

/// The struct an insert takes, of the columns nothing else fills, and a row's own copy.
fn new_row(item: &ItemStruct, columns: &[Column]) -> TokenStream {
    let (entity, vis) = (&item.ident, &item.vis);
    let new = quiet(&format_ident!(
        "New{}",
        entity.unraw(),
        span = entity.span()
    ));
    let doc = format!(
        "A `{}` to insert, less the columns filled without it.",
        entity.unraw()
    );
    let given = columns.iter().filter(|column| column.filler().is_none());
    let given: Vec<&Column> = given.collect();
    let idents: Vec<Ident> = given.iter().map(|column| quiet(&column.ident)).collect();
    let fields = given.iter().zip(&idents).map(|(column, ident)| {
        let Column { vis, ty, name, .. } = column;
        let doc = format!("The `{name}` column.");
        quote!(#[doc = #doc] #vis #ident: #ty)
    });
    let writes = given
        .iter()
        .zip(&idents)
        .map(|(column, ident)| column.write_into(quote!(self.#ident), &quote!(changes)));
    let said = |name: &str| quiet(&Ident::new(name, entity.span()));
    let [set, set_if_some, what, value] = ["set", "set_if_some", "what", "value"].map(said);
    quote! {
        #[doc = #doc]
        #[derive(::core::clone::Clone, ::core::fmt::Debug)]
        #vis struct #new {
            #(#fields),*
        }

        impl ::core::convert::From<#entity> for #new {
            fn from(row: #entity) -> Self {
                let #entity { #(#idents,)* .. } = row;
                Self { #(#idents),* }
            }
        }

        impl #new {
            /// It, `what`, a column or a group whole, becoming `value` in this row alone.
            #vis fn #set<W, V, S>(
                self,
                #what: impl ::nest_rs_database::__private::Settable<#entity, W, V, S>,
                #value: V,
            ) -> ::nest_rs_database::__private::NewRow<#entity, W>
            where
                W: ::nest_rs_database::__private::Inserting,
            {
                ::nest_rs_database::__private::NewRow::from(self).set(#what, #value)
            }

            /// The same where there is a value, and nothing where there is none.
            #vis fn #set_if_some<W, V, S>(
                self,
                #what: impl ::nest_rs_database::__private::Settable<#entity, W, V, S>,
                #value: ::core::option::Option<V>,
            ) -> ::nest_rs_database::__private::NewRow<#entity, W>
            where
                W: ::nest_rs_database::__private::Inserting,
            {
                ::nest_rs_database::__private::NewRow::from(self).set_if_some(#what, #value)
            }
        }

        impl ::nest_rs_database::__private::Insertable for #new {
            type Entity = #entity;

            fn write(self, changes: &mut ::nest_rs_database::__private::Changeset) {
                let _ = &changes;
                #(#writes)*
            }
        }
    }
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
        let read = ["column", "relation", "expose"];
        let hidden = attr.path().is_ident("cfg_attr") && read.into_iter().any(says);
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

/// Each word of each `#[derive(…)]` among `attrs`.
pub(crate) fn derived(attrs: &[Attribute]) -> impl Iterator<Item = TokenTree> {
    let derives = attrs.iter().filter(|attr| attr.path().is_ident("derive"));
    let lists = derives.filter_map(|attr| attr.meta.require_list().ok());
    lists.flat_map(|list| list.tokens.clone())
}

/// Refuse each of `decorated`, which `decorator` derives, written again among `attrs`.
pub(crate) fn underived(
    decorator: &str,
    decorated: &[&str],
    attrs: &[Attribute],
    refusals: &mut Refusals,
) {
    for word in derived(attrs) {
        if decorated.contains(&&*word.to_string()) {
            let names = format!("`{}`", decorated.join("`, `"));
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

/// Where a row holds the date `name` says, held to its type.
fn dated(name: &str, columns: &[Column]) -> TokenStream {
    let Some(place) = place(columns, &format_ident!("{name}")) else {
        return quote!(::core::option::Option::None);
    };
    let (ty, at) = columns[place].ty();
    let held = format_ident!(
        "{}",
        if name == "deleted_at" {
            "stamp"
        } else {
            "written_at"
        }
    );
    let place = quote_spanned!(at=> ::nest_rs_database::__private::#held::<#ty>(FIELDS, #place));
    quote!(::core::option::Option::Some(#place))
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
    pub(crate) name: String,
    /// Marked `#[column(key)]`.
    key: bool,
    /// The key by its name, `id`, where no column is marked.
    id: bool,
    /// Whether all its `#[column]` says was read.
    whole: bool,
    /// Where `default` is written, and the value it says, where the database does not.
    default: Option<(Span, Option<Expr>)>,
    /// Where `granted` is written.
    granted: Option<Span>,
    /// Where `tenant` is written.
    tenant: Option<Span>,
    /// Where `generated` is written.
    generated: Option<Span>,
    /// Whether its table keeps it: any but one `generated = virtual`.
    stored: bool,
    /// Where `unique` is written.
    pub(crate) unique: Option<Span>,
    /// Where `index` is written.
    pub(crate) index: Option<Span>,
    /// What makes the size it says, where it says one.
    size: Option<TokenStream>,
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

/// `ident` as a name the macro writes: no lint of the developer's crate reads its case, its
/// use or its documentation.
pub(crate) fn quiet(ident: &Ident) -> Ident {
    let mut ident = ident.clone();
    ident.set_span(Span::call_site().located_at(ident.span()));
    ident
}

/// The place of the field `name` among `columns`.
pub(crate) fn place(columns: &[Column], name: &Ident) -> Option<usize> {
    let name = name.unraw();
    columns
        .iter()
        .position(|column| column.ident.unraw() == name)
}

/// Whether a deleted row of the entity stays, `deleted_at` saying since when.
pub(crate) fn stays(columns: &[Column]) -> bool {
    place(columns, &format_ident!("deleted_at")).is_some()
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
    let marked = columns.iter().any(|column| column.key);
    for column in &mut columns {
        column.id = !marked && column.ident.unraw() == "id";
    }
    columns
}

impl Column {
    /// The column `field` declares, and where its name is written.
    fn read(field: &mut Field, refusals: &mut Refusals) -> Option<(Self, Span)> {
        let ident = field.ident.clone()?;
        let mut name = (ident.unraw().to_string(), ident.span());
        let (mut key, mut generated, mut unique, mut index) = (false, None, None, None);
        let (mut default, mut granted, mut tenant) = (None, None, None);
        let mut stored = true;
        if !taken(&mut field.attrs, "relation", refusals).is_empty() {
            refusals.push(syn::Error::new(
                ident.span(),
                format!(
                    "#[relation] applies to a `BelongsTo<Entity>`, a `HasMany<Entity>` or a \
                     `HasOne<Entity>`, and `{}` is a column",
                    ident.unraw()
                ),
            ));
        }
        let (mut whole, mut size) = (true, ColumnSize::default());
        for attr in taken(&mut field.attrs, "column", refusals) {
            refusals.handle(attr.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&COLUMN, input, &mut whole, |arg| {
                    match arg.key() {
                        "key" => key = true,
                        "default" => {
                            default = Some((arg.ident().span(), None));
                            if arg.input().peek(Token![=]) {
                                default = Some((arg.ident().span(), Some(arg.expr()?)));
                            }
                        }
                        "granted" => granted = Some(arg.ident().span()),
                        "tenant" => tenant = Some(arg.ident().span()),
                        "generated" => {
                            generated = Some(arg.ident().span());
                            if arg.input().peek(Token![=]) {
                                let how: TokenTree = arg.value()?.parse()?;
                                let written = how.to_string();
                                if written != VIRTUAL {
                                    let why =
                                        unknown_value("column", "generated", &written, &[VIRTUAL]);
                                    return Err(syn::Error::new(how.span(), why));
                                }
                                stored = false;
                            }
                        }
                        "unique" => unique = Some(arg.ident().span()),
                        "index" => index = Some(arg.ident().span()),
                        "length" | "precision" | "scale" => size.read(&arg)?,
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
        } else if name.to_lowercase().starts_with(RESERVED) {
            refusals.push(syn::Error::new(
                at,
                format!(
                    "{}: `{name}` starts with `{RESERVED}`, as what a statement puts beside a row \
                     does — give the column another name",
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
            id: false,
            whole,
            default,
            granted,
            tenant,
            generated,
            stored,
            unique,
            index,
            size: size.of(&field.ty, refusals),
        };
        Some((column, at))
    }

    /// Whether it is the key, or one of the columns that make it.
    pub(crate) fn is_of_the_key(&self) -> bool {
        self.key || self.id
    }

    /// What fills it in an insert, by the field's name.
    fn named(&self) -> Option<&'static str> {
        let name = self.ident.unraw();
        let date = DATES.iter().find(|(date, _)| name == date);
        let id = self.id.then_some("the insert, or the database,");
        date.map(|(_, by)| *by).or(id)
    }

    /// The word of `#[column]` that says what fills it, and where each is written.
    fn said(&self) -> impl Iterator<Item = (&'static str, Span)> {
        let default = self.default.as_ref().map(|(at, _)| ("default", *at));
        let granted = self.granted.map(|at| ("granted", at));
        let tenant = self.tenant.map(|at| ("tenant", at));
        let generated = self.generated.map(|at| ("generated", at));
        default
            .into_iter()
            .chain(granted)
            .chain(tenant)
            .chain(generated)
    }

    /// What fills it in an insert, so that `New…` does not hold it.
    fn filler(&self) -> Option<&'static str> {
        self.named()
            .or_else(|| self.said().next().map(|(word, _)| word))
    }

    /// Refuse each filler past the first.
    fn filled_once(&self, refusals: &mut Refusals) {
        let mut said = self.said();
        let first = match self.named() {
            Some(by) => format!("{by} writes `{}`", self.ident.unraw()),
            None => match said.next() {
                Some((word, _)) => format!("`{word}` says what fills `{}`", self.ident.unraw()),
                None => return,
            },
        };
        for (word, at) in said {
            let why = format!(
                "{}: {first} already — take it off",
                site("column", Some(word))
            );
            refusals.push(syn::Error::new(at, why));
        }
    }

    /// Whether its `default` is written as a constant, which no code of the app's computes.
    fn is_constant(&self) -> bool {
        fn is_one(value: &Expr) -> bool {
            match value {
                Expr::Lit(_) | Expr::Path(_) => true,
                Expr::Unary(ExprUnary {
                    op: UnOp::Neg(_),
                    expr,
                    ..
                }) => matches!(**expr, Expr::Lit(_)),
                Expr::Paren(ExprParen { expr, .. }) | Expr::Group(ExprGroup { expr, .. }) => {
                    is_one(expr)
                }
                _ => false,
            }
        }
        matches!(&self.default, Some((_, Some(value))) if is_one(value))
    }

    /// What sets it where the insert says nothing of it, from Rust.
    fn fill(&self) -> Option<TokenStream> {
        let mut constant = self.ident.clone();
        if self.id {
            let (_, at) = self.ty();
            constant.set_span(at);
            return Some(quote_spanned!(at=> row.mint(Self::#constant);));
        }
        // Of one span, so that a value of another type is refused where it is written, but the
        // one name macro hygiene reads: a macro may hand the value over from elsewhere.
        let value = self.default.as_ref()?.1.as_ref()?;
        constant.set_span(value.span());
        let row = quiet(&format_ident!("row", span = value.span()));
        Some(quote_spanned!(value.span()=> #row.set(Self::#constant, #value);))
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

    /// Refuse at `at` that `by` looks for a row by this column, where its table does not keep it.
    pub(crate) fn found_by(&self, by: &str, at: Span, refusals: &mut Refusals) {
        if self.stored {
            return;
        }
        refusals.push(syn::Error::new(
            at,
            format!(
                "{by}: `{}` is computed each time it is read, and the database indexes no such \
                 column — have its table keep it, `#[column(generated)]`",
                self.ident.unraw()
            ),
        ));
    }

    /// Its type, and where what is asked of it is said.
    pub(crate) fn ty(&self) -> (&Type, Span) {
        (&self.ty, Span::call_site().located_at(self.ty.span()))
    }

    /// The constant naming it.
    fn constant(&self, entity: &Ident) -> TokenStream {
        let Self {
            vis, name, ident, ..
        } = self;
        let (ty, at) = self.ty();
        let doc = format!("The `{}` column.", ident.unraw());
        let constant = quiet(ident);
        let database = quote_spanned!(at=> ::nest_rs_database::__private);
        let (kind, named) = if self.generated.is_some() {
            let kind = quote_spanned!(at=> #database::Expression<#entity, #ty>);
            let stored = self.stored;
            (
                kind,
                quote_spanned!(at=> #database::generated(#name, #stored)),
            )
        } else {
            let whose = self.granted.is_some() || self.tenant.is_some();
            let kind = if self.key && whose {
                quote_spanned!(at=> #database::Column<#entity, #database::Whose<#ty>>)
            } else if self.key || self.named().is_some() {
                quote_spanned!(at=> #database::Column<#entity, #database::Kept<#ty>>)
            } else {
                quote_spanned!(at=> #database::Constant<#entity, #ty>)
            };
            let named = quote_spanned!(at=> <#kind>::__nestrs_named(#name));
            (kind, named)
        };
        // Of one span but its name, so that a type that is no column's is refused once for
        // the constant, where it is written.
        let vis = vis.to_token_stream().into_iter().map(|mut token| {
            token.set_span(at);
            token
        });
        quote_spanned!(at=> #[doc = #doc] #(#vis)* const #constant: #kind = #named;)
    }

    fn info(&self) -> TokenStream {
        let (field, name) = (self.ident.unraw().to_string(), &self.name);
        let (ty, at) = self.ty();
        let (generated, stored) = (self.generated.is_some(), self.stored);
        let granted = self.granted.is_some() || self.tenant.is_some();
        let by_its_table = |asked: &str| {
            let asked = Ident::new(asked, at);
            quote_spanned! {at=> ::nest_rs_database::__private::#asked(
                <#ty as ::nest_rs_database::__private::Field>::MEMBERS
            )}
        };
        let filled = match self.default {
            _ if self.id => by_its_table("counted"),
            Some((_, None)) => by_its_table("left_to_its_table"),
            _ => generated.to_token_stream(),
        };
        let given = self.filler().is_none();
        let size = match &self.size {
            Some(size) => quote_spanned!(at=> ::core::option::Option::Some(#size)),
            None => quote_spanned!(at=> ::core::option::Option::None),
        };
        quote_spanned! {at=>
            ::nest_rs_database::__private::FieldInfo {
                field: #field,
                column: #name,
                members: <#ty as ::nest_rs_database::__private::Field>::MEMBERS,
                size: #size,
                nullable: <#ty as ::nest_rs_database::__private::Field>::NULLABLE,
                generated: #generated,
                stored: #stored,
                granted: #granted,
                filled: #filled,
                given: #given,
            }
        }
    }

    /// Its name, and how a row says what it holds: what a relation goes by.
    pub(crate) fn near(&self, at: Span) -> TokenStream {
        let (name, ident) = (&self.name, &self.ident);
        quote_spanned! {at=>
            #name,
            |row| ::nest_rs_database::__private::ColumnType::into_value(
                ::core::clone::Clone::clone(&row.#ident)
            )
        }
    }

    /// What sets it in `row` as the entity holds it, where it is the column asked for.
    fn hold(&self) -> TokenStream {
        let (name, ident) = (&self.name, &self.ident);
        let held = quote!(::core::clone::Clone::clone(&self.#ident));
        let write = self.write_into(held, &quote!(row));
        quote!(#name => #write)
    }

    /// `value`, of its type, set in the changeset `into`.
    fn write_into(&self, value: TokenStream, into: &TokenStream) -> TokenStream {
        let (name, (ty, at)) = (&self.name, self.ty());
        // Named, then called: rustc points at an argument too, and would refuse a type that is
        // no column's a second time.
        quote_spanned! {at=> {
            let write = <#ty as ::nest_rs_database::__private::Field>::write;
            write(#value, #name, #into);
        }}
    }

    /// The next value of its type in `row`.
    fn read_from(&self) -> TokenStream {
        let (ty, at) = self.ty();
        quote_spanned!(at=> <#ty as ::nest_rs_database::__private::Field>::read(row)?)
    }
}

/// What says whose a row is, by the column marked `tenant`, where one is.
fn tenant(entity: &Ident, columns: &[Column], refusals: &mut Refusals) -> Option<TokenStream> {
    let mut marked = columns.iter().filter(|column| column.tenant.is_some());
    let tenant = marked.next()?;
    for second in marked {
        refusals.push(syn::Error::new(
            second.tenant.unwrap_or_else(|| second.ident.span()),
            format!(
                "{}: `{}` belongs to the tenant of `{}` already, and a row has one — take it off",
                site("column", Some("tenant")),
                entity.unraw(),
                tenant.ident.unraw(),
            ),
        ));
    }
    let (ident, (ty, at)) = (quiet(&tenant.ident), tenant.ty());
    Some(quote_spanned! {at=>
        impl ::nest_rs_database::__private::Tenanted for #entity {
            type Tenant = <#ty as ::nest_rs_database::__private::ColumnType>::Scalar;

            fn of_tenant(
                tenant: Self::Tenant,
            ) -> ::nest_rs_database::__private::Condition<Self> {
                Self::#ident.eq(tenant)
            }
        }
    })
}

/// The places of the key's columns: those marked, else the field `id`.
fn key(entity: &Ident, columns: &[Column], refusals: &mut Refusals) -> Vec<usize> {
    let places = 0..columns.len();
    let held = |place: &usize| columns[*place].is_of_the_key();
    let key: Vec<usize> = places.filter(held).collect();
    let entity_name = entity.unraw();
    if key.is_empty() && columns.iter().all(|column| column.whole) {
        refusals.push(syn::Error::new(
            entity.span(),
            format!("`{entity_name}` has no key — name a field `id`, or mark one `#[column(key)]`"),
        ));
    }
    for place in &key {
        let column = &columns[*place];
        let by = format!("the key of `{entity_name}`");
        column.found_by(&by, column.ident.span(), refusals);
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
