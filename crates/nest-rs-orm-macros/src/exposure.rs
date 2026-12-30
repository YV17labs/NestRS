//! `#[expose]` — what of a row goes out, the struct it goes out as, and each wire the row itself is
//! refused.

use nest_rs_codegen::__private::{
    last_segment_ident, nth_generic_type, parse_each, site, ungrouped_type,
};
use nest_rs_codegen::{Grammar, Refusals};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::{Attribute, Field, ItemStruct, LitStr, Meta, Type, Visibility};

use crate::entity::{Column, derived, place, quiet, taken};
use crate::relation;

/// Every key `#[expose]` takes on a field.
const FIELD: Grammar = Grammar::new("expose", &["nullable"]);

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
    /// Where `nullable` is written.
    nullable: Option<Span>,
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
        let fields = fields.filter_map(|field| Exposed::take(field, refusals));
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
        let (mut written, mut answered) = (vec![], vec![]);
        for field in &self.fields {
            let Some(column) = place(columns, &field.ident).map(|place| &columns[place]) else {
                continue;
            };
            let (ident, vis) = (&field.ident, &field.vis);
            let key = LitStr::new(&ident.unraw().to_string(), ident.span());
            let at = Span::call_site().located_at(field.ty.span());
            let (column_name, wire) = (&column.name, field.wire(at));
            let value = quote_spanned!(at=> ::nest_rs_orm::__private::WireType::wire(row.#ident));
            let shown = quote!(judgement.shows(entity, #column_name));
            let (docs, name) = (field.docs(column), quiet(ident));
            let (ty, schema) = if field.nullable.is_some() {
                let schema = format_ident!("__nestrs_schema_{}", ident.unraw());
                schemas.push(quote! {
                    #[doc(hidden)]
                    fn #schema(
                        generator: &mut ::nest_rs_orm::__private::schemars::SchemaGenerator,
                    ) -> ::nest_rs_orm::__private::schemars::Schema {
                        ::nest_rs_orm::__private::nullable_schema::<#wire>(generator)
                    }
                });
                let schema = format!("{exposed}::{schema}");
                values.push(quote!(#name: #shown.then(|| #value)));
                (
                    quote_spanned!(at=> ::core::option::Option<#wire>),
                    Some(quote!(#[schemars(schema_with = #schema)])),
                )
            } else if field.is_withholdable(column) {
                values.push(quote! {
                    #name: if #shown { #value } else { ::core::option::Option::None }
                });
                (wire, None)
            } else {
                values.push(quote!(#name: #value));
                if !column.is_of_the_key() {
                    answered.push(quote!(#column_name));
                }
                (wire, None)
            };
            fields.push(quote!(#(#docs)* #schema #vis #name: #ty));
            written.push(quote! {
                ::nest_rs_orm::__private::serde::ser::SerializeStruct::serialize_field(
                    &mut row, #key, &self.#name,
                )?;
            });
        }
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
                type Row = Self;
                type Exposed = #exposed;

                fn exposed(
                    row: Self::Row,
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

            impl ::nest_rs_orm::__private::Exposes for #entity {
                type Exposed = #exposed;

                fn exposes(self, judge: &::nest_rs_orm::__private::RowJudge) -> #exposed {
                    <Self as ::nest_rs_orm::__private::Exposable>::exposed(self, judge)
                }
            }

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
                    #(#written)*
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
    /// What the `#[expose]` of `field` says, taken off, where it has one.
    fn take(field: &mut Field, refusals: &mut Refusals) -> Option<Self> {
        let marks = taken(&mut field.attrs, "expose", refusals);
        let (mark, ident) = (marks.first()?, field.ident.clone()?);
        let mut nullable = None;
        // Bare, it says the whole of it.
        if !matches!(mark.meta, Meta::Path(_)) {
            refusals.handle(mark.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&FIELD, input, &mut true, |arg| {
                    nullable = Some(arg.ident().span());
                    Ok(())
                })
            }));
        }
        if relation::is_one(&field.ty) {
            let why = format!(
                "#[expose] applies to a column, and `{}` is a relation",
                ident.unraw()
            );
            refusals.push(syn::Error::new_spanned(mark, why));
            return None;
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
            nullable,
        })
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
