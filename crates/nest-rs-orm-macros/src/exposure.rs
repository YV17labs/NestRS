//! `#[expose]` — what of a row goes out, the struct it goes out as, and each wire the row itself is
//! refused.

use nest_rs_codegen::__private::{
    last_segment_ident, nth_generic_type, parse_each, site, type_label, ungrouped_type,
};
use nest_rs_codegen::{Grammar, Refusals, snake_case};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::{Attribute, Field, ItemStruct, LitStr, Meta, Type, Visibility};

use crate::entity::{Column, derived, place, quiet, taken};
use crate::relation::{self, Kind};

/// Every key `#[expose]` takes on a field.
const FIELD: Grammar = Grammar::new("expose", &["embed", "nullable"]);

/// What a field a grant may withhold says of itself in every schema.
const WITHHOLDABLE: &str =
    "Field-level authorization applies: reads `null` where the caller's ability withholds it.";

/// What of an entity's rows goes out.
pub(crate) struct Exposure {
    /// In the order the entity declares them.
    fields: Vec<Exposed>,
}

/// A field marked `#[expose]`.
struct Exposed {
    ident: Ident,
    vis: Visibility,
    ty: Type,
    /// Its `///`.
    docs: Vec<Attribute>,
    /// Where `embed` is written: it is a relation then, and a column otherwise.
    embed: Option<Span>,
    /// Where `nullable` is written.
    nullable: Option<Span>,
}

/// What an exposed field is written as.
struct Written {
    /// The field of the struct.
    field: TokenStream,
    /// The function its schema is made by, where its type does not say it.
    schema: Option<TokenStream>,
    /// What it holds of the row.
    value: TokenStream,
}

impl Exposure {
    /// What the `#[expose]` of `item` and of its fields say, each taken off.
    pub(crate) fn take(item: &mut ItemStruct, refusals: &mut Refusals) -> Self {
        let entity = item.ident.clone();
        no_wire_derived(&item.attrs, &entity, refusals);
        for attr in taken(&mut item.attrs, "expose", refusals) {
            let why = format!(
                "#[expose] on `{}` says nothing: write it on each field that goes out",
                entity.unraw()
            );
            refusals.push(syn::Error::new_spanned(attr, why));
        }
        let fields = item.fields.iter_mut();
        let fields = fields.filter_map(|field| Exposed::take(field, &entity, refusals));
        Self {
            fields: fields.collect(),
        }
    }

    /// Refuse what each says that its column makes meaningless.
    pub(crate) fn check(&self, columns: &[Column], refusals: &mut Refusals) {
        for field in &self.fields {
            let (Some(at), Some(place)) = (field.nullable, place(columns, &field.ident)) else {
                continue;
            };
            let why = if columns[place].is_of_the_key() {
                "the key names its row, which no grant withholds"
            } else if field.is_an_option() {
                "an `Option` already answers `null` where a grant withholds it"
            } else {
                continue;
            };
            let at_key = site("expose", Some("nullable"));
            refusals.push(syn::Error::new(
                at,
                format!("{at_key}: {why} — take it off"),
            ));
        }
        let mut before: Vec<&Exposed> = vec![];
        for field in self.embedded() {
            let Some(first) = before.iter().find(|first| first.added() == field.added()) else {
                before.push(field);
                continue;
            };
            let (one, other) = (type_label(&first.ty), type_label(&field.ty));
            let are = if one == other {
                format!("both `{one}`")
            } else {
                format!("a `{one}` and a `{other}`")
            };
            let why = format!(
                "{}: `{}` and `{}` are {are}, which a row read with them cannot tell apart: name \
                 each in a DTO",
                site("expose", Some("embed")),
                first.ident.unraw(),
                field.ident.unraw(),
            );
            refusals.push(syn::Error::new(field.ident.span(), why));
        }
    }

    /// The relations whose rows go out inside.
    fn embedded(&self) -> impl Iterator<Item = &Exposed> {
        self.fields.iter().filter(|field| field.embed.is_some())
    }

