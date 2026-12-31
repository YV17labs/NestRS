//! `#[expose]` — what of a row goes out, the struct it goes out as, and each wire the row itself is
//! refused.

use nest_rs_codegen::__private::{nth_generic_type, parse_each, site, ungrouped_type};
use nest_rs_codegen::{Grammar, Refusals, snake_case};
use proc_macro2::{Ident, Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::{Attribute, Expr, Field, ItemStruct, LitStr, Meta, Type, Visibility};

use crate::entity::{Column, derived, place, quiet, taken};
use crate::relation;

/// Every key `#[expose]` takes on a field.
const FIELD: Grammar = Grammar::new("expose", &["complexity", "embed", "nullable"]);

/// Every key it takes on the struct.
const STRUCT: Grammar = Grammar::new("expose", &["complex", "graphql"]);

/// What a field a grant may withhold says of itself in every schema.
const WITHHOLDABLE: &str =
    "Field-level authorization applies: reads `null` where the caller's ability withholds it.";

/// What of an entity's rows goes out.
pub(crate) struct Exposure {
    /// In the order the entity declares them.
    fields: Vec<Exposed>,
    /// Whether it is a GraphQL object too.
    graphql: bool,
    /// Whether the app adds fields of its own to that object.
    complex: bool,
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
    /// What GraphQL counts for it.
    complexity: Option<Expr>,
}

/// What an exposed field is written as.
struct Written {
    /// The field of the struct.
    field: TokenStream,
    /// The field of the GraphQL object, where there is one, lent the struct's, and what an
    /// interface of the app's reads it by.
    of_object: Option<(TokenStream, TokenStream)>,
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
        let marks = taken(&mut item.attrs, "expose", refusals);
        let (graphql, complex) = marks.first().map_or((None, None), |mark| {
            on_the_struct(mark, &entity, cfg!(feature = "graphql"), refusals)
        });
        let fields = item.fields.iter_mut();
        let fields = fields.filter_map(|field| Exposed::take(field, &entity, refusals));
        let fields: Vec<_> = fields.collect();
        let entity = entity.unraw();
        if let (Some(at), true) = (graphql, fields.is_empty()) {
            let why = format!(
                "{}: no field of `{entity}` goes out — write `#[expose]` on each that does, or \
                 take it off",
                site("expose", Some("graphql"))
            );
            refusals.push(syn::Error::new(at, why));
        }
        if graphql.is_none() {
            for weighed in fields.iter().filter_map(|field| field.complexity.as_ref()) {
                let why = format!(
                    "{}: only a GraphQL object is weighed, and `{entity}` is none — write \
                     `#[expose(graphql)]` on it, or take it off",
                    site("expose", Some("complexity"))
                );
                refusals.push(syn::Error::new_spanned(weighed, why));
            }
        }
        Self {
            fields,
            graphql: graphql.is_some(),
            complex: complex.is_some(),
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

    /// What only the compiler tells, an alias hiding it from a macro: that each document says its
    /// shape, and that no two embedded relations add the same to a row.
    fn asked_of_types(&self) -> TokenStream {
        let columns = self.fields.iter().filter(|field| field.embed.is_none());
        let documents = columns.map(|field| {
            let (at, ty) = (Span::call_site().located_at(field.ty.span()), &field.ty);
            quote_spanned!(at=> ::nest_rs_database::__private::DocumentProbe::<#ty>(::core::marker::PhantomData).goes_out();)
        });
        let embedded: Vec<_> = self.embedded().collect();
        let pairs = embedded.iter().enumerate();
        let pairs =
            pairs.flat_map(|(at, field)| embedded[..at].iter().map(move |one| (one, field)));
        let relations = pairs.map(|(one, other)| {
            let at = Span::call_site().located_at(other.ty.span());
            let (one, other) = (one.added(), other.added());
            quote_spanned!(at=>
                ::nest_rs_orm::__private::EmbeddedProbe::<#one, #other>(::core::marker::PhantomData).told_apart();
            )
        });
        let asked = [
            (
                quote!(::nest_rs_database::__private::DocumentProbeFallback),
                documents.collect::<Vec<_>>(),
            ),
            (
                quote!(::nest_rs_orm::__private::EmbeddedProbeFallback),
                relations.collect(),
            ),
        ];
        let asked = asked.into_iter().filter(|(_, asked)| !asked.is_empty());
        let asked = asked.map(|(fallback, asked)| {
            quote! {
                const _: fn() = || {
                    use #fallback as _;
                    #(#asked)*
                };
            }
        });
        quote!(#(#asked)*)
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
        let docs: Vec<_> = docs.collect();
        let table = quote! {
            <#entity as ::nest_rs_database::__private::Entity>::info().table.name()
        };
        let object = self.graphql.then_some(&table);
        let (mut fields, mut schemas, mut values) = (vec![], vec![], vec![]);
        let (mut serialized, mut answered, mut printed) = (vec![], vec![], vec![]);
        let mut of_object = vec![];
        for field in &self.fields {
            let written = if field.embed.is_some() {
                field.embedded(entity, object)
            } else {
                let Some(place) = place(columns, &field.ident) else {
                    continue;
                };
                let column = &columns[place];
                if !column.is_of_the_key() && !field.is_withholdable(column) {
                    answered.push(&column.name);
                }
                field.column(column, exposed, object)
            };
            fields.push(written.field);
            of_object.extend(written.of_object);
            schemas.extend(written.schema);
            values.push(written.value);
            let (ident, name) = (&field.ident, quiet(&field.ident));
            let key = LitStr::new(&ident.unraw().to_string(), ident.span());
            printed.push(quote!(::core::fmt::DebugStruct::field(&mut row, #key, &self.#name);));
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
            let added = embedded.iter().map(|field| field.added());
            let locals = embedded.iter().map(|field| field.local());
            (quote!((Self, #(#added),*)), quote!((row, #(#locals),*)))
        };
        let exposes = exposes(entity, exposed, embedded.is_empty());
        let (width, printed_as) = (self.fields.len(), exposed.to_string());
        let object = self
            .graphql
            .then(|| self.object(exposed, &name, &docs, &table, &of_object));
        let asked = self.asked_of_types();
        let no_object = (cfg!(feature = "graphql") && !self.graphql).then(|| {
            let asked = quote!(::nest_rs_orm::__private::AnExposedRowIsNoObject<#exposed>);
            let row = quote!(::nest_rs_orm::__private::StoredRow);
            no_object(
                exposed,
                &quote!(for<'__row> #row<'__row>: #asked),
                &quote!(<#row<'static> as #asked>::refused()),
            )
        });
        quote! {
            #(#docs)*
            #[derive(
                ::core::clone::Clone,
                ::nest_rs_orm::__private::schemars::JsonSchema,
            )]
            #[schemars(crate = "::nest_rs_orm::__private::schemars", rename = #name)]
            #vis struct #exposed {
                #(#fields,)*
                #[schemars(skip)]
                __judged: ::nest_rs_orm::__private::Judged,
            }

            // What its reader may not read is there, and goes out of no wire: nor of a line.
            impl ::core::fmt::Debug for #exposed {
                fn fmt(
                    &self,
                    f: &mut ::core::fmt::Formatter<'_>,
                ) -> ::core::fmt::Result {
                    let mut row = ::core::fmt::Formatter::debug_struct(f, #printed_as);
                    if !self.__judged.is_refused() {
                        #(#printed)*
                    }
                    ::core::fmt::DebugStruct::finish_non_exhaustive(&mut row)
                }
            }

            #object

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

            #no_object

            #asked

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
                fn judged(&self) -> ::nest_rs_orm::__private::Judged {
                    self.__judged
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

impl Exposure {
    /// The GraphQL object `exposed` is, `name` and `docs` being the entity's, `table` naming its
    /// own, and `fields` each it has.
    ///
    /// async-graphql's derive answers `__typename` and an app's own fields without asking a guard,
    /// so it stands on a struct lent the row, and the row asks whom it answers first.
    fn object(
        &self,
        exposed: &Ident,
        name: &str,
        docs: &[&Attribute],
        table: &TokenStream,
        fields: &[(TokenStream, TokenStream)],
    ) -> TokenStream {
        let (fields, getters): (Vec<_>, Vec<_>) = fields.iter().cloned().unzip();
        let private = quote!(::nest_rs_orm::__private);
        let root = quote!(#private::async_graphql);
        let names: Vec<_> = self
            .fields
            .iter()
            .map(|field| quiet(&field.ident))
            .collect();
        let complex = self.complex.then(|| quote!(, complex));
        let own = self.complex.then(|| {
            quote! {
                impl #root::ComplexObject for __Object<'_> {
                    fn fields(
                        registry: &mut #root::registry::Registry,
                    ) -> ::std::vec::Vec<(::std::string::String, #root::registry::MetaField)> {
                        <#exposed as #root::ComplexObject>::fields(registry)
                    }

                    async fn resolve_field(
                        &self,
                        ctx: &#root::Context<'_>,
                    ) -> #root::ServerResult<::core::option::Option<#root::Value>> {
                        self.__row.__answers(ctx, ctx.item.pos, false)?;
                        #root::ComplexObject::resolve_field(self.__row, ctx).await
                    }
                }
            }
        });
        quote! {
            const _: () = {
                #(#docs)*
                #[derive(#root::SimpleObject)]
                #[graphql(
                    crate = "::nest_rs_orm::__private::async_graphql",
                    name = #name
                    #complex
                )]
                struct __Object<'__row> {
                    #(#fields,)*
                    #[graphql(skip)]
                    __row: &'__row #exposed,
                }

                impl #exposed {
                    #(#getters)*

                    fn __object(&self) -> __Object<'_> {
                        __Object { #(#names: &self.#names,)* __row: self }
                    }

                    fn __answers<T>(
                        &self,
                        ctx: &#root::ContextBase<'_, T>,
                        at: #root::Pos,
                        key: bool,
                    ) -> #root::ServerResult<()> {
                        let answers = #private::judged_at(ctx, self.__judged, #table, key);
                        answers.map_err(|refused| {
                            ctx.set_error_path(refused.into_server_error(at))
                        })
                    }
                }

                #own

                impl #root::OutputType for #exposed {
                    fn type_name() -> ::std::borrow::Cow<'static, str> {
                        <__Object<'_> as #root::OutputType>::type_name()
                    }

                    fn create_type_info(
                        registry: &mut #root::registry::Registry,
                    ) -> ::std::string::String {
                        <__Object<'_> as #root::OutputType>::create_type_info(registry)
                    }

                    async fn resolve(
                        &self,
                        ctx: &#root::ContextSelectionSet<'_>,
                        field: &#root::Positioned<#root::parser::types::Field>,
                    ) -> #root::ServerResult<#root::Value> {
                        self.__answers(ctx, field.pos, true)?;
                        #root::OutputType::resolve(&self.__object(), ctx, field).await
                    }
                }

                impl #root::ContainerType for #exposed {
                    async fn resolve_field(
                        &self,
                        ctx: &#root::Context<'_>,
                    ) -> #root::ServerResult<::core::option::Option<#root::Value>> {
                        #root::ContainerType::resolve_field(&self.__object(), ctx).await
                    }

                    // How a union or an interface of the app's reaches it.
                    fn collect_all_fields<'__at>(
                        &'__at self,
                        ctx: &#root::ContextSelectionSet<'__at>,
                        fields: &mut #root::resolver_utils::Fields<'__at>,
                    ) -> #root::ServerResult<()> {
                        self.__answers(ctx, ctx.item.pos, true)?;
                        fields.add_set(ctx, self)
                    }
                }

                impl #root::ObjectType for #exposed {}
            };
        }
    }
}

impl Exposed {
    /// What the `#[expose]` of `field`, one of `of`, says, taken off, where it has one.
    fn take(field: &mut Field, of: &Ident, refusals: &mut Refusals) -> Option<Self> {
        let marks = taken(&mut field.attrs, "expose", refusals);
        let (mark, ident) = (marks.first()?, field.ident.clone()?);
        let (mut embed, mut nullable, mut complexity, mut whole) = (None, None, None, true);
        // Bare, it says the whole of it.
        if !matches!(mark.meta, Meta::Path(_)) {
            refusals.handle(mark.parse_args_with(|input: ParseStream<'_>| {
                parse_each(&FIELD, input, &mut whole, |arg| {
                    match arg.key() {
                        "complexity" => complexity = Some(arg.expr()?),
                        "embed" => embed = Some(arg.ident().span()),
                        _ => nullable = Some(arg.ident().span()),
                    }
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
                if let Some(weighed) = &complexity {
                    let why = format!(
                        "{}: what an embedded relation costs is read with its row, and each of \
                         its fields says its own: take it off",
                        site("expose", Some("complexity"))
                    );
                    refusals.push(syn::Error::new_spanned(weighed, why));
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
            complexity,
        })
    }

    /// What GraphQL reads of it, written as `ty` and said by `docs`, `table` naming the entity's and
    /// `key` saying whether it is of its key: the row it is of answers it to whom the row was judged
    /// for, and to no other. Beside it, what an interface of the app's calls, which asks no guard.
    fn on_graphql(
        &self,
        table: &TokenStream,
        key: bool,
        docs: &[TokenStream],
        ty: &TokenStream,
    ) -> (TokenStream, TokenStream) {
        let private = quote!(::nest_rs_orm::__private);
        let root = quote!(#private::async_graphql);
        let (complexity, name, vis) = (self.complexity.iter(), quiet(&self.ident), &self.vis);
        let at = Span::call_site().located_at(self.ty.span());
        let lent = quote_spanned!(at=> &'__row #ty);
        let field = quote! {
            #(#docs)*
            #(#[graphql(complexity = #complexity)])*
            #[graphql(guard = #private::judged_field(self.__row.__judged, #table, #key))]
            #name: #lent
        };
        let getter = quote! {
            #[doc(hidden)]
            #vis async fn #name(&self, ctx: &#root::Context<'_>) -> #root::Result<&#ty> {
                #private::judged_at(ctx, self.__judged, #table, #key)?;
                ::core::result::Result::Ok(&self.#name)
            }
        };
        (field, getter)
    }

    /// It as a column, `column`, of the struct `exposed`, where that is a GraphQL object one of
    /// `object`, the name of its table.
    fn column(&self, column: &Column, exposed: &Ident, object: Option<&TokenStream>) -> Written {
        let (ident, vis, name) = (&self.ident, &self.vis, quiet(&self.ident));
        let at = Span::call_site().located_at(self.ty.span());
        let (column_name, wire, docs) = (&column.name, self.wire(at), self.docs(column));
        let of_object = |ty: &TokenStream| {
            object.map(|table| self.on_graphql(table, column.is_of_the_key(), &docs, ty))
        };
        let shown = quote!(judgement.shows(entity, #column_name));
        let value = quote_spanned!(at=> ::nest_rs_orm::__private::WireType::wire(row.#ident));
        if self.nullable.is_some() {
            let schema = format_ident!("__nestrs_schema_{}", ident.unraw());
            let by = format!("{exposed}::{schema}");
            let ty = quote_spanned!(at=> ::core::option::Option<#wire>);
            return Written {
                of_object: of_object(&ty),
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
            of_object: of_object(&wire),
            field: quote!(#(#docs)* #vis #name: #wire),
            schema: None,
            value,
        }
    }

    /// It as a relation of `entity`: each row it reaches, as its reader may see it. One they may
    /// not read is not there, and none is where they may not read the column it goes by.
    fn embedded(&self, entity: &Ident, object: Option<&TokenStream>) -> Written {
        let (vis, name) = (&self.vis, quiet(&self.ident));
        let docs: Vec<_> = self.docs.iter().map(|doc| quote!(#doc)).collect();
        let ((at, kind, to), local) = (self.relation(), self.local());
        let exposable = quote_spanned!(at=> <#to as ::nest_rs_orm::__private::Exposable>);
        let ty = quote_spanned!(at=> #kind::Added<#exposable::Exposed>);
        Written {
            // How many there are says something of the row, so it is guarded as a column is.
            of_object: object.map(|table| self.on_graphql(table, false, &docs, &ty)),
            field: quote_spanned!(at=> #(#docs)* #vis #name: #ty),
            schema: None,
            value: quote_spanned! {at=>
                #name: if judgement.shows(entity, <#entity>::#name.__nestrs_near()) {
                    #kind::each(#local, |row| {
                        let row = #exposable::exposed(row, judge);
                        let judged = ::nest_rs_orm::__private::JudgedRow::judged(&row);
                        (!judged.withheld()).then_some(row)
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

    /// What it adds to a row, a relation being one.
    fn added(&self) -> TokenStream {
        let (at, kind, to) = self.relation();
        quote_spanned!(at=> #kind::Added<<#to as ::nest_rs_orm::__private::Exposable>::Row>)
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

/// Where `graphql` and `complex` are written in `mark`, the `#[expose]` of the struct `entity`,
/// `enabled` saying whether this build knows what a GraphQL object is.
fn on_the_struct(
    mark: &Attribute,
    entity: &Ident,
    enabled: bool,
    refusals: &mut Refusals,
) -> (Option<Span>, Option<Span>) {
    let (mut graphql, mut complex, mut whole) = (None, None, true);
    if matches!(mark.meta, Meta::Path(_)) {
        let why = format!(
            "#[expose] on `{}` says nothing: write it on each field that goes out; here it takes \
             `graphql` and `complex`",
            entity.unraw()
        );
        refusals.push(syn::Error::new_spanned(mark, why));
        return (None, None);
    }
    refusals.handle(mark.parse_args_with(|input: ParseStream<'_>| {
        parse_each(&STRUCT, input, &mut whole, |arg| {
            let said = match arg.key() {
                "graphql" => &mut graphql,
                _ => &mut complex,
            };
            *said = Some(arg.ident().span());
            Ok(())
        })
    }));
    if let (true, None, Some(at)) = (whole, graphql, complex) {
        let why = format!(
            "{}: it opens the GraphQL object to your own fields, and only `graphql` makes one — \
             add `graphql`, or take it off",
            site("expose", Some("complex"))
        );
        refusals.push(syn::Error::new(at, why));
    }
    if let (Some(at), false) = (graphql, enabled) {
        let why = format!(
            "{}: it needs the `graphql` feature of `nest-rs-orm`, which this build does not enable",
            site("expose", Some("graphql"))
        );
        refusals.push(syn::Error::new(at, why));
    }
    (graphql, complex)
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

/// The impl of async-graphql's `OutputType` on `row`, met by nothing: `bound` says why, and
/// `refused` stands for each body.
fn no_object(row: &Ident, bound: &TokenStream, refused: &TokenStream) -> TokenStream {
    let root = quote!(::nest_rs_orm::__private::async_graphql);
    quote! {
        #[doc(hidden)]
        impl #root::OutputType for #row where #bound {
            fn type_name() -> ::std::borrow::Cow<'static, str> {
                #refused
            }

            fn create_type_info(_: &mut #root::registry::Registry) -> ::std::string::String {
                #refused
            }

            // No `async fn`, which would hold the row, and rustc would first say that what
            // refuses it cannot be sent.
            fn resolve(
                &self,
                _: &#root::ContextSelectionSet<'_>,
                _: &#root::Positioned<#root::parser::types::Field>,
            ) -> impl ::core::future::Future<Output = #root::ServerResult<#root::Value>>
            + ::core::marker::Send {
                async { #refused }
            }
        }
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
    // async-graphql's two, under this crate's feature and not the entity's key, which a row needs
    // none of to be answered.
    let graphql = cfg!(feature = "graphql").then(|| {
        let root = quote!(#private::async_graphql);
        let answered = no_object(entity, &bound, &refused);
        quote! {
            #answered

            #[doc(hidden)]
            impl #root::InputType for #entity where #bound {
                type RawValueType = Self;

                fn type_name() -> ::std::borrow::Cow<'static, str> {
                    #refused
                }

                fn create_type_info(_: &mut #root::registry::Registry) -> ::std::string::String {
                    #refused
                }

                fn parse(
                    _: ::core::option::Option<#root::Value>,
                ) -> #root::InputValueResult<Self> {
                    #refused
                }

                fn to_value(&self) -> #root::Value {
                    #refused
                }

                fn as_raw_value(&self) -> ::core::option::Option<&Self::RawValueType> {
                    #refused
                }
            }
        }
    });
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

        #graphql
    }
}

#[cfg(test)]
mod tests {
    use syn::parse_quote;

    use super::*;

    #[test]
    fn a_build_without_graphql_names_the_feature_it_lacks() {
        let said = |enabled| {
            let mut refusals = Refusals::default();
            let mark: Attribute = parse_quote!(#[expose(graphql)]);
            let (graphql, _) = on_the_struct(&mark, &parse_quote!(Post), enabled, &mut refusals);
            assert!(graphql.is_some(), "it is read either way");
            refusals.finish().err().map(|refused| refused.to_string())
        };
        assert_eq!(said(true), None);
        assert_eq!(
            said(false).as_deref(),
            Some(
                "#[expose] `graphql`: it needs the `graphql` feature of `nest-rs-orm`, which this \
                 build does not enable"
            )
        );
    }
}