    /// The struct a row of `item` goes out as and what makes it, and each wire `item` itself is
    /// refused.
    pub(crate) fn written(&self, item: &ItemStruct, columns: &[Column]) -> TokenStream {
        let entity = &item.ident;
        if self.fields.is_empty() {
            let nothing = quote!(::nest_rs_orm::__private::NothingExposed);
            return refused_wires(entity, &nothing);
        }
        let exposed = quiet(&format_ident!(
            "Exposed{}",
            entity.unraw(),
            span = entity.span()
        ));
        let row = self.row(item, &exposed, columns);
        let refused = refused_wires(entity, &quote!(#exposed));
        quote!(#row #refused)
    }

    /// The struct a row of `item` goes out as, `exposed`, and what makes it.
    fn row(&self, item: &ItemStruct, exposed: &Ident, columns: &[Column]) -> TokenStream {
        let (entity, vis) = (&item.ident, &item.vis);
        let name = entity.unraw().to_string();
        let docs = item.attrs.iter().filter(|attr| attr.path().is_ident("doc"));
        let (mut fields, mut schemas, mut values) = (vec![], vec![], vec![]);
        let (mut serialized, mut answered) = (vec![], vec![]);
        for field in &self.fields {
            let written = if field.embed.is_some() {
                field.embedded(entity)
            } else {
                let Some(place) = place(columns, &field.ident) else {
                    continue;
                };
                let column = &columns[place];
                if !column.is_of_the_key() && !field.is_withholdable(column) {
                    answered.push(&column.name);
                }
                field.column(column, exposed)
            };
            fields.push(written.field);
            schemas.extend(written.schema);
            values.push(written.value);
            let (ident, name) = (&field.ident, quiet(&field.ident));
            let key = LitStr::new(&ident.unraw().to_string(), ident.span());
            serialized.push(quote! {
                ::nest_rs_orm::__private::serde::ser::SerializeStruct::serialize_field(
                    &mut row, #key, &self.#name,
                )?;
            });
        }
        let embedded: Vec<_> = self.embedded().collect();
        let (whole, parted) = if embedded.is_empty() {
            (quote!(Self), quote!(row))
        } else {
            let added = embedded.iter().map(|field| {
                let (at, kind, to) = field.relation();
                quote_spanned!(at=> #kind::Added<<#to as ::nest_rs_orm::__private::Exposable>::Row>)
            });
            let locals = embedded.iter().map(|field| field.local());
            (quote!((Self, #(#added),*)), quote!((row, #(#locals),*)))
        };
        let exposes = exposes(entity, exposed, embedded.is_empty());
        let width = self.fields.len();
        let table = quote! {
            <#entity as ::nest_rs_database::__private::Entity>::info().table.name()
        };
        quote! {
            #(#docs)*
            #[derive(
                ::core::clone::Clone,
                ::core::fmt::Debug,
                ::nest_rs_orm::__private::schemars::JsonSchema,
            )]
            #[schemars(crate = "::nest_rs_orm::__private::schemars", rename = #name)]
            #vis struct #exposed {
                #(#fields,)*
                #[schemars(skip)]
                __judged: ::nest_rs_orm::__private::Judged,
            }

            impl #exposed {
                #(#schemas)*
            }

            impl ::nest_rs_orm::__private::Exposable for #entity {
                type Row = #whole;
                type Exposed = #exposed;

                fn exposed(
                    #parted: Self::Row,
                    judge: &::nest_rs_orm::__private::RowJudge,
                ) -> #exposed {
                    let judgement = judge.judge(&row);
                    let entity = <Self as ::nest_rs_database::__private::Entity>::info();
                    #exposed {
                        #(#values,)*
                        __judged: judgement.proof(),
                    }
                }
            }

            #exposes

            // Every key is written, a withheld one as `null`, once the row proved that it answers
            // the caller being written for.
            impl ::nest_rs_orm::__private::serde::Serialize for #exposed {
                fn serialize<S: ::nest_rs_orm::__private::serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> ::core::result::Result<S::Ok, S::Error> {
                    let table = #table;
                    if let ::core::result::Result::Err(refused) =
                        self.__judged.serialize_check(table)
                    {
                        return ::core::result::Result::Err(
                            <S::Error as ::nest_rs_orm::__private::serde::ser::Error>::custom(
                                refused,
                            ),
                        );
                    }
                    let mut row = ::nest_rs_orm::__private::serde::Serializer::serialize_struct(
                        serializer, #name, #width,
                    )?;
                    #(#serialized)*
                    ::nest_rs_orm::__private::serde::ser::SerializeStruct::end(row)
                }
            }

            impl ::nest_rs_orm::__private::JudgedRow for #exposed {
                fn withheld(&self) -> bool {
                    self.__judged.withheld()
                }
            }

            impl ::nest_rs_orm::__private::WireRow for #exposed {
                fn refusal(
                    &self,
                ) -> ::core::option::Option<::nest_rs_orm::__private::RefusedAnswer> {
                    self.__judged.refusal(#table)
                }
            }

            ::nest_rs_orm::__private::inventory::submit! {
                ::nest_rs_orm::__private::ExposedColumns {
                    entity: ::core::any::TypeId::of::<#entity>(),
                    answered: &[#(#answered),*],
                }
            }
        }
    }
}

impl Exposed {
    /// What the `#[expose]` of `field`, one of `of`, says, taken off, where it has one.
    fn take(field: &mut Field, of: &Ident, refusals: &mut Refusals) -> Option<Self> {
        let marks = taken(&mut field.attrs, "expose", refusals);
        let (mark, ident) = (marks.first()?, field.ident.clone()?);
        let (mut embed, mut nullable, mut whole) = (None, None, true);
        // Bare, it says the whole of it.
        if !matches!(mark.meta, Meta::Path(_)) {
            refusals.handle(mark.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&FIELD, input, &mut whole, |arg| {
                    let said = match arg.key() {
                        "embed" => &mut embed,
                        _ => &mut nullable,
                    };
                    *said = Some(arg.ident().span());
                    Ok(())
                })
            }));
        }
        if !whole {
            return None;
        }
        let name = ident.unraw();
        match (relation::is_one(&field.ty), embed) {
            (true, None) => {
                let of = snake_case(&of.unraw().to_string()).replace('_', " ");
                let why =
                    format!("#[expose]: `{name}` goes out inside its {of} by `#[expose(embed)]`");
                refusals.push(syn::Error::new_spanned(mark, why));
                return None;
            }
            (true, Some(_)) => {
                if let Some(at) = nullable {
                    let why = format!(
                        "{}: an embedded relation is `null` where there is none: take it off",
                        site("expose", Some("nullable"))
                    );
                    refusals.push(syn::Error::new(at, why));
                }
            }
            (false, Some(at)) => {
                let why = format!(
                    "{}: `{name}` is a column, and a relation is embedded: take it off",
                    site("expose", Some("embed"))
                );
                refusals.push(syn::Error::new(at, why));
            }
            (false, None) => {}
        }
        if is_any_document(&field.ty) {
            let why = "#[expose]: a document goes out by its type: declare it `Json<Preferences>`, \
                       an `#[output]` of yours";
            refusals.push(syn::Error::new_spanned(mark, why));
        }
        let docs = field
            .attrs
            .iter()
            .filter(|attr| attr.path().is_ident("doc"));
        Some(Self {
            vis: field.vis.clone(),
            ty: field.ty.clone(),
            docs: docs.cloned().collect(),
            ident,
            embed,
            nullable,
        })
    }

    /// It as a column, `column`, of the struct `exposed`.
    fn column(&self, column: &Column, exposed: &Ident) -> Written {
        let (ident, vis, name) = (&self.ident, &self.vis, quiet(&self.ident));
        let at = Span::call_site().located_at(self.ty.span());
        let (column_name, wire, docs) = (&column.name, self.wire(at), self.docs(column));
        let shown = quote!(judgement.shows(entity, #column_name));
        let value = quote_spanned!(at=> ::nest_rs_orm::__private::WireType::wire(row.#ident));
        if self.nullable.is_some() {
            let schema = format_ident!("__nestrs_schema_{}", ident.unraw());
            let by = format!("{exposed}::{schema}");
            let ty = quote_spanned!(at=> ::core::option::Option<#wire>);
            return Written {
                field: quote!(#(#docs)* #[schemars(schema_with = #by)] #vis #name: #ty),
                schema: Some(quote! {
                    #[doc(hidden)]
                    fn #schema(
                        generator: &mut ::nest_rs_orm::__private::schemars::SchemaGenerator,
                    ) -> ::nest_rs_orm::__private::schemars::Schema {
                        ::nest_rs_orm::__private::nullable_schema::<#wire>(generator)
                    }
                }),
                value: quote!(#name: #shown.then(|| #value)),
            };
        }
        let value = if self.is_withholdable(column) {
            quote!(#name: if #shown { #value } else { ::core::option::Option::None })
        } else {
            quote!(#name: #value)
        };
        Written {
            field: quote!(#(#docs)* #vis #name: #wire),
            schema: None,
            value,
        }
    }

    /// It as a relation of `entity`: each row it reaches, as its reader may see it. One they may
    /// not read is not there, and none is where they may not read the column it goes by.
    fn embedded(&self, entity: &Ident) -> Written {
        let (vis, name, docs) = (&self.vis, quiet(&self.ident), &self.docs);
        let ((at, kind, to), local) = (self.relation(), self.local());
        let exposable = quote_spanned!(at=> <#to as ::nest_rs_orm::__private::Exposable>);
        Written {
            field: quote_spanned!(at=> #(#docs)* #vis #name: #kind::Added<#exposable::Exposed>),
            schema: None,
            value: quote_spanned! {at=>
                #name: if judgement.shows(entity, <#entity>::#name.__nestrs_near()) {
                    #kind::each(#local, |row| {
                        let row = #exposable::exposed(row, judge);
                        let withheld = ::nest_rs_orm::__private::JudgedRow::withheld(&row);
                        (!withheld).then_some(row)
                    })
                } else {
                    ::core::default::Default::default()
                }
            },
        }
    }

    /// Where its type is written, the kind of relation it is, and the entity it reaches.
    fn relation(&self) -> (Span, TokenStream, TokenStream) {
        let (at, ty) = (Span::call_site().located_at(self.ty.span()), &self.ty);
        let kind = quote_spanned!(at=> <#ty as ::nest_rs_database::__private::RelationKind>);
        let to = quote_spanned!(at=> #kind::To);
        (at, kind, to)
    }

    /// What the rows beside the one it is read with are held by.
    fn local(&self) -> Ident {
        format_ident!("__{}", self.ident.unraw())
    }

    /// Whether it reaches a list, and of which entity: what one like it adds to a row is alike.
    fn added(&self) -> Option<(bool, &Type)> {
        Kind::of(&self.ty).map(|(kind, to)| (kind == Kind::HasMany, to))
    }

    fn is_an_option(&self) -> bool {
        nth_generic_type(ungrouped_type(&self.ty), "Option", 0).is_some()
    }

    /// Whether a grant may withhold it, `column` being its own: it reads `null` then.
    fn is_withholdable(&self, column: &Column) -> bool {
        !column.is_of_the_key() && (self.nullable.is_some() || self.is_an_option())
    }

    /// Its type on every wire.
    fn wire(&self, at: Span) -> TokenStream {
        let ty = &self.ty;
        quote_spanned!(at=> <#ty as ::nest_rs_orm::__private::WireType>::Wire)
    }

    /// Its `///`, and what it says where a grant may withhold it.
    fn docs(&self, column: &Column) -> Vec<TokenStream> {
        let mut docs: Vec<_> = self.docs.iter().map(|doc| quote!(#doc)).collect();
        if self.is_withholdable(column) {
            if !docs.is_empty() {
                docs.push(quote!(#[doc = ""]));
            }
            docs.push(quote!(#[doc = #WITHHOLDABLE]));
        }
        docs
    }
}

/// How `.expose()` takes a row of `entity`, `whole` saying that it embeds nothing.
fn exposes(entity: &Ident, exposed: &Ident, whole: bool) -> TokenStream {
    let private = quote!(::nest_rs_orm::__private);
    let exposable = quote!(<Self as #private::Exposable>);
    // Met by nothing: a row read without what it embeds is refused by the sentence of `Complete`.
    let (bound, row) = if whole {
        (quote!(), quote!(self))
    } else {
        let complete = quote!(#private::Complete<#entity, <#entity as #private::Exposable>::Row>);
        let alone = quote!(#private::Alone);
        (
            quote!(where for<'__row> #alone<'__row>: #complete),
            quote!(<#alone<'_> as #complete>::complete(#alone::default())),
        )
    };
    quote! {
        impl #private::Exposes for #entity #bound {
            type Exposed = #exposed;

            fn exposes(self, judge: &#private::RowJudge) -> #exposed {
                #exposable::exposed(#row, judge)
            }
        }
    }
}

/// Whether `ty` is written as a document of any shape, `Json<serde_json::Value>`, an `Option` of
/// one included.
fn is_any_document(ty: &Type) -> bool {
    let ty = ungrouped_type(ty);
    let ty = nth_generic_type(ty, "Option", 0).unwrap_or(ty);
    let held = nth_generic_type(ungrouped_type(ty), "Json", 0).map(ungrouped_type);
    matches!(held, Some(Type::Path(held)) if last_segment_ident(&held.path) == "Value")
}

/// Refuse each derive among `attrs` that carries a row of `entity` across a wire.
fn no_wire_derived(attrs: &[Attribute], entity: &Ident, refusals: &mut Refusals) {
    let entity = entity.unraw();
    for word in derived(attrs) {
        let writes = "writes every column, hidden ones included, onto a wire";
        let reads = "reads every column, hidden ones included, off a body no input validates";
        let publishes = "publishes every column, hidden ones included, in the document";
        let what = match &*word.to_string() {
            "Serialize" | "SimpleObject" => {
                format!("{writes} — a reply answers `Exposed{entity}`, by `.expose()`")
            }
            "Deserialize" | "InputObject" => {
                format!("{reads} — a body is read into a DTO of yours")
            }
            "JsonSchema" => format!("{publishes} — a reply's schema is `Exposed{entity}`'s"),
            _ => continue,
        };
        let why = format!("#[entity]: `{entity}` derives `{word}`, which {what}: drop the derive");
        refusals.push(syn::Error::new_spanned(word, why));
    }
}

/// The impl of every trait that carries a row across a wire, on `entity`, bounded on what nothing
/// meets: using one reports the bound's sentence, which names `exposed`, and writing another
/// overlaps it. Hidden, since its page would read a refusal as something it does.
fn refused_wires(entity: &Ident, exposed: &TokenStream) -> TokenStream {
    let private = quote!(::nest_rs_orm::__private);
    let answer = quote!(#private::AStoredRowCrossesNoWire<fn(#entity) -> #exposed>);
    let bound = quote!(for<'__row> #private::StoredRow<'__row>: #answer);
    let refused = quote!(<#private::StoredRow<'static> as #answer>::refused());
    quote! {
        #[doc(hidden)]
        impl #private::serde::Serialize for #entity where #bound {
            fn serialize<__S: #private::serde::Serializer>(
                &self,
                _: __S,
            ) -> ::core::result::Result<__S::Ok, __S::Error> {
                #refused
            }
        }

        #[doc(hidden)]
        impl<'__de> #private::serde::Deserialize<'__de> for #entity where #bound {
            fn deserialize<__D: #private::serde::Deserializer<'__de>>(
                _: __D,
            ) -> ::core::result::Result<Self, __D::Error> {
                #refused
            }
        }

        #[doc(hidden)]
        impl #private::schemars::JsonSchema for #entity where #bound {
            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                #refused
            }

            fn json_schema(
                _: &mut #private::schemars::SchemaGenerator,
            ) -> #private::schemars::Schema {
                #refused
            }
        }
    }
}
